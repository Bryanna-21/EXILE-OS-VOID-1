//! Minimal polling VirtIO-MMIO v1 block reader for the QEMU virt baseline.
//! DMA uses identity-mapped, page-aligned kernel memory. Only sector reads are exposed.

use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};
use nebula_core::dma::{DmaAccess, DmaDirection, DmaDomain, DmaMapping};

const PAGE_SIZE: usize = 4096;
const QUEUE_SIZE: usize = 8;
const DESC_NEXT: u16 = 1;
const DESC_WRITE: u16 = 2;
const AVAIL_NO_INTERRUPT: u16 = 1;
const STATUS_ACKNOWLEDGE: u32 = 1;
const STATUS_DRIVER: u32 = 2;
const STATUS_DRIVER_OK: u32 = 4;
const STATUS_FEATURES_OK: u32 = 8;
const REG_MAGIC: usize = 0x000;
const REG_VERSION: usize = 0x004;
const REG_DEVICE_ID: usize = 0x008;
const REG_GUEST_FEATURES: usize = 0x020;
const REG_GUEST_FEATURES_SEL: usize = 0x024;
const REG_GUEST_PAGE_SIZE: usize = 0x028;
const REG_QUEUE_SEL: usize = 0x030;
const REG_QUEUE_NUM_MAX: usize = 0x034;
const REG_QUEUE_NUM: usize = 0x038;
const REG_QUEUE_ALIGN: usize = 0x03c;
const REG_QUEUE_PFN: usize = 0x040;
const REG_QUEUE_NOTIFY: usize = 0x050;
const REG_DEVICE_FEATURES: usize = 0x010;
const REG_DEVICE_FEATURES_SEL: usize = 0x014;
const REG_STATUS: usize = 0x070;
const REG_CONFIG: usize = 0x100;
const REQUEST_READ: u32 = 0;
const REQUEST_FLUSH: u32 = 4;
const FEATURE_FLUSH: u32 = 1 << 9;

const fn negotiate_features(offered: u32) -> u32 {
    offered & FEATURE_FLUSH
}
const SECTOR_BYTES: usize = 512;
const POLL_LIMIT: usize = 20_000_000;

/// Enabled only in the dedicated VirtIO recovery qualification build.
pub const BLOCK_TIMEOUT_TEST_ENABLED: bool = option_env!("NEBULA_BLOCK_TIMEOUT_TEST").is_some();
static mut BLOCK_TIMEOUT_INJECTION_ARMED: bool = false;
static mut BLOCK_TIMEOUT_INJECTION_FIRED: bool = false;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockError {
    BadTransport,
    UnsupportedVersion,
    QueueUnavailable,
    CapacityUnavailable,
    SectorOutOfRange,
    Timeout,
    IoError(u8),
    DmaViolation,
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

#[repr(C, align(4))]
#[derive(Clone, Copy)]
struct UsedElement {
    _id: u32,
    _length: u32,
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

#[repr(C)]
struct BlockRequest {
    request_type: u32,
    reserved: u32,
    sector: u64,
}

static mut QUEUE: LegacyQueue = LegacyQueue {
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
        ring: [UsedElement { _id: 0, _length: 0 }; QUEUE_SIZE],
        _available_event: 0,
    },
};
#[repr(C, align(4096))]
struct AlignedBlockRequest(BlockRequest);
static mut REQUEST: AlignedBlockRequest = AlignedBlockRequest(BlockRequest {
    request_type: REQUEST_READ,
    reserved: 0,
    sector: 0,
});
#[repr(C, align(4096))]
struct BlockData([u8; SECTOR_BYTES]);
#[repr(C, align(4096))]
struct BlockStatus(u8);
static mut DATA: BlockData = BlockData([0; SECTOR_BYTES]);
static mut REQUEST_STATUS: BlockStatus = BlockStatus(0xff);
static mut DEVICE_BASE: usize = 0;
static mut DEVICE_MMIO_BASE: usize = 0;
static mut DEVICE_WINDOW_SIZE: u64 = 0;
static mut CAPACITY_SECTORS: u64 = 0;
static mut FLUSH_SUPPORTED: bool = false;
static mut LAST_USED_INDEX: u16 = 0;
const DMA_DEVICE_ID: u32 = 1;
static mut DMA_DOMAIN: DmaDomain = DmaDomain::new();
static mut DMA_QUEUE_MAPPING: Option<DmaMapping> = None;
static mut DMA_REQUEST_MAPPING: Option<DmaMapping> = None;
static mut DMA_DATA_MAPPING: Option<DmaMapping> = None;
static mut DMA_STATUS_MAPPING: Option<DmaMapping> = None;

/// Check that the exact address range and access direction were granted to this device.
unsafe fn dma_authorized(
    mapping: Option<DmaMapping>,
    address: u64,
    length: usize,
    access: DmaAccess,
) -> bool {
    let Some(mapping) = mapping else {
        return false;
    };
    // SAFETY: this single-request driver is serialized by the kernel's IRQ-masked lock.
    unsafe {
        (&*addr_of!(DMA_DOMAIN))
            .authorize(DMA_DEVICE_ID, mapping, address, length as u64, access)
            .is_ok()
    }
}

#[inline]
fn mmio_read(base: usize, offset: usize) -> u32 {
    // SAFETY: callers pass an FDT-discovered VirtIO-MMIO register window.
    unsafe { read_volatile((base + offset) as *const u32) }
}

#[inline]
fn mmio_write(base: usize, offset: usize, value: u32) {
    // SAFETY: callers pass an FDT-discovered VirtIO-MMIO register window.
    unsafe { write_volatile((base + offset) as *mut u32, value) }
}

/// Initialize a legacy VirtIO-MMIO v1 block transport and its polling queue.
pub fn initialize(base: u64, window_size: u64) -> Result<u64, BlockError> {
    initialize_inner(base, window_size, true)
}

/// Initialize or rebuild the polling queue. Recovery callers must reset the
/// transport and revoke old DMA grants before passing reset=false.
fn initialize_inner(base: u64, window_size: u64, reset: bool) -> Result<u64, BlockError> {
    let base = usize::try_from(base).map_err(|_| BlockError::BadTransport)?;
    if window_size < 0x200
        || mmio_read(base, REG_MAGIC) != 0x7472_6976
        || mmio_read(base, REG_DEVICE_ID) != 2
    {
        return Err(BlockError::BadTransport);
    }
    if mmio_read(base, REG_VERSION) != 1 {
        return Err(BlockError::UnsupportedVersion);
    }

    if reset {
        crate::virtio::reset_transport(base as u64, window_size, 2)
            .map_err(|_| BlockError::BadTransport)?;
    }
    mmio_write(base, REG_STATUS, STATUS_ACKNOWLEDGE);
    mmio_write(base, REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER);
    // Negotiate only the optional legacy VirtIO block flush feature. Unknown
    // feature bits remain disabled; a missing bit must never imply durability.
    mmio_write(base, REG_DEVICE_FEATURES_SEL, 0);
    let offered_features = mmio_read(base, REG_DEVICE_FEATURES);
    let negotiated_features = negotiate_features(offered_features);
    mmio_write(base, REG_GUEST_FEATURES_SEL, 0);
    mmio_write(base, REG_GUEST_FEATURES, negotiated_features);
    mmio_write(
        base,
        REG_STATUS,
        STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK,
    );
    if mmio_read(base, REG_STATUS) & STATUS_FEATURES_OK == 0 {
        return Err(BlockError::UnsupportedVersion);
    }
    mmio_write(base, REG_QUEUE_SEL, 0);
    let maximum = mmio_read(base, REG_QUEUE_NUM_MAX) as usize;
    if maximum < QUEUE_SIZE {
        return Err(BlockError::QueueUnavailable);
    }

    // SAFETY: QUEUE is a single static, 4096-byte-aligned contiguous DMA region.
    unsafe {
        let queue = addr_of_mut!(QUEUE);
        (*queue).available.flags = AVAIL_NO_INTERRUPT;
        (*queue).available.index = 0;
        (*queue).used.index = 0;
        (*queue).descriptors = [Descriptor {
            address: 0,
            length: 0,
            flags: 0,
            next: 0,
        }; QUEUE_SIZE];
        let queue_address = queue as u64;
        if queue_address & (PAGE_SIZE as u64 - 1) != 0 {
            return Err(BlockError::QueueUnavailable);
        }
        let request = addr_of_mut!(REQUEST.0);
        let data = addr_of_mut!(DATA.0);
        let status = addr_of_mut!(REQUEST_STATUS.0);
        let domain = addr_of_mut!(DMA_DOMAIN);
        (*domain).revoke_device(DMA_DEVICE_ID);
        DMA_QUEUE_MAPPING = Some(
            (*domain)
                .map(
                    DMA_DEVICE_ID,
                    queue_address,
                    core::mem::size_of::<LegacyQueue>() as u64,
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| BlockError::DmaViolation)?,
        );
        DMA_REQUEST_MAPPING = Some(
            (*domain)
                .map(
                    DMA_DEVICE_ID,
                    request as u64,
                    core::mem::size_of::<BlockRequest>() as u64,
                    DmaDirection::ToDevice,
                )
                .map_err(|_| BlockError::DmaViolation)?,
        );
        DMA_DATA_MAPPING = Some(
            (*domain)
                .map(
                    DMA_DEVICE_ID,
                    data as u64,
                    SECTOR_BYTES as u64,
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| BlockError::DmaViolation)?,
        );
        DMA_STATUS_MAPPING = Some(
            (*domain)
                .map(DMA_DEVICE_ID, status as u64, 1, DmaDirection::FromDevice)
                .map_err(|_| BlockError::DmaViolation)?,
        );
        if !dma_authorized(
            DMA_QUEUE_MAPPING,
            queue_address,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            DMA_QUEUE_MAPPING,
            queue_address,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceWrite,
        ) {
            (*domain).revoke_device(DMA_DEVICE_ID);
            return Err(BlockError::DmaViolation);
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                queue as usize,
                core::mem::size_of::<LegacyQueue>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        mmio_write(base, REG_GUEST_PAGE_SIZE, PAGE_SIZE as u32);
        mmio_write(base, REG_QUEUE_NUM, QUEUE_SIZE as u32);
        mmio_write(base, REG_QUEUE_ALIGN, PAGE_SIZE as u32);
        mmio_write(base, REG_QUEUE_PFN, (queue_address >> 12) as u32);
        REQUEST_STATUS.0 = 0xff;
        LAST_USED_INDEX = 0;
    }

    mmio_write(
        base,
        REG_STATUS,
        STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
    );
    let capacity =
        u64::from(mmio_read(base, REG_CONFIG)) | (u64::from(mmio_read(base, REG_CONFIG + 4)) << 32);
    if capacity == 0 {
        return Err(BlockError::CapacityUnavailable);
    }
    // SAFETY: initialization is performed once during single-core boot.
    unsafe {
        DEVICE_BASE = base;
        DEVICE_MMIO_BASE = base;
        DEVICE_WINDOW_SIZE = window_size;
        CAPACITY_SECTORS = capacity;
        FLUSH_SUPPORTED = negotiated_features & FEATURE_FLUSH != 0;
    }
    Ok(capacity)
}

/// Reset the transport before revoking DMA grants. If reset is not acknowledged,
/// the old mappings remain intact and the device stays unavailable.
pub fn quiesce_for_recovery() -> Result<(), BlockError> {
    let (base, size) = unsafe { (DEVICE_MMIO_BASE, DEVICE_WINDOW_SIZE) };
    if base == 0 || size == 0 {
        return Err(BlockError::BadTransport);
    }
    unsafe {
        DEVICE_BASE = 0;
    }
    crate::virtio::reset_transport(base as u64, size, 2).map_err(|_| BlockError::BadTransport)?;
    // SAFETY: the device has acknowledged status zero, so it can no longer
    // access the queue, request, data or status buffers.
    unsafe {
        let domain = addr_of_mut!(DMA_DOMAIN);
        (*domain).revoke_device(DMA_DEVICE_ID);
        DMA_QUEUE_MAPPING = None;
        DMA_REQUEST_MAPPING = None;
        DMA_DATA_MAPPING = None;
        DMA_STATUS_MAPPING = None;
    }
    Ok(())
}

/// Rebuild the block queue after quiesce_for_recovery completed successfully.
/// The timed-out request is intentionally not retried because a write may have
/// reached media even when its completion was lost.
pub fn reinitialize_after_recovery() -> Result<u64, BlockError> {
    let (base, size) = unsafe { (DEVICE_MMIO_BASE, DEVICE_WINDOW_SIZE) };
    if base == 0 || size == 0 {
        return Err(BlockError::BadTransport);
    }
    initialize_inner(base as u64, size, false)
}

/// Write one 512-byte sector through the configured polling virtqueue.
///
/// The caller must serialize access to this single-request queue and provide a
/// kernel-owned buffer. User pointers must never be passed directly to this driver.
pub fn write_sector(sector: u64, input: &[u8; SECTOR_BYTES]) -> Result<(), BlockError> {
    // SAFETY: this early boot driver is serialized on the single kernel core.
    unsafe {
        if DEVICE_BASE == 0 {
            return Err(BlockError::BadTransport);
        }
        if sector >= CAPACITY_SECTORS {
            return Err(BlockError::SectorOutOfRange);
        }
        REQUEST.0.request_type = 1; // VIRTIO_BLK_T_OUT
        REQUEST.0.reserved = 0;
        REQUEST.0.sector = sector;
        REQUEST_STATUS.0 = 0xff;

        let queue = addr_of_mut!(QUEUE);
        let request = addr_of_mut!(REQUEST.0);
        let data = addr_of_mut!(DATA.0) as *mut u8;
        let status = addr_of_mut!(REQUEST_STATUS.0);
        if !dma_authorized(
            DMA_QUEUE_MAPPING,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            DMA_QUEUE_MAPPING,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceWrite,
        ) || !dma_authorized(
            DMA_REQUEST_MAPPING,
            request as u64,
            core::mem::size_of::<BlockRequest>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            DMA_DATA_MAPPING,
            data as u64,
            SECTOR_BYTES,
            DmaAccess::DeviceRead,
        ) || !dma_authorized(DMA_STATUS_MAPPING, status as u64, 1, DmaAccess::DeviceWrite)
        {
            return Err(BlockError::DmaViolation);
        }
        for (index, byte) in input.iter().enumerate() {
            write_volatile(data.add(index), *byte);
        }

        (*queue).descriptors[0] = Descriptor {
            address: request as u64,
            length: core::mem::size_of::<BlockRequest>() as u32,
            flags: DESC_NEXT,
            next: 1,
        };
        (*queue).descriptors[1] = Descriptor {
            address: data as u64,
            length: SECTOR_BYTES as u32,
            flags: DESC_NEXT,
            next: 2,
        };
        (*queue).descriptors[2] = Descriptor {
            address: status as u64,
            length: 1,
            flags: DESC_WRITE,
            next: 0,
        };

        let available_index = read_volatile(addr_of!((*queue).available.index));
        let ring_slot = (available_index as usize) & (QUEUE_SIZE - 1);
        write_volatile(addr_of_mut!((*queue).available.ring[ring_slot]), 0);
        write_volatile(
            addr_of_mut!((*queue).available.index),
            available_index.wrapping_add(1),
        );
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                queue as usize,
                core::mem::size_of::<LegacyQueue>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                request as usize,
                core::mem::size_of::<BlockRequest>(),
                DmaDirection::ToDevice,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                data as usize,
                SECTOR_BYTES,
                DmaDirection::ToDevice,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(status as usize, 1, DmaDirection::FromDevice)
                .map_err(|_| BlockError::DmaViolation)?;
        }
        fence(Ordering::SeqCst);
        mmio_write(DEVICE_BASE, REG_QUEUE_NOTIFY, 0);

        let mut completed = false;
        for _ in 0..POLL_LIMIT {
            unsafe {
                nebula_core::dma_cache::sync_for_cpu(
                    addr_of!((*queue).used) as usize,
                    core::mem::size_of::<UsedRing>(),
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| BlockError::DmaViolation)?;
            }
            fence(Ordering::SeqCst);
            let used_index = read_volatile(addr_of!((*queue).used.index));
            if used_index != LAST_USED_INDEX {
                LAST_USED_INDEX = used_index;
                completed = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !completed {
            return Err(BlockError::Timeout);
        }
        unsafe {
            nebula_core::dma_cache::sync_for_cpu(status as usize, 1, DmaDirection::FromDevice)
                .map_err(|_| BlockError::DmaViolation)?;
        }
        fence(Ordering::SeqCst);
        let request_status = read_volatile(status);
        if request_status != 0 {
            return Err(BlockError::IoError(request_status));
        }
    }
    Ok(())
}

/// Whether the transport and device negotiated VIRTIO_BLK_F_FLUSH.
pub fn supports_flush() -> bool {
    unsafe { FLUSH_SUPPORTED }
}

/// Submit VIRTIO_BLK_T_FLUSH only when the device explicitly advertised it.
/// The request is never emulated with a successful no-op.
pub fn flush() -> Result<(), BlockError> {
    unsafe {
        if DEVICE_BASE == 0 {
            return Err(BlockError::BadTransport);
        }
        if !FLUSH_SUPPORTED {
            return Err(BlockError::UnsupportedVersion);
        }
        REQUEST.0.request_type = REQUEST_FLUSH;
        REQUEST.0.reserved = 0;
        REQUEST.0.sector = 0;
        REQUEST_STATUS.0 = 0xff;

        let queue = addr_of_mut!(QUEUE);
        let request = addr_of_mut!(REQUEST.0);
        let status = addr_of_mut!(REQUEST_STATUS.0);
        if !dma_authorized(
            DMA_QUEUE_MAPPING,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            DMA_QUEUE_MAPPING,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceWrite,
        ) || !dma_authorized(
            DMA_REQUEST_MAPPING,
            request as u64,
            core::mem::size_of::<BlockRequest>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(DMA_STATUS_MAPPING, status as u64, 1, DmaAccess::DeviceWrite)
        {
            return Err(BlockError::DmaViolation);
        }

        (*queue).descriptors[0] = Descriptor {
            address: request as u64,
            length: core::mem::size_of::<BlockRequest>() as u32,
            flags: DESC_NEXT,
            next: 1,
        };
        (*queue).descriptors[1] = Descriptor {
            address: status as u64,
            length: 1,
            flags: DESC_WRITE,
            next: 0,
        };

        let available_index = read_volatile(addr_of!((*queue).available.index));
        let ring_slot = (available_index as usize) & (QUEUE_SIZE - 1);
        write_volatile(addr_of_mut!((*queue).available.ring[ring_slot]), 0);
        write_volatile(
            addr_of_mut!((*queue).available.index),
            available_index.wrapping_add(1),
        );
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                queue as usize,
                core::mem::size_of::<LegacyQueue>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                request as usize,
                core::mem::size_of::<BlockRequest>(),
                DmaDirection::ToDevice,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(status as usize, 1, DmaDirection::FromDevice)
                .map_err(|_| BlockError::DmaViolation)?;
        }
        fence(Ordering::SeqCst);
        mmio_write(DEVICE_BASE, REG_QUEUE_NOTIFY, 0);

        let mut completed = false;
        for _ in 0..POLL_LIMIT {
            unsafe {
                nebula_core::dma_cache::sync_for_cpu(
                    addr_of!((*queue).used) as usize,
                    core::mem::size_of::<UsedRing>(),
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| BlockError::DmaViolation)?;
            }
            fence(Ordering::SeqCst);
            let used_index = read_volatile(addr_of!((*queue).used.index));
            if used_index != LAST_USED_INDEX {
                LAST_USED_INDEX = used_index;
                completed = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !completed {
            return Err(BlockError::Timeout);
        }
        unsafe {
            nebula_core::dma_cache::sync_for_cpu(status as usize, 1, DmaDirection::FromDevice)
                .map_err(|_| BlockError::DmaViolation)?;
        }
        fence(Ordering::SeqCst);
        let request_status = read_volatile(status);
        if request_status != 0 {
            return Err(BlockError::IoError(request_status));
        }
    }
    Ok(())
}

/// Arm a one-shot post-notify block completion-loss injection in qualification builds.
pub fn arm_timeout_injection() {
    if BLOCK_TIMEOUT_TEST_ENABLED {
        unsafe {
            BLOCK_TIMEOUT_INJECTION_ARMED = true;
            BLOCK_TIMEOUT_INJECTION_FIRED = false;
        }
    }
}

/// Whether the one-shot block completion-loss injection was fired.
pub fn timeout_injection_fired() -> bool {
    unsafe { BLOCK_TIMEOUT_INJECTION_FIRED }
}

/// Read one 512-byte sector through the configured polling virtqueue.
pub fn read_sector(sector: u64, output: &mut [u8; SECTOR_BYTES]) -> Result<(), BlockError> {
    // SAFETY: this early boot driver is serialized on the single kernel core.
    unsafe {
        if DEVICE_BASE == 0 {
            return Err(BlockError::BadTransport);
        }
        if sector >= CAPACITY_SECTORS {
            return Err(BlockError::SectorOutOfRange);
        }
        REQUEST.0.request_type = REQUEST_READ;
        REQUEST.0.reserved = 0;
        REQUEST.0.sector = sector;
        REQUEST_STATUS.0 = 0xff;

        let queue = addr_of_mut!(QUEUE);
        let request = addr_of_mut!(REQUEST.0);
        let data = addr_of_mut!(DATA.0) as *mut u8;
        let status = addr_of_mut!(REQUEST_STATUS.0);
        if !dma_authorized(
            DMA_QUEUE_MAPPING,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            DMA_QUEUE_MAPPING,
            queue as u64,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceWrite,
        ) || !dma_authorized(
            DMA_REQUEST_MAPPING,
            request as u64,
            core::mem::size_of::<BlockRequest>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            DMA_DATA_MAPPING,
            data as u64,
            SECTOR_BYTES,
            DmaAccess::DeviceWrite,
        ) || !dma_authorized(DMA_STATUS_MAPPING, status as u64, 1, DmaAccess::DeviceWrite)
        {
            return Err(BlockError::DmaViolation);
        }

        (*queue).descriptors[0] = Descriptor {
            address: request as u64,
            length: core::mem::size_of::<BlockRequest>() as u32,
            flags: DESC_NEXT,
            next: 1,
        };
        (*queue).descriptors[1] = Descriptor {
            address: data as u64,
            length: SECTOR_BYTES as u32,
            flags: DESC_NEXT | DESC_WRITE,
            next: 2,
        };
        (*queue).descriptors[2] = Descriptor {
            address: status as u64,
            length: 1,
            flags: DESC_WRITE,
            next: 0,
        };

        let available_index = read_volatile(addr_of!((*queue).available.index));
        let ring_slot = (available_index as usize) & (QUEUE_SIZE - 1);
        write_volatile(addr_of_mut!((*queue).available.ring[ring_slot]), 0);
        write_volatile(
            addr_of_mut!((*queue).available.index),
            available_index.wrapping_add(1),
        );
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                queue as usize,
                core::mem::size_of::<LegacyQueue>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                request as usize,
                core::mem::size_of::<BlockRequest>(),
                DmaDirection::ToDevice,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                data as usize,
                SECTOR_BYTES,
                DmaDirection::FromDevice,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(status as usize, 1, DmaDirection::FromDevice)
                .map_err(|_| BlockError::DmaViolation)?;
        }
        fence(Ordering::SeqCst);
        mmio_write(DEVICE_BASE, REG_QUEUE_NOTIFY, 0);

        // The request is visible to the device. Suppress this completion
        // observation once so callers must handle the result as ambiguous.
        if BLOCK_TIMEOUT_TEST_ENABLED && BLOCK_TIMEOUT_INJECTION_ARMED {
            BLOCK_TIMEOUT_INJECTION_ARMED = false;
            BLOCK_TIMEOUT_INJECTION_FIRED = true;
            return Err(BlockError::Timeout);
        }

        let mut completed = false;
        for _ in 0..POLL_LIMIT {
            unsafe {
                nebula_core::dma_cache::sync_for_cpu(
                    addr_of!((*queue).used) as usize,
                    core::mem::size_of::<UsedRing>(),
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| BlockError::DmaViolation)?;
            }
            fence(Ordering::SeqCst);
            let used_index = read_volatile(addr_of!((*queue).used.index));
            if used_index != LAST_USED_INDEX {
                LAST_USED_INDEX = used_index;
                completed = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !completed {
            return Err(BlockError::Timeout);
        }
        unsafe {
            nebula_core::dma_cache::sync_for_cpu(status as usize, 1, DmaDirection::FromDevice)
                .map_err(|_| BlockError::DmaViolation)?;
        }
        fence(Ordering::SeqCst);
        let request_status = read_volatile(status);
        if request_status != 0 {
            return Err(BlockError::IoError(request_status));
        }
        unsafe {
            nebula_core::dma_cache::sync_for_cpu(
                data as usize,
                SECTOR_BYTES,
                DmaDirection::FromDevice,
            )
            .map_err(|_| BlockError::DmaViolation)?;
        }
        for (index, byte) in output.iter_mut().enumerate() {
            *byte = read_volatile(data.add(index));
        }
    }
    Ok(())
}

#[cfg(test)]
mod feature_tests {
    use super::*;

    #[test]
    fn flush_is_negotiated_only_when_advertised() {
        assert_eq!(negotiate_features(0), 0);
        assert_eq!(negotiate_features(FEATURE_FLUSH), FEATURE_FLUSH);
        assert_eq!(negotiate_features(u32::MAX), FEATURE_FLUSH);
    }
}
