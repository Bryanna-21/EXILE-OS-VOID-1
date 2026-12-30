//! Bounded VirtIO-MMIO v1 GPU 2D presentation for QEMU virt.
//! The driver owns the control queue and framebuffer; userspace never receives DMA addresses.
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};
use nebula_core::dma::{DmaAccess, DmaDirection, DmaDomain, DmaMapping};

const PAGE_SIZE: usize = 4096;
const QUEUE_SIZE: usize = 8;
const WIDTH: usize = 640;
const HEIGHT: usize = 480;
const PIXELS: usize = WIDTH * HEIGHT;
const FRAMEBUFFER_BYTES: usize = PIXELS * core::mem::size_of::<u32>();
pub const FRAMEBUFFER_FRAMES: usize = FRAMEBUFFER_BYTES.div_ceil(PAGE_SIZE);
pub const USER_WIDTH: usize = 320;
pub const USER_HEIGHT: usize = 240;
pub const USER_ROW_BYTES: usize = USER_WIDTH * core::mem::size_of::<u32>();
pub const USER_FRAME_BYTES: usize = USER_ROW_BYTES * USER_HEIGHT;
const CONTROL_BYTES: usize = 512;
const DESC_NEXT: u16 = 1;
const DESC_WRITE: u16 = 2;
const STATUS_ACKNOWLEDGE: u32 = 1;
const STATUS_DRIVER: u32 = 2;
const STATUS_DRIVER_OK: u32 = 4;
const STATUS_FEATURES_OK: u32 = 8;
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
const GPU_DEVICE_ID: u32 = 3; // DMA-domain identity, not the VirtIO transport device type.
const VIRTIO_GPU_DEVICE_TYPE: u32 = 16;

const CMD_GET_DISPLAY_INFO: u32 = 0x0100;
const CMD_RESOURCE_CREATE_2D: u32 = 0x0101;
const CMD_SET_SCANOUT: u32 = 0x0103;
const CMD_RESOURCE_FLUSH: u32 = 0x0104;
const CMD_TRANSFER_TO_HOST_2D: u32 = 0x0105;
const CMD_RESOURCE_ATTACH_BACKING: u32 = 0x0106;
const RESP_OK_NODATA: u32 = 0x1100;
const RESP_OK_DISPLAY_INFO: u32 = 0x1101;
const FORMAT_B8G8R8X8_UNORM: u32 = 2;
const RESOURCE_ID: u32 = 1;
const POLL_LIMIT: usize = 50_000_000;

/// Enabled only when the kernel is explicitly built for GPU recovery qualification.
pub const GPU_TIMEOUT_TEST_ENABLED: bool = option_env!("NEBULA_GPU_TIMEOUT_TEST").is_some();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuError {
    BadTransport,
    UnsupportedVersion,
    QueueUnavailable,
    DmaViolation,
    CommandTimeout,
    InvalidResponse,
    NoDisplay,
    InvalidMode,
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
    used_event: u16,
}
#[repr(C)]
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
    available_event: u16,
}
#[repr(C, align(4096))]
struct LegacyQueue {
    descriptors: [Descriptor; QUEUE_SIZE],
    available: AvailableRing,
    _padding: [u8; PAGE_SIZE - QUEUE_SIZE * 16 - (6 + QUEUE_SIZE * 2)],
    used: UsedRing,
}
const fn empty_queue() -> LegacyQueue {
    LegacyQueue {
        descriptors: [Descriptor {
            address: 0,
            length: 0,
            flags: 0,
            next: 0,
        }; QUEUE_SIZE],
        available: AvailableRing {
            flags: 0,
            index: 0,
            ring: [0; QUEUE_SIZE],
            used_event: 0,
        },
        _padding: [0; PAGE_SIZE - QUEUE_SIZE * 16 - (6 + QUEUE_SIZE * 2)],
        used: UsedRing {
            flags: 0,
            index: 0,
            ring: [UsedElement { id: 0, length: 0 }; QUEUE_SIZE],
            available_event: 0,
        },
    }
}
#[repr(C, align(4096))]
struct ControlBuffer {
    request: [u8; 64],
    backing: [u8; 16],
    response: [u8; CONTROL_BYTES],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Header {
    command_type: u32,
    flags: u32,
    fence_id: u64,
    context_id: u32,
    padding: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayMode {
    rect: Rect,
    enabled: u32,
    flags: u32,
}
#[repr(C)]
struct DisplayInfoResponse {
    header: Header,
    modes: [DisplayMode; 16],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct BackingEntry {
    address: u64,
    length: u32,
}
#[repr(C)]
struct Create2d {
    header: Header,
    resource_id: u32,
    format: u32,
    width: u32,
    height: u32,
}
#[repr(C)]
struct AttachBacking {
    header: Header,
    resource_id: u32,
    entries: u32,
}
#[repr(C)]
struct SetScanout {
    header: Header,
    rect: Rect,
    scanout_id: u32,
    resource_id: u32,
}
#[repr(C)]
struct Transfer2d {
    header: Header,
    rect: Rect,
    offset: u64,
    resource_id: u32,
    padding: u32,
}
#[repr(C)]
struct Flush2d {
    header: Header,
    rect: Rect,
    resource_id: u32,
    padding: u32,
}

static mut QUEUE: LegacyQueue = empty_queue();
static mut CONTROL: ControlBuffer = ControlBuffer {
    request: [0; 64],
    backing: [0; 16],
    response: [0; CONTROL_BYTES],
};
static mut DMA_DOMAIN: DmaDomain = DmaDomain::new();
static mut DMA_QUEUE: Option<DmaMapping> = None;
static mut DMA_CONTROL: Option<DmaMapping> = None;
static mut DMA_FRAMEBUFFER: Option<DmaMapping> = None;
static mut DEVICE_BASE: usize = 0;
static mut DEVICE_MMIO_BASE: usize = 0;
static mut DEVICE_WINDOW_SIZE: u64 = 0;
static mut LAST_USED: u16 = 0;
static mut FRAMEBUFFER_ADDRESS: usize = 0;
static mut DISPLAY_WIDTH: usize = 0;
static mut DISPLAY_HEIGHT: usize = 0;
static mut GPU_TIMEOUT_INJECTION_ARMED: bool = false;
static mut GPU_TIMEOUT_INJECTION_FIRED: bool = false;

#[inline]
fn mmio_read(base: usize, offset: usize) -> u32 {
    // SAFETY: caller validates the FDT-provided MMIO window.
    unsafe { read_volatile((base + offset) as *const u32) }
}
#[inline]
fn mmio_write(base: usize, offset: usize, value: u32) {
    // SAFETY: caller validates the FDT-provided MMIO window.
    unsafe { write_volatile((base + offset) as *mut u32, value) }
}
unsafe fn authorized(
    mapping: Option<DmaMapping>,
    address: u64,
    length: usize,
    access: DmaAccess,
) -> bool {
    let Some(mapping) = mapping else { return false };
    // SAFETY: DMA_DOMAIN is only accessed during serialized single-core boot.
    unsafe {
        (&*addr_of!(DMA_DOMAIN))
            .authorize(GPU_DEVICE_ID, mapping, address, length as u64, access)
            .is_ok()
    }
}
fn configure_queue(base: usize, address: u64) -> Result<(), GpuError> {
    if address & (PAGE_SIZE as u64 - 1) != 0 || address >> 12 > u32::MAX as u64 {
        return Err(GpuError::DmaViolation);
    }
    mmio_write(base, REG_QUEUE_SEL, 0);
    if mmio_read(base, REG_QUEUE_NUM_MAX) < QUEUE_SIZE as u32 {
        return Err(GpuError::QueueUnavailable);
    }
    mmio_write(base, REG_QUEUE_NUM, QUEUE_SIZE as u32);
    mmio_write(base, REG_QUEUE_ALIGN, PAGE_SIZE as u32);
    mmio_write(base, REG_QUEUE_PFN, (address >> 12) as u32);
    Ok(())
}

unsafe fn submit(request: &[u8], attach_backing: bool) -> Result<u32, GpuError> {
    unsafe {
        if request.is_empty() || request.len() > 64 || DEVICE_BASE == 0 {
            return Err(GpuError::InvalidResponse);
        }
        let queue = addr_of_mut!(QUEUE);
        let control = addr_of_mut!(CONTROL);
        let queue_address = queue as u64;
        let control_address = control as u64;
        let request_address = addr_of_mut!((*control).request) as u64;
        let response_address = addr_of_mut!((*control).response) as u64;
        if !authorized(
            DMA_QUEUE,
            queue_address,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceRead,
        ) || !authorized(
            DMA_QUEUE,
            queue_address,
            core::mem::size_of::<LegacyQueue>(),
            DmaAccess::DeviceWrite,
        ) || !authorized(
            DMA_CONTROL,
            control_address,
            core::mem::size_of::<ControlBuffer>(),
            DmaAccess::DeviceRead,
        ) || !authorized(
            DMA_CONTROL,
            control_address,
            core::mem::size_of::<ControlBuffer>(),
            DmaAccess::DeviceWrite,
        ) {
            return Err(GpuError::DmaViolation);
        }
        core::ptr::write_bytes((*control).request.as_mut_ptr(), 0, 64);
        core::ptr::copy_nonoverlapping(
            request.as_ptr(),
            (*control).request.as_mut_ptr(),
            request.len(),
        );
        core::ptr::write_bytes((*control).response.as_mut_ptr(), 0, CONTROL_BYTES);
        let desc = &mut (*queue).descriptors;
        if attach_backing {
            let backing_address = addr_of_mut!((*control).backing) as u64;
            desc[0] = Descriptor {
                address: request_address,
                length: request.len() as u32,
                flags: DESC_NEXT,
                next: 1,
            };
            desc[1] = Descriptor {
                address: backing_address,
                length: core::mem::size_of::<BackingEntry>() as u32,
                flags: DESC_NEXT,
                next: 2,
            };
            desc[2] = Descriptor {
                address: response_address,
                length: CONTROL_BYTES as u32,
                flags: DESC_WRITE,
                next: 0,
            };
        } else {
            desc[0] = Descriptor {
                address: request_address,
                length: request.len() as u32,
                flags: DESC_NEXT,
                next: 1,
            };
            desc[1] = Descriptor {
                address: response_address,
                length: CONTROL_BYTES as u32,
                flags: DESC_WRITE,
                next: 0,
            };
            desc[2] = Descriptor {
                address: 0,
                length: 0,
                flags: 0,
                next: 0,
            };
        }
        let available = read_volatile(addr_of!((*queue).available.index));
        let slot = available as usize & (QUEUE_SIZE - 1);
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
            .map_err(|_| GpuError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                control as usize,
                core::mem::size_of::<ControlBuffer>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| GpuError::DmaViolation)?;
        }
        fence(Ordering::SeqCst);
        mmio_write(DEVICE_BASE, REG_QUEUE_NOTIFY, 0);
        // Simulate a lost completion only after the command has been published and
        // notified. Recovery must treat the operation as ambiguous and never replay it.
        if GPU_TIMEOUT_TEST_ENABLED
            && request.len() >= core::mem::size_of::<u32>()
            && u32::from_ne_bytes([request[0], request[1], request[2], request[3]])
                == CMD_TRANSFER_TO_HOST_2D
            && GPU_TIMEOUT_INJECTION_ARMED
        {
            GPU_TIMEOUT_INJECTION_ARMED = false;
            GPU_TIMEOUT_INJECTION_FIRED = true;
            return Err(GpuError::CommandTimeout);
        }
        for _ in 0..POLL_LIMIT {
            unsafe {
                nebula_core::dma_cache::sync_for_cpu(
                    addr_of!((*queue).used) as usize,
                    core::mem::size_of::<UsedRing>(),
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| GpuError::DmaViolation)?;
            }
            fence(Ordering::SeqCst);
            let used = read_volatile(addr_of!((*queue).used.index));
            if used != LAST_USED {
                let ring_slot = LAST_USED as usize & (QUEUE_SIZE - 1);
                let id = read_volatile(addr_of!((*queue).used.ring[ring_slot].id));
                LAST_USED = LAST_USED.wrapping_add(1);
                if id != 0 {
                    return Err(GpuError::InvalidResponse);
                }
                unsafe {
                    nebula_core::dma_cache::sync_for_cpu(
                        control as usize,
                        core::mem::size_of::<ControlBuffer>(),
                        DmaDirection::Bidirectional,
                    )
                    .map_err(|_| GpuError::DmaViolation)?;
                }
                return Ok(u32::from_le_bytes(
                    (&(*control).response)[0..4]
                        .try_into()
                        .map_err(|_| GpuError::InvalidResponse)?,
                ));
            }
        }
        Err(GpuError::CommandTimeout)
    }
}

fn header(command_type: u32) -> Header {
    Header {
        command_type,
        flags: 0,
        fence_id: 0,
        context_id: 0,
        padding: 0,
    }
}
unsafe fn send<T>(request: &T, attach_backing: bool) -> Result<u32, GpuError> {
    // SAFETY: all command structs are repr(C), bounded by the 64-byte request buffer.
    let bytes = unsafe {
        core::slice::from_raw_parts(
            (request as *const T).cast::<u8>(),
            core::mem::size_of::<T>(),
        )
    };
    // SAFETY: caller serializes control queue use during boot.
    unsafe { submit(bytes, attach_backing) }
}

/// Initialize the GPU, create a 2D resource and present a kernel-owned test pattern.
pub fn initialize(
    base: u64,
    window_size: u64,
    framebuffer_address: u64,
) -> Result<(u32, u32), GpuError> {
    let base = usize::try_from(base).map_err(|_| GpuError::BadTransport)?;
    let framebuffer = usize::try_from(framebuffer_address).map_err(|_| GpuError::DmaViolation)?;
    // Do not expose a previous scanout if a repeated initialization attempt fails.
    unsafe {
        FRAMEBUFFER_ADDRESS = 0;
        DISPLAY_WIDTH = 0;
        DISPLAY_HEIGHT = 0;
    }
    if framebuffer_address == 0 || framebuffer_address & (PAGE_SIZE as u64 - 1) != 0 {
        return Err(GpuError::DmaViolation);
    }
    if base >= (1 << 30)
        || window_size < 0x200
        || mmio_read(base, REG_MAGIC) != 0x7472_6976
        || mmio_read(base, REG_DEVICE_ID) != VIRTIO_GPU_DEVICE_TYPE
    {
        return Err(GpuError::BadTransport);
    }
    if mmio_read(base, REG_VERSION) != 1 {
        return Err(GpuError::UnsupportedVersion);
    }
    unsafe {
        DEVICE_MMIO_BASE = base;
        DEVICE_WINDOW_SIZE = window_size;
        FRAMEBUFFER_ADDRESS = framebuffer;
    }
    // SAFETY: the queue, control buffer and framebuffer are static identity-mapped kernel RAM.
    unsafe {
        crate::virtio::reset_transport(base as u64, window_size, VIRTIO_GPU_DEVICE_TYPE)
            .map_err(|_| GpuError::BadTransport)?;
        mmio_write(base, REG_STATUS, STATUS_ACKNOWLEDGE);
        mmio_write(base, REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER);
        mmio_write(base, REG_DEVICE_FEATURES_SEL, 0);
        let _device_features = mmio_read(base, REG_DEVICE_FEATURES);
        mmio_write(base, REG_GUEST_FEATURES_SEL, 0);
        mmio_write(base, REG_GUEST_FEATURES, 0);
        mmio_write(
            base,
            REG_STATUS,
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK,
        );
        if mmio_read(base, REG_STATUS) & STATUS_FEATURES_OK == 0 {
            return Err(GpuError::UnsupportedVersion);
        }

        let queue = addr_of_mut!(QUEUE);
        let control = addr_of_mut!(CONTROL);
        (*queue).available.index = 0;
        (*queue).used.index = 0;
        (*control).request.fill(0);
        (*control).response.fill(0);
        let domain = addr_of_mut!(DMA_DOMAIN);
        (*domain).revoke_device(GPU_DEVICE_ID);
        DMA_QUEUE = Some(
            (*domain)
                .map(
                    GPU_DEVICE_ID,
                    queue as u64,
                    core::mem::size_of::<LegacyQueue>() as u64,
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| GpuError::DmaViolation)?,
        );
        DMA_CONTROL = Some(
            (*domain)
                .map(
                    GPU_DEVICE_ID,
                    control as u64,
                    core::mem::size_of::<ControlBuffer>() as u64,
                    DmaDirection::Bidirectional,
                )
                .map_err(|_| GpuError::DmaViolation)?,
        );
        DMA_FRAMEBUFFER = Some(
            (*domain)
                .map(
                    GPU_DEVICE_ID,
                    framebuffer_address,
                    FRAMEBUFFER_BYTES as u64,
                    DmaDirection::ToDevice,
                )
                .map_err(|_| GpuError::DmaViolation)?,
        );
        if !authorized(
            DMA_FRAMEBUFFER,
            framebuffer_address,
            FRAMEBUFFER_BYTES,
            DmaAccess::DeviceRead,
        ) {
            (*domain).revoke_device(GPU_DEVICE_ID);
            return Err(GpuError::DmaViolation);
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                queue as usize,
                core::mem::size_of::<LegacyQueue>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| GpuError::DmaViolation)?;
        }
        unsafe {
            nebula_core::dma_cache::sync_for_device(
                control as usize,
                core::mem::size_of::<ControlBuffer>(),
                DmaDirection::Bidirectional,
            )
            .map_err(|_| GpuError::DmaViolation)?;
        }
        mmio_write(base, REG_GUEST_PAGE_SIZE, PAGE_SIZE as u32);
        configure_queue(base, queue as u64)?;
        DEVICE_BASE = base;
        LAST_USED = 0;
        fence(Ordering::SeqCst);
        mmio_write(
            base,
            REG_STATUS,
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
        );
    }

    // Read the actual display mode before allocating a scanout resource.
    let get_info = header(CMD_GET_DISPLAY_INFO);
    // SAFETY: command queue ownership is local to this boot-time probe.
    let response = unsafe { send(&get_info, false)? };
    if response != RESP_OK_DISPLAY_INFO {
        return Err(GpuError::InvalidResponse);
    }
    // SAFETY: response buffer is written by the device and bounded to CONTROL_BYTES.
    let info = unsafe { &*(addr_of!(CONTROL.response).cast::<DisplayInfoResponse>()) };
    let mode = info
        .modes
        .iter()
        .find(|mode| mode.enabled != 0)
        .ok_or(GpuError::NoDisplay)?;
    let width = mode.rect.width.min(WIDTH as u32);
    let height = mode.rect.height.min(HEIGHT as u32);
    if width == 0 || height == 0 {
        return Err(GpuError::InvalidMode);
    }

    // Draw a visible, deterministic color-bar pattern into the device-owned backing store.
    // SAFETY: this runs before userspace and the framebuffer is not concurrently shared.
    unsafe {
        let pixels = core::slice::from_raw_parts_mut(framebuffer as *mut u32, PIXELS);
        for y in 0..height as usize {
            for x in 0..width as usize {
                let band = (x * 6 / width as usize).min(5);
                let color = match band {
                    0 => 0x00ff_0000,
                    1 => 0x0000_ff00,
                    2 => 0x0000_00ff,
                    3 => 0x00ff_ff00,
                    4 => 0x0000_ffff,
                    _ => 0x00ff_00ff,
                };
                pixels[y * WIDTH + x] = color;
            }
        }
    }

    let create = Create2d {
        header: header(CMD_RESOURCE_CREATE_2D),
        resource_id: RESOURCE_ID,
        format: FORMAT_B8G8R8X8_UNORM,
        width,
        height,
    };
    if unsafe { send(&create, false)? } != RESP_OK_NODATA {
        return Err(GpuError::InvalidResponse);
    }

    let attach = AttachBacking {
        header: header(CMD_RESOURCE_ATTACH_BACKING),
        resource_id: RESOURCE_ID,
        entries: 1,
    };
    // SAFETY: the backing entry points only at the DMA-authorized framebuffer range.
    unsafe {
        let entry = BackingEntry {
            address: framebuffer_address,
            length: FRAMEBUFFER_BYTES as u32,
        };
        core::ptr::copy_nonoverlapping(
            (&entry as *const BackingEntry).cast::<u8>(),
            (*addr_of_mut!(CONTROL)).backing.as_mut_ptr(),
            core::mem::size_of::<BackingEntry>(),
        );
        if !authorized(
            DMA_FRAMEBUFFER,
            entry.address,
            FRAMEBUFFER_BYTES,
            DmaAccess::DeviceRead,
        ) {
            return Err(GpuError::DmaViolation);
        }
    }
    if unsafe { send(&attach, true)? } != RESP_OK_NODATA {
        return Err(GpuError::InvalidResponse);
    }

    let rect = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let scanout = SetScanout {
        header: header(CMD_SET_SCANOUT),
        rect,
        scanout_id: 0,
        resource_id: RESOURCE_ID,
    };
    if unsafe { send(&scanout, false)? } != RESP_OK_NODATA {
        return Err(GpuError::InvalidResponse);
    }
    unsafe {
        nebula_core::dma_cache::sync_for_device(
            framebuffer,
            FRAMEBUFFER_BYTES,
            DmaDirection::ToDevice,
        )
        .map_err(|_| GpuError::DmaViolation)?;
    }
    let transfer = Transfer2d {
        header: header(CMD_TRANSFER_TO_HOST_2D),
        rect,
        offset: 0,
        resource_id: RESOURCE_ID,
        padding: 0,
    };
    if unsafe { send(&transfer, false)? } != RESP_OK_NODATA {
        return Err(GpuError::InvalidResponse);
    }
    let flush = Flush2d {
        header: header(CMD_RESOURCE_FLUSH),
        rect,
        resource_id: RESOURCE_ID,
        padding: 0,
    };
    if unsafe { send(&flush, false)? } != RESP_OK_NODATA {
        return Err(GpuError::InvalidResponse);
    }

    unsafe {
        FRAMEBUFFER_ADDRESS = framebuffer;
        DISPLAY_WIDTH = width as usize;
        DISPLAY_HEIGHT = height as usize;
    }
    Ok((width, height))
}

/// Arm a one-shot post-notify lost-completion injection in qualification builds only.
pub fn arm_timeout_injection() {
    if GPU_TIMEOUT_TEST_ENABLED {
        unsafe {
            GPU_TIMEOUT_INJECTION_ARMED = true;
            GPU_TIMEOUT_INJECTION_FIRED = false;
        }
    }
}

/// Whether the one-shot post-notify completion loss was actually injected.
pub fn timeout_injection_fired() -> bool {
    unsafe { GPU_TIMEOUT_INJECTION_FIRED }
}

/// Quiesce the GPU before revoking queue, control and framebuffer DMA grants.
/// If reset is not acknowledged, mappings remain intact and the device stays offline.
pub fn quiesce_for_recovery() -> Result<(), GpuError> {
    let (base, size) = unsafe { (DEVICE_MMIO_BASE, DEVICE_WINDOW_SIZE) };
    if base == 0 || size == 0 {
        return Err(GpuError::BadTransport);
    }
    unsafe {
        DEVICE_BASE = 0;
        DISPLAY_WIDTH = 0;
        DISPLAY_HEIGHT = 0;
    }
    crate::virtio::reset_transport(base as u64, size, VIRTIO_GPU_DEVICE_TYPE)
        .map_err(|_| GpuError::BadTransport)?;
    unsafe {
        let domain = addr_of_mut!(DMA_DOMAIN);
        (*domain).revoke_device(GPU_DEVICE_ID);
        DMA_QUEUE = None;
        DMA_CONTROL = None;
        DMA_FRAMEBUFFER = None;
    }
    Ok(())
}

/// Recreate the 2D resource and scanout after the recovery controller has
/// observed a successful reset. The old frame is not automatically replayed.
pub fn reinitialize_after_recovery() -> Result<(), GpuError> {
    let (base, size, framebuffer) =
        unsafe { (DEVICE_MMIO_BASE, DEVICE_WINDOW_SIZE, FRAMEBUFFER_ADDRESS) };
    if base == 0 || size == 0 || framebuffer == 0 {
        return Err(GpuError::BadTransport);
    }
    initialize(base as u64, size, framebuffer as u64).map(|_| ())
}

/// Whether a complete kernel-owned scanout resource is initialized and DMA-authorized.
pub fn is_initialized() -> bool {
    unsafe {
        FRAMEBUFFER_ADDRESS != 0 && DISPLAY_WIDTH != 0 && DISPLAY_HEIGHT != 0 && DEVICE_BASE != 0
    }
}

/// Copy one 320-pixel logical row into the kernel-owned scanout, scaling to the active mode.
/// This only updates private backing memory; the caller commits after all rows arrive.
pub fn write_logical_row(row: usize, source: &[u32]) -> Result<(), GpuError> {
    if row >= USER_HEIGHT || source.len() != USER_WIDTH {
        return Err(GpuError::InvalidMode);
    }
    let (framebuffer, width, height) =
        unsafe { (FRAMEBUFFER_ADDRESS, DISPLAY_WIDTH, DISPLAY_HEIGHT) };
    if framebuffer == 0 || width == 0 || height == 0 || width > WIDTH || height > HEIGHT {
        return Err(GpuError::NoDisplay);
    }
    // SAFETY: the framebuffer is a kernel-owned static DMA mapping established at init.
    if !unsafe {
        authorized(
            DMA_FRAMEBUFFER,
            framebuffer as u64,
            FRAMEBUFFER_BYTES,
            DmaAccess::DeviceRead,
        )
    } {
        return Err(GpuError::DmaViolation);
    }
    // SAFETY: mapping and bounds were validated above; access is serialized on one CPU.
    let output = unsafe { core::slice::from_raw_parts_mut(framebuffer as *mut u32, PIXELS) };
    for y in 0..height {
        if y * USER_HEIGHT / height != row {
            continue;
        }
        let output_row = &mut output[y * WIDTH..y * WIDTH + width];
        for (x, pixel) in output_row.iter_mut().enumerate() {
            let source_x = x * USER_WIDTH / width;
            *pixel = source[source_x] & 0x00ff_ffff;
        }
    }
    Ok(())
}

/// Transfer and flush the fully composed logical frame to scanout 0.
pub fn present_logical_frame() -> Result<(), GpuError> {
    let (width, height, framebuffer, base) = unsafe {
        (
            DISPLAY_WIDTH,
            DISPLAY_HEIGHT,
            FRAMEBUFFER_ADDRESS,
            DEVICE_BASE,
        )
    };
    if width == 0 || height == 0 || framebuffer == 0 || base == 0 {
        return Err(GpuError::NoDisplay);
    }
    if !unsafe {
        authorized(
            DMA_FRAMEBUFFER,
            framebuffer as u64,
            FRAMEBUFFER_BYTES,
            DmaAccess::DeviceRead,
        )
    } {
        return Err(GpuError::DmaViolation);
    }
    let rect = Rect {
        x: 0,
        y: 0,
        width: width as u32,
        height: height as u32,
    };
    unsafe {
        nebula_core::dma_cache::sync_for_device(
            framebuffer,
            FRAMEBUFFER_BYTES,
            DmaDirection::ToDevice,
        )
        .map_err(|_| GpuError::DmaViolation)?;
    }
    let transfer = Transfer2d {
        header: header(CMD_TRANSFER_TO_HOST_2D),
        rect,
        offset: 0,
        resource_id: RESOURCE_ID,
        padding: 0,
    };
    if unsafe { send(&transfer, false)? } != RESP_OK_NODATA {
        return Err(GpuError::InvalidResponse);
    }
    let flush = Flush2d {
        header: header(CMD_RESOURCE_FLUSH),
        rect,
        resource_id: RESOURCE_ID,
        padding: 0,
    };
    if unsafe { send(&flush, false)? } != RESP_OK_NODATA {
        return Err(GpuError::InvalidResponse);
    }
    Ok(())
}
