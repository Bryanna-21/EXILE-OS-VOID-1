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
