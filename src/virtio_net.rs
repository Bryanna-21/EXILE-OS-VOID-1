//! Polling VirtIO-MMIO v1 network transport for the QEMU virt platform.
//! The driver owns bounded RX/TX queues and kernel buffers; it exposes no user DMA mapping.

use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};
use nebula_core::dma::{DmaAccess, DmaDirection, DmaDomain, DmaMapping};

const PAGE_SIZE: usize = 4096;
const QUEUE_SIZE: usize = 8;
const RX_BUFFER_SIZE: usize = 2048;
const TX_BUFFER_SIZE: usize = 2048;
const VNET_HEADER_SIZE: usize = 10;
pub const MAX_FRAME_BYTES: usize = 1518;
const DESC_WRITE: u16 = 2;
const AVAIL_NO_INTERRUPT: u16 = 1;
const STATUS_ACKNOWLEDGE: u32 = 1;
const STATUS_DRIVER: u32 = 2;
const STATUS_DRIVER_OK: u32 = 4;
const STATUS_FEATURES_OK: u32 = 8;
const FEATURE_MAC: u32 = 1 << 5;
const REG_MAGIC: usize = 0x000;
const REG_VERSION: usize = 0x004;
const REG_DEVICE_ID: usize = 0x008;
const REG_DEVICE_FEATURES: usize = 0x010;
const REG_DEVICE_FEATURES_SEL: usize = 0x014;
const REG_GUEST_FEATURES: usize = 0x020;
const REG_GUEST_FEATURES_SEL: usize = 0x024;
const REG_GUEST_PAGE_SIZE: usize = 0x028;
const REG_QUEUE_SEL: usize = 0x030;
const REG_QUEUE_NUM_MAX: usize = 0x034;
const REG_QUEUE_NUM: usize = 0x038;
const REG_QUEUE_ALIGN: usize = 0x03c;
const REG_QUEUE_PFN: usize = 0x040;
const REG_QUEUE_NOTIFY: usize = 0x050;
const REG_STATUS: usize = 0x070;
const REG_CONFIG: usize = 0x100;
const POLL_LIMIT: usize = 50_000_000;
const DMA_DEVICE_ID: u32 = 2;
const DHCP_XID: u32 = 0x4e45_4255;

/// Enabled only in the dedicated VirtIO recovery qualification build.
pub const NET_TIMEOUT_TEST_ENABLED: bool = option_env!("NEBULA_NET_TIMEOUT_TEST").is_some();
static mut TX_TIMEOUT_INJECTION_ARMED: bool = false;
static mut TX_TIMEOUT_INJECTION_FIRED: bool = false;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetError {
    BadTransport,
    UnsupportedVersion,
    MacUnavailable,
    QueueUnavailable,
    DmaViolation,
    PacketTooLarge,
    TxTimeout,
    RxTimeout,
    InvalidCompletion,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Descriptor {
    address: u64,
    length: u32,
    flags: u16,
    next: u16,
}

#[repr(C)]
struct AvailableRing {
    flags: u16,
    index: u16,
    ring: [u16; QUEUE_SIZE],
    _used_event: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UsedElement {
    id: u32,
    length: u32,
}

#[repr(C)]
struct UsedRing {
    _flags: u16,
    index: u16,
    ring: [UsedElement; QUEUE_SIZE],
    _available_event: u16,
}

#[repr(C, align(4096))]
struct LegacyQueue {
    descriptors: [Descriptor; QUEUE_SIZE],
    available: AvailableRing,
    _padding: [u8; PAGE_SIZE - (QUEUE_SIZE * 16) - (6 + QUEUE_SIZE * 2)],
    used: UsedRing,
}

#[repr(C, align(4096))]
struct PacketBuffer([u8; RX_BUFFER_SIZE]);

static mut RX_QUEUE: LegacyQueue = empty_queue();
static mut TX_QUEUE: LegacyQueue = empty_queue();
static mut RX_BUFFERS: [PacketBuffer; QUEUE_SIZE] =
    [const { PacketBuffer([0; RX_BUFFER_SIZE]) }; QUEUE_SIZE];
#[repr(C, align(4096))]
struct TxBuffer([u8; TX_BUFFER_SIZE]);
static mut TX_BUFFER: TxBuffer = TxBuffer([0; TX_BUFFER_SIZE]);
static mut DMA_DOMAIN: DmaDomain = DmaDomain::new();
static mut DMA_RX_QUEUE: Option<DmaMapping> = None;
static mut DMA_TX_QUEUE: Option<DmaMapping> = None;
static mut DMA_RX_BUFFERS: Option<DmaMapping> = None;
static mut DMA_TX_BUFFER: Option<DmaMapping> = None;
static mut DEVICE_BASE: usize = 0;
static mut DEVICE_MMIO_BASE: usize = 0;
static mut DEVICE_WINDOW_SIZE: u64 = 0;
static mut MAC_ADDRESS: [u8; 6] = [0; 6];
static mut NETWORK_CONFIG: Option<nebula_core::net::DhcpConfiguration> = None;
static mut RX_LAST_USED: u16 = 0;
static mut TX_LAST_USED: u16 = 0;

const fn empty_queue() -> LegacyQueue {
    LegacyQueue {
        descriptors: [Descriptor {
            address: 0,
            length: 0,
            flags: 0,
            next: 0,
        }; QUEUE_SIZE],
        available: AvailableRing {
            flags: AVAIL_NO_INTERRUPT,
            index: 0,
            ring: [0; QUEUE_SIZE],
            _used_event: 0,
        },
        _padding: [0; PAGE_SIZE - (QUEUE_SIZE * 16) - (6 + QUEUE_SIZE * 2)],
        used: UsedRing {
            _flags: 0,
            index: 0,
            ring: [UsedElement { id: 0, length: 0 }; QUEUE_SIZE],
            _available_event: 0,
        },
    }
}

#[inline]
fn mmio_read(base: usize, offset: usize) -> u32 {
    // SAFETY: caller supplies a validated FDT-discovered MMIO window.
    unsafe { read_volatile((base + offset) as *const u32) }
}

#[inline]
fn mmio_write(base: usize, offset: usize, value: u32) {
    // SAFETY: caller supplies a validated FDT-discovered MMIO window.
    unsafe { write_volatile((base + offset) as *mut u32, value) }
}

unsafe fn dma_authorized(
    mapping: Option<DmaMapping>,
    address: u64,
    length: usize,
    access: DmaAccess,
) -> bool {
    let Some(mapping) = mapping else {
        return false;
    };
    // SAFETY: this polling transport is serialized during single-core boot.
    unsafe {
        (&*addr_of!(DMA_DOMAIN))
            .authorize(DMA_DEVICE_ID, mapping, address, length as u64, access)
            .is_ok()
    }
}

fn configure_queue(base: usize, index: u32, queue_address: u64) -> Result<(), NetError> {
    mmio_write(base, REG_QUEUE_SEL, index);
    if mmio_read(base, REG_QUEUE_NUM_MAX) < QUEUE_SIZE as u32 {
        return Err(NetError::QueueUnavailable);
    }
    if queue_address & (PAGE_SIZE as u64 - 1) != 0 {
        return Err(NetError::QueueUnavailable);
    }
    mmio_write(base, REG_QUEUE_NUM, QUEUE_SIZE as u32);
    mmio_write(base, REG_QUEUE_ALIGN, PAGE_SIZE as u32);
    mmio_write(base, REG_QUEUE_PFN, (queue_address >> 12) as u32);
    Ok(())
}

/// Negotiate the legacy transport, provision RX/TX queues and return the device MAC.
fn initialize_inner(
    base: u64,
    window_size: u64,
    reset_transport: bool,
) -> Result<[u8; 6], NetError> {
    let base = usize::try_from(base).map_err(|_| NetError::BadTransport)?;
    if base >= (1 << 30)
        || window_size < 0x200
        || mmio_read(base, REG_MAGIC) != 0x7472_6976
        || mmio_read(base, REG_DEVICE_ID) != 1
    {
        return Err(NetError::BadTransport);
    }
    if mmio_read(base, REG_VERSION) != 1 {
        return Err(NetError::UnsupportedVersion);
    }

    // Retain the discovered aperture separately from the active queue state so a
    // failed reset can be retried without exposing stale queue mappings to callers.
    unsafe {
        DEVICE_MMIO_BASE = base;
        DEVICE_WINDOW_SIZE = window_size;
        DEVICE_BASE = 0;
    }
    if reset_transport {
        crate::virtio::reset_transport(base as u64, window_size, 1)
            .map_err(|_| NetError::BadTransport)?;
    }
    mmio_write(base, REG_STATUS, STATUS_ACKNOWLEDGE);
    mmio_write(base, REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER);
    mmio_write(base, REG_DEVICE_FEATURES_SEL, 0);
    if mmio_read(base, REG_DEVICE_FEATURES) & FEATURE_MAC == 0 {
        return Err(NetError::MacUnavailable);
    }
    mmio_write(base, REG_GUEST_FEATURES_SEL, 0);
    mmio_write(base, REG_GUEST_FEATURES, FEATURE_MAC);
    mmio_write(
        base,
        REG_STATUS,
        STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK,
    );
    if mmio_read(base, REG_STATUS) & STATUS_FEATURES_OK == 0 {
        return Err(NetError::UnsupportedVersion);
    }

    // SAFETY: queue and packet storage are static, identity-mapped kernel RAM.
    unsafe {
        let rx_queue = addr_of_mut!(RX_QUEUE);
        let tx_queue = addr_of_mut!(TX_QUEUE);
        let rx_buffers = addr_of_mut!(RX_BUFFERS);
        let tx_buffer = addr_of_mut!(TX_BUFFER.0);
        (*rx_queue).available.index = QUEUE_SIZE as u16;
        (*rx_queue).used.index = 0;
        (*tx_queue).available.index = 0;
        (*tx_queue).used.index = 0;
        for index in 0..QUEUE_SIZE {
            let buffer = addr_of_mut!((*rx_buffers)[index].0) as *mut u8;
            (*rx_queue).descriptors[index] = Descriptor {
                address: buffer as u64,
                length: RX_BUFFER_SIZE as u32,
                flags: DESC_WRITE,
                next: 0,
            };
            (*rx_queue).available.ring[index] = index as u16;
        }

        let domain = addr_of_mut!(DMA_DOMAIN);
        (*domain).revoke_device(DMA_DEVICE_ID);
        DMA_RX_QUEUE = Some(
            (*domain)
                .map(
                    DMA_DEVICE_ID,
                    rx_queue as u64,
                    core::mem::size_of::<LegacyQueue>() as u64,
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| NetError::DmaViolation)?,
        );
        DMA_TX_QUEUE = Some(
            (*domain)
                .map(
                    DMA_DEVICE_ID,
                    tx_queue as u64,
                    core::mem::size_of::<LegacyQueue>() as u64,
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| NetError::DmaViolation)?,
        );
        DMA_RX_BUFFERS = Some(
            (*domain)
                .map(
                    DMA_DEVICE_ID,
                    rx_buffers as u64,
                    core::mem::size_of::<[PacketBuffer; QUEUE_SIZE]>() as u64,
                    DmaDirection::FromDevice,
                )
                .map_err(|_| NetError::DmaViolation)?,
        );
        DMA_TX_BUFFER = Some(
            (*domain)
                .map(
                    DMA_DEVICE_ID,
                    tx_buffer as u64,
                    TX_BUFFER_SIZE as u64,
                    DmaDirection::ToDevice,
                )
                .map_err(|_| NetError::DmaViolation)?,
        );
        RX_LAST_USED = 0;
        TX_LAST_USED = 0;
        let rx_address = rx_queue as u64;
        let tx_address = tx_queue as u64;
        if !dma_authorized(
            DMA_RX_QUEUE,
            rx_address,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            DMA_RX_QUEUE,
            rx_address,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceWrite,
        ) || !dma_authorized(
            DMA_TX_QUEUE,
            tx_address,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            DMA_TX_QUEUE,
            tx_address,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceWrite,
        ) || !dma_authorized(
            DMA_RX_BUFFERS,
            rx_buffers as u64,
            core::mem::size_of::<[PacketBuffer; QUEUE_SIZE]>(),
            DmaAccess::DeviceWrite,
        ) || !dma_authorized(
            DMA_TX_BUFFER,
            tx_buffer as u64,
            TX_BUFFER_SIZE,
            DmaAccess::DeviceRead,
        ) {
            (*domain).revoke_device(DMA_DEVICE_ID);
            return Err(NetError::DmaViolation);
        }

        unsafe {
            nebula_core::dma_cache::sync_for_device(
                rx_queue as usize,
                core::mem::size_of::<LegacyQueue>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                tx_queue as usize,
                core::mem::size_of::<LegacyQueue>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                rx_buffers as usize,
                core::mem::size_of::<[PacketBuffer; QUEUE_SIZE]>(),
                DmaDirection::FromDevice,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                tx_buffer as usize,
                TX_BUFFER_SIZE,
                DmaDirection::ToDevice,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        mmio_write(base, REG_GUEST_PAGE_SIZE, PAGE_SIZE as u32);
        configure_queue(base, 0, rx_address)?;
        configure_queue(base, 1, tx_address)?;
        let mut mac = [0u8; 6];
        for (index, byte) in mac.iter_mut().enumerate() {
            *byte = read_volatile((base + REG_CONFIG + index) as *const u8);
        }
        if mac.iter().all(|byte| *byte == 0) || mac[0] & 1 != 0 {
            return Err(NetError::MacUnavailable);
        }
        MAC_ADDRESS = mac;
        DEVICE_BASE = base;
    }

    fence(Ordering::SeqCst);
    mmio_write(
        base,
        REG_STATUS,
        STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
    );
    Ok(unsafe { MAC_ADDRESS })
}

/// Initialize a discovered network transport during boot.
pub fn initialize(base: u64, window_size: u64) -> Result<[u8; 6], NetError> {
    initialize_inner(base, window_size, true)
}

/// Transmit one bounded Ethernet frame through queue 1.
fn transmit(frame: &[u8]) -> Result<(), NetError> {
    if frame.len() < 14
        || frame.len() > MAX_FRAME_BYTES
        || frame.len() + VNET_HEADER_SIZE > TX_BUFFER_SIZE
    {
        return Err(NetError::PacketTooLarge);
    }
    // SAFETY: called during single-core boot; the single TX queue is not shared.
    unsafe {
        if DEVICE_BASE == 0 {
            return Err(NetError::BadTransport);
        }
        let queue = addr_of_mut!(TX_QUEUE);
        let buffer = addr_of_mut!(TX_BUFFER.0) as *mut u8;
        if !dma_authorized(
            DMA_TX_QUEUE,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            DMA_TX_QUEUE,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceWrite,
        ) || !dma_authorized(
            DMA_TX_BUFFER,
            buffer as u64,
            frame.len() + VNET_HEADER_SIZE,
            DmaAccess::DeviceRead,
        ) {
            return Err(NetError::DmaViolation);
        }
        core::ptr::write_bytes(buffer, 0, VNET_HEADER_SIZE);
        core::ptr::copy_nonoverlapping(frame.as_ptr(), buffer.add(VNET_HEADER_SIZE), frame.len());
        (*queue).descriptors[0] = Descriptor {
            address: buffer as u64,
            length: (frame.len() + VNET_HEADER_SIZE) as u32,
            flags: 0,
            next: 0,
        };
        let available = read_volatile(addr_of!((*queue).available.index));
        let slot = (available as usize) & (QUEUE_SIZE - 1);
        write_volatile(addr_of_mut!((*queue).available.ring[slot]), 0);
        write_volatile(
            addr_of_mut!((*queue).available.index),
            available.wrapping_add(1),
        );
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                queue as usize,
                core::mem::size_of::<LegacyQueue>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                buffer as usize,
                frame.len() + VNET_HEADER_SIZE,
                DmaDirection::ToDevice,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        fence(Ordering::SeqCst);
        mmio_write(DEVICE_BASE, REG_QUEUE_NOTIFY, 1);

        // The frame has been published and the device notified. Suppress only
        // this completion observation so recovery must treat the outcome as ambiguous.
        if NET_TIMEOUT_TEST_ENABLED && TX_TIMEOUT_INJECTION_ARMED {
            TX_TIMEOUT_INJECTION_ARMED = false;
            TX_TIMEOUT_INJECTION_FIRED = true;
            return Err(NetError::TxTimeout);
        }

        for _ in 0..POLL_LIMIT {
            unsafe {
                nebula_core::dma_cache::sync_for_cpu(
                    addr_of!((*queue).used) as usize,
                    core::mem::size_of::<UsedRing>(),
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| NetError::DmaViolation)?;
            }
            fence(Ordering::SeqCst);
            let used = read_volatile(addr_of!((*queue).used.index));
            if used != TX_LAST_USED {
                let slot = (TX_LAST_USED as usize) & (QUEUE_SIZE - 1);
                let id = read_volatile(addr_of!((*queue).used.ring[slot].id));
                TX_LAST_USED = TX_LAST_USED.wrapping_add(1);
                return if id == 0 {
                    Ok(())
                } else {
                    Err(NetError::InvalidCompletion)
                };
            }
            core::hint::spin_loop();
        }
    }
    Err(NetError::TxTimeout)
}

/// Poll queue 0 for a DHCP OFFER and return only after recycling the RX descriptor.
fn receive_dhcp_offer(
    transaction_id: u32,
) -> Result<nebula_core::net::DhcpConfiguration, NetError> {
    // SAFETY: called during single-core boot; RX queue ownership is local to this poller.
    unsafe {
        let queue = addr_of_mut!(RX_QUEUE);
        let buffers = addr_of_mut!(RX_BUFFERS);
        for _ in 0..POLL_LIMIT {
            unsafe {
                nebula_core::dma_cache::sync_for_cpu(
                    addr_of!((*queue).used) as usize,
                    core::mem::size_of::<UsedRing>(),
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| NetError::DmaViolation)?;
            }
            fence(Ordering::SeqCst);
            let used = read_volatile(addr_of!((*queue).used.index));
            if used == RX_LAST_USED {
                core::hint::spin_loop();
                continue;
            }
            let ring_slot = (RX_LAST_USED as usize) & (QUEUE_SIZE - 1);
            let completion = read_volatile(addr_of!((*queue).used.ring[ring_slot]));
            RX_LAST_USED = RX_LAST_USED.wrapping_add(1);
            if completion.id >= QUEUE_SIZE as u32 {
                return Err(NetError::InvalidCompletion);
            }
            let id = completion.id as usize;
            let length = completion.length as usize;
            let valid_dma = dma_authorized(
                DMA_RX_QUEUE,
                queue as u64,
                core::mem::size_of::<LegacyQueue>(),
                DmaAccess::DeviceWrite,
            ) && dma_authorized(
                DMA_RX_QUEUE,
                queue as u64,
                core::mem::size_of::<LegacyQueue>(),
                DmaAccess::DeviceRead,
            ) && dma_authorized(
                DMA_RX_BUFFERS,
                addr_of!((*buffers)[id].0) as u64,
                RX_BUFFER_SIZE,
                DmaAccess::DeviceWrite,
            );
            if !valid_dma {
                return Err(NetError::DmaViolation);
            }
            unsafe {
                nebula_core::dma_cache::sync_for_cpu(
                    addr_of!((*buffers)[id].0) as usize,
                    RX_BUFFER_SIZE,
                    DmaDirection::FromDevice,
                )
                .map_err(|_| NetError::DmaViolation)?;
            }
            let accepted = if length >= VNET_HEADER_SIZE && length <= RX_BUFFER_SIZE {
                let bytes = &(*buffers)[id].0;
                nebula_core::net::parse_dhcp_offer(&bytes[VNET_HEADER_SIZE..length], transaction_id)
            } else {
                None
            };
            let available = read_volatile(addr_of!((*queue).available.index));
            let available_slot = (available as usize) & (QUEUE_SIZE - 1);
            write_volatile(
                addr_of_mut!((*queue).available.ring[available_slot]),
                id as u16,
            );
            write_volatile(
                addr_of_mut!((*queue).available.index),
                available.wrapping_add(1),
            );
            unsafe {
                nebula_core::dma_cache::sync_for_device(
                    addr_of!((*queue).available) as usize,
                    core::mem::size_of::<AvailableRing>(),
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| NetError::DmaViolation)?;
            }
            unsafe {
                nebula_core::dma_cache::sync_for_device(
                    addr_of!((*buffers)[id].0) as usize,
                    RX_BUFFER_SIZE,
                    DmaDirection::FromDevice,
                )
                .map_err(|_| NetError::DmaViolation)?;
            }
            fence(Ordering::SeqCst);
            mmio_write(DEVICE_BASE, REG_QUEUE_NOTIFY, 0);
            if let Some(configuration) = accepted {
                return Ok(configuration);
            }
        }
    }
    Err(NetError::RxTimeout)
}

/// Reset the transport and revoke its DMA grants before the recovery controller
/// advances from Quiescing to ResetPending. A failed reset leaves old mappings
/// intact but keeps the device unavailable to all driver entry points.
pub fn quiesce_for_recovery() -> Result<(), NetError> {
    let (base, size) = unsafe { (DEVICE_MMIO_BASE, DEVICE_WINDOW_SIZE) };
    if base == 0 || size == 0 {
        return Err(NetError::BadTransport);
    }
    unsafe {
        DEVICE_BASE = 0;
    }
    crate::virtio::reset_transport(base as u64, size, 1).map_err(|_| NetError::BadTransport)?;
    // The transport has acknowledged status zero, so it can no longer own these
    // queue or packet buffers. Revoke only after that acknowledgement.
    unsafe {
        let domain = addr_of_mut!(DMA_DOMAIN);
        (*domain).revoke_device(DMA_DEVICE_ID);
        DMA_RX_QUEUE = None;
        DMA_TX_QUEUE = None;
        DMA_RX_BUFFERS = None;
        DMA_TX_BUFFER = None;
    }
    Ok(())
}

/// Rebuild the network queues after the recovery controller has observed quiescence.
/// The reset is performed by quiesce_for_recovery before this function is called.
pub fn reinitialize_after_recovery() -> Result<(), NetError> {
    let (base, size) = unsafe { (DEVICE_MMIO_BASE, DEVICE_WINDOW_SIZE) };
    if base == 0 || size == 0 {
        return Err(NetError::BadTransport);
    }
    initialize_inner(base as u64, size, false).map(|_| ())
}

/// Arm a one-shot post-notify TX completion-loss injection in qualification builds.
pub fn arm_timeout_injection() {
    if NET_TIMEOUT_TEST_ENABLED {
        unsafe {
            TX_TIMEOUT_INJECTION_ARMED = true;
            TX_TIMEOUT_INJECTION_FIRED = false;
        }
    }
}

/// Whether the one-shot TX completion-loss injection was fired.
pub fn timeout_injection_fired() -> bool {
    unsafe { TX_TIMEOUT_INJECTION_FIRED }
}

/// Transmit one validated Ethernet-II frame through the kernel-owned TX queue.
pub fn send_frame(frame: &[u8]) -> Result<(), NetError> {
    transmit(frame)
}

/// Poll one completed RX descriptor and copy its Ethernet frame to a kernel buffer.
/// Returns None immediately when no packet is queued; descriptors are always recycled.
pub fn receive_frame(output: &mut [u8]) -> Result<Option<usize>, NetError> {
    // SAFETY: this API is serialized by the kernel syscall critical section on one CPU.
    unsafe {
        if DEVICE_BASE == 0 {
            return Err(NetError::BadTransport);
        }
        let queue = addr_of_mut!(RX_QUEUE);
        let buffers = addr_of_mut!(RX_BUFFERS);
        unsafe {
            nebula_core::dma_cache::sync_for_cpu(
                addr_of!((*queue).used) as usize,
                core::mem::size_of::<UsedRing>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        let used = read_volatile(addr_of!((*queue).used.index));
        if used == RX_LAST_USED {
            return Ok(None);
        }
        let ring_slot = (RX_LAST_USED as usize) & (QUEUE_SIZE - 1);
        let completion = read_volatile(addr_of!((*queue).used.ring[ring_slot]));
        RX_LAST_USED = RX_LAST_USED.wrapping_add(1);
        if completion.id >= QUEUE_SIZE as u32 {
            return Err(NetError::InvalidCompletion);
        }
        let id = completion.id as usize;
        let length = completion.length as usize;
        let valid_dma = dma_authorized(
            DMA_RX_QUEUE,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceRead,
        ) && dma_authorized(
            DMA_RX_QUEUE,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceWrite,
        ) && dma_authorized(
            DMA_RX_BUFFERS,
            addr_of!((*buffers)[id].0) as u64,
            RX_BUFFER_SIZE,
            DmaAccess::DeviceWrite,
        );
        if !valid_dma {
            return Err(NetError::DmaViolation);
        }
        unsafe {
            nebula_core::dma_cache::sync_for_cpu(
                addr_of!((*buffers)[id].0) as usize,
                RX_BUFFER_SIZE,
                DmaDirection::FromDevice,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        let frame_len = length.saturating_sub(VNET_HEADER_SIZE);
        let valid_length = length >= VNET_HEADER_SIZE + 14
            && length <= RX_BUFFER_SIZE
            && frame_len <= MAX_FRAME_BYTES;
        let copied = if valid_length && frame_len <= output.len() {
            output[..frame_len]
                .copy_from_slice(&(*buffers)[id].0[VNET_HEADER_SIZE..VNET_HEADER_SIZE + frame_len]);
            Some(frame_len)
        } else {
            None
        };
        // Recycle the exact descriptor only after all packet bytes have been copied.
        let available = read_volatile(addr_of!((*queue).available.index));
        let available_slot = (available as usize) & (QUEUE_SIZE - 1);
        write_volatile(
            addr_of_mut!((*queue).available.ring[available_slot]),
            id as u16,
        );
        write_volatile(
            addr_of_mut!((*queue).available.index),
            available.wrapping_add(1),
        );
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                addr_of!((*queue).available) as usize,
                core::mem::size_of::<AvailableRing>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                addr_of!((*buffers)[id].0) as usize,
                RX_BUFFER_SIZE,
                DmaDirection::FromDevice,
            )
            .map_err(|_| NetError::DmaViolation)?;
        }
        fence(Ordering::SeqCst);
        mmio_write(DEVICE_BASE, REG_QUEUE_NOTIFY, 0);
        if !valid_length {
            return Err(NetError::InvalidCompletion);
        }
        if frame_len > output.len() {
            return Err(NetError::PacketTooLarge);
        }
        return Ok(copied);
    }
}

/// Send DHCPDISCOVER and require a matching DHCP OFFER from the QEMU user network.
pub fn dhcp_smoke_test() -> Result<nebula_core::net::DhcpConfiguration, NetError> {
    let mut packet = [0u8; nebula_core::net::DHCP_FRAME_LEN];
    let mac = unsafe { MAC_ADDRESS };
    let length = nebula_core::net::build_dhcp_discover(mac, DHCP_XID, &mut packet)
        .map_err(|_| NetError::PacketTooLarge)?;
    transmit(&packet[..length])?;
    let mut configuration = receive_dhcp_offer(DHCP_XID)?;
    configuration.mac = mac;
    // SAFETY: DHCP setup runs once during single-core boot before userspace is started.
    unsafe {
        NETWORK_CONFIG = Some(configuration);
    }
    Ok(configuration)
}

/// Return the validated lease captured during the boot-time DHCP exchange.
pub fn configuration() -> Option<nebula_core::net::DhcpConfiguration> {
    // SAFETY: the lease is initialized during boot and updated only by the
    // single-core network syscall while userspace is serialized.
    unsafe { NETWORK_CONFIG }
}

/// Replace the active DHCP lease after a userspace-validated ACK.
/// The network service must hold the network WRITE capability.
pub fn update_configuration(
    configuration: nebula_core::net::DhcpConfiguration,
) -> Result<(), NetError> {
    let current = unsafe { NETWORK_CONFIG }.ok_or(NetError::BadTransport)?;
    if configuration.mac != current.mac
        || configuration.address == [0, 0, 0, 0]
        || configuration.address[0] >= 224
        || configuration.prefix > 32
        || configuration.gateway == [0, 0, 0, 0]
        || configuration.lease_seconds == 0
        || configuration.server == [0, 0, 0, 0]
        || configuration.server[0] >= 224
    {
        return Err(NetError::BadTransport);
    }
    unsafe {
        NETWORK_CONFIG = Some(configuration);
    }
    Ok(())
}
