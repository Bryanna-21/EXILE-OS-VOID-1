//! Bounded polling VirtIO-MMIO v1 input event queues for QEMU virt.
//! Events remain in kernel-owned DMA buffers and cross into userspace only via SYS_INPUT_READ.

use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};
use nebula_core::dma::{DmaAccess, DmaDirection, DmaDomain, DmaMapping};

const PAGE_SIZE: usize = 4096;
const QUEUE_SIZE: usize = 8;
const MAX_DEVICES: usize = 2;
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
const REG_STATUS: usize = 0x070;
const POLL_LIMIT: usize = 100_000;
const INPUT_DEVICE_ID_BASE: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    BadTransport,
    UnsupportedVersion,
    QueueUnavailable,
    TooManyDevices,
    DmaViolation,
    InvalidCompletion,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct InputEvent {
    pub event_type: u16,
    pub code: u16,
    pub value: u32,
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
    id: u32,
    length: u32,
}

#[repr(C)]
struct UsedRing {
    flags: u16,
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

const EMPTY_DESCRIPTOR: Descriptor = Descriptor {
    address: 0,
    length: 0,
    flags: 0,
    next: 0,
};
const EMPTY_USED: UsedElement = UsedElement { id: 0, length: 0 };

#[repr(C, align(4096))]
struct DmaRegion {
    queue: LegacyQueue,
    events: [InputEvent; QUEUE_SIZE],
}

const EMPTY_QUEUE: LegacyQueue = LegacyQueue {
    descriptors: [EMPTY_DESCRIPTOR; QUEUE_SIZE],
    available: AvailableRing {
        flags: AVAIL_NO_INTERRUPT,
        index: 0,
        ring: [0; QUEUE_SIZE],
        _used_event: 0,
    },
    _padding: [0; PAGE_SIZE - (QUEUE_SIZE * 16) - (6 + QUEUE_SIZE * 2)],
    used: UsedRing {
        flags: 0,
        index: 0,
        ring: [EMPTY_USED; QUEUE_SIZE],
        _available_event: 0,
    },
};
const EMPTY_REGION: DmaRegion = DmaRegion {
    queue: EMPTY_QUEUE,
    events: [InputEvent {
        event_type: 0,
        code: 0,
        value: 0,
    }; QUEUE_SIZE],
};

static mut REGIONS: [DmaRegion; MAX_DEVICES] = [EMPTY_REGION; MAX_DEVICES];
static mut DMA_DOMAIN: DmaDomain = DmaDomain::new();
static mut DMA_MAPPINGS: [Option<DmaMapping>; MAX_DEVICES] = [None; MAX_DEVICES];
static mut DEVICE_BASES: [usize; MAX_DEVICES] = [0; MAX_DEVICES];
static mut LAST_USED: [u16; MAX_DEVICES] = [0; MAX_DEVICES];
static mut DEVICE_COUNT: usize = 0;

#[inline]
fn mmio_read(base: usize, offset: usize) -> u32 {
    // SAFETY: callers validate the FDT-provided MMIO window.
    unsafe { read_volatile((base + offset) as *const u32) }
}

#[inline]
fn mmio_write(base: usize, offset: usize, value: u32) {
    // SAFETY: callers validate the FDT-provided MMIO window.
    unsafe { write_volatile((base + offset) as *mut u32, value) }
}

unsafe fn dma_authorized(
    slot: usize,
    address: u64,
    length: usize,
    access: DmaAccess,
) -> bool {
    let Some(mapping) = (unsafe { DMA_MAPPINGS[slot] }) else {
        return false;
    };
    // SAFETY: the kernel is single-CPU and input queue access is serialized.
    unsafe {
        (&*addr_of!(DMA_DOMAIN))
            .authorize(
                INPUT_DEVICE_ID_BASE + slot as u32,
                mapping,
                address,
                length as u64,
                access,
            )
            .is_ok()
    }
}

/// Initialize one VirtIO input event queue. QEMU exposes separate keyboard and pointer devices.
pub fn initialize(base: u64, window_size: u64) -> Result<u32, InputError> {
    let base = usize::try_from(base).map_err(|_| InputError::BadTransport)?;
    if base >= (1 << 30)
        || base & 3 != 0
        || window_size < 0x200
        || mmio_read(base, REG_MAGIC) != 0x7472_6976
        || mmio_read(base, REG_DEVICE_ID) != 18
    {
        return Err(InputError::BadTransport);
    }
    if mmio_read(base, REG_VERSION) != 1 {
        return Err(InputError::UnsupportedVersion);
    }

    // SAFETY: initialization is single-threaded during boot.
    let slot = unsafe { DEVICE_COUNT };
    if slot >= MAX_DEVICES {
        return Err(InputError::TooManyDevices);
    }

    mmio_write(base, REG_STATUS, 0);
    mmio_write(base, REG_STATUS, STATUS_ACKNOWLEDGE);
    mmio_write(base, REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER);
    mmio_write(base, REG_GUEST_FEATURES_SEL, 0);
    mmio_write(base, REG_GUEST_FEATURES, 0);
    mmio_write(
        base,
        REG_STATUS,
        STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK,
    );
    if mmio_read(base, REG_STATUS) & STATUS_FEATURES_OK == 0 {
        return Err(InputError::UnsupportedVersion);
    }

    mmio_write(base, REG_QUEUE_SEL, 0);
    if mmio_read(base, REG_QUEUE_NUM_MAX) < QUEUE_SIZE as u32 {
        return Err(InputError::QueueUnavailable);
    }

    // SAFETY: each DMA region is page-aligned, static kernel memory, and uniquely owned by
    // this input device. Descriptor buffers point only inside that region.
    unsafe {
        let region = addr_of_mut!(REGIONS[slot]);
        let queue = addr_of_mut!((*region).queue);
        let queue_address = queue as u64;
        if queue_address & (PAGE_SIZE as u64 - 1) != 0
            || queue_address >> 12 > u32::MAX as u64
        {
            return Err(InputError::QueueUnavailable);
        }
        (*queue).available.flags = AVAIL_NO_INTERRUPT;
        (*queue).available.index = QUEUE_SIZE as u16;
        (*queue).used.index = 0;
        (*queue).used.flags = 0;
        for index in 0..QUEUE_SIZE {
            let event_address = addr_of_mut!((*region).events[index]) as u64;
            (*queue).descriptors[index] = Descriptor {
                address: event_address,
                length: core::mem::size_of::<InputEvent>() as u32,
                flags: DESC_WRITE,
                next: 0,
            };
            (*queue).available.ring[index] = index as u16;
            (*region).events[index] = InputEvent::default();
        }

        let domain = addr_of_mut!(DMA_DOMAIN);
        let device_id = INPUT_DEVICE_ID_BASE + slot as u32;
        (*domain).revoke_device(device_id);
        DMA_MAPPINGS[slot] = Some(
            (*domain)
                .map(
                    device_id,
                    region as u64,
                    core::mem::size_of::<DmaRegion>() as u64,
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| InputError::DmaViolation)?,
        );
        if !dma_authorized(
            slot,
            region as u64,
            core::mem::size_of::<DmaRegion>(),
            DmaAccess::DeviceRead,
        ) || !dma_authorized(
            slot,
            region as u64,
            core::mem::size_of::<DmaRegion>(),
            DmaAccess::DeviceWrite,
        ) {
            (*domain).revoke_device(device_id);
            DMA_MAPPINGS[slot] = None;
            return Err(InputError::DmaViolation);
        }

        mmio_write(base, REG_GUEST_PAGE_SIZE, PAGE_SIZE as u32);
        mmio_write(base, REG_QUEUE_NUM, QUEUE_SIZE as u32);
        mmio_write(base, REG_QUEUE_ALIGN, PAGE_SIZE as u32);
        mmio_write(base, REG_QUEUE_PFN, (queue_address >> 12) as u32);
        DEVICE_BASES[slot] = base;
        LAST_USED[slot] = 0;
        fence(Ordering::SeqCst);
        mmio_write(
            base,
            REG_STATUS,
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
        );
        mmio_write(base, REG_QUEUE_NOTIFY, 0);
        DEVICE_COUNT += 1;
    }
    Ok(slot as u32 + 1)
}

/// Number of successfully initialized keyboard/pointer devices.
pub fn device_count() -> usize {
    // SAFETY: count is changed only during serialized boot.
    unsafe { DEVICE_COUNT }
}

unsafe fn poll_slot(slot: usize) -> Result<Option<InputEvent>, InputError> {
    let base = unsafe { DEVICE_BASES[slot] };
    if base == 0 {
        return Ok(None);
    }
    let region = unsafe { addr_of_mut!(REGIONS[slot]) };
    let queue = unsafe { addr_of_mut!((*region).queue) };
    if !unsafe {
        dma_authorized(
            slot,
            region as u64,
            core::mem::size_of::<DmaRegion>(),
            DmaAccess::DeviceWrite,
        ) && dma_authorized(
            slot,
            region as u64,
            core::mem::size_of::<DmaRegion>(),
            DmaAccess::DeviceRead,
        )
    } {
        return Err(InputError::DmaViolation);
    }
    for _ in 0..POLL_LIMIT {
        fence(Ordering::SeqCst);
        let used = unsafe { read_volatile(addr_of!((*queue).used.index)) };
        let last = unsafe { LAST_USED[slot] };
        if used == last {
            core::hint::spin_loop();
            continue;
        }
        let ring_slot = last as usize & (QUEUE_SIZE - 1);
        let element = unsafe { read_volatile(addr_of!((*queue).used.ring[ring_slot])) };
        if element.id as usize >= QUEUE_SIZE
            || element.length as usize != core::mem::size_of::<InputEvent>()
        {
            return Err(InputError::InvalidCompletion);
        }
        let id = element.id as usize;
        let event = unsafe { read_volatile(addr_of!((*region).events[id])) };
        unsafe {
            LAST_USED[slot] = last.wrapping_add(1);
            let available = read_volatile(addr_of!((*queue).available.index));
            let available_slot = available as usize & (QUEUE_SIZE - 1);
            write_volatile(addr_of_mut!((*queue).available.ring[available_slot]), id as u16);
            write_volatile(
                addr_of_mut!((*queue).available.index),
                available.wrapping_add(1),
            );
            fence(Ordering::SeqCst);
            mmio_write(base, REG_QUEUE_NOTIFY, 0);
        }
        if event.event_type <= 3 {
            return Ok(Some(event));
        }
        return Ok(None);
    }
    Ok(None)
}

/// Poll each active device once and return one validated Linux input event, if available.
pub fn poll_event() -> Result<Option<(u32, InputEvent)>, InputError> {
    let count = device_count();
    for slot in 0..count {
        // SAFETY: queue state is serialized by the kernel's IRQ-masked single-core lock.
        if let Some(event) = unsafe { poll_slot(slot)? } {
            if event.event_type == 0 {
                continue; // EV_SYN is framing metadata, not a user action.
            }
            return Ok(Some((slot as u32 + 1, event)));
        }
    }
    Ok(None)
}
