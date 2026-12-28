//! Read-only VirtIO MMIO transport identification for the QEMU virt platform.
//! This probes the transport registers only; it does not negotiate features or start a driver.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Network,
    Block,
    Console,
    Entropy,
    Gpu,
    Input,
    Unknown(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeError {
    InvalidRange,
    BadMagic,
    UnsupportedVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInfo {
    pub base: u64,
    pub version: u32,
    pub device_id: u32,
    pub vendor_id: u32,
    pub kind: DeviceKind,
}

fn read32(base: usize, offset: usize) -> u32 {
    // SAFETY: FDT supplied the MMIO base; caller validated the register range.
    unsafe { core::ptr::read_volatile((base + offset) as *const u32) }
}

pub fn probe(base: u64, size: u64) -> Result<DeviceInfo, ProbeError> {
    if base >= (1 << 30) || base & 3 != 0 || size < 0x100 {
        return Err(ProbeError::InvalidRange);
    }
    let base = base as usize;
    if read32(base, 0x000) != 0x7472_6976 {
        return Err(ProbeError::BadMagic);
    }
    let version = read32(base, 0x004);
    if version != 1 && version != 2 {
        return Err(ProbeError::UnsupportedVersion);
    }
    let device_id = read32(base, 0x008);
    let vendor_id = read32(base, 0x00c);
    let kind = match device_id {
        1 => DeviceKind::Network,
        2 => DeviceKind::Block,
        3 => DeviceKind::Console,
        4 => DeviceKind::Entropy,
        16 => DeviceKind::Gpu,
        18 => DeviceKind::Input,
        other => DeviceKind::Unknown(other),
    };
    Ok(DeviceInfo {
        base: base as u64,
        version,
        device_id,
        vendor_id,
        kind,
    })
}


/// Bounded failure-aware reset handshake for a discovered legacy VirtIO-MMIO device.
/// A successful return guarantees the device reported status zero before a driver
/// rebuilds queues or republishes DMA mappings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetError {
    InvalidRange,
    BadMagic,
    WrongDevice,
    UnsupportedVersion,
    Timeout,
}

const REG_STATUS: usize = 0x070;
const RESET_POLL_LIMIT: usize = 100_000;

fn write32(base: usize, offset: usize, value: u32) {
    // SAFETY: caller validates the FDT-discovered MMIO window and register offset.
    unsafe { core::ptr::write_volatile((base + offset) as *mut u32, value) }
}

/// Reset one legacy MMIO v1 device and wait for the device's status register to clear.
pub fn reset_transport(
    base: u64,
    size: u64,
    expected_device_id: u32,
) -> Result<(), ResetError> {
    if base >= (1 << 30) || base & 3 != 0 || size < 0x074 {
        return Err(ResetError::InvalidRange);
    }
    let base = base as usize;
    if read32(base, 0x000) != 0x7472_6976 {
        return Err(ResetError::BadMagic);
    }
    if read32(base, 0x004) != 1 {
        return Err(ResetError::UnsupportedVersion);
    }
    if read32(base, 0x008) != expected_device_id {
        return Err(ResetError::WrongDevice);
    }

    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    write32(base, REG_STATUS, 0);
    for _ in 0..RESET_POLL_LIMIT {
        if read32(base, REG_STATUS) == 0 {
            core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err(ResetError::Timeout)
}
