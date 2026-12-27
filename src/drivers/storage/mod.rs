//! Sector-oriented block-device contract shared by storage drivers and filesystems.
use crate::error::{KernelError, Result};

pub const SECTOR: usize = 512;

pub trait BlockDevice {
    fn sector_count(&self) -> u64;
    fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()>;
    fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()>;
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }

    /// Absolute LBA represented by this device's relative sector zero.
    /// Partition views override this so filesystem metadata audits can compare
    /// BPB hidden-sector fields with the underlying device address.
    fn absolute_sector_offset(&self) -> u64 {
        0
    }
}

/// Capability marker for devices that can provide a real persistence barrier.
///
/// Implement this only when returning success guarantees that all earlier
/// writes have reached the device's persistence domain. A default BlockDevice
/// flush result is not sufficient evidence of durability.
pub trait FlushableBlockDevice: BlockDevice {
    fn flush_barrier(&mut self) -> Result<()>;
}

pub mod ramdisk;
pub use ramdisk::RamDisk;

/// Checked adapter for a device exposing a fixed sector count.
pub fn checked_range<D: BlockDevice>(device: &D, start: u64, count: u64) -> Result<()> {
    let end = start
        .checked_add(count)
        .ok_or(KernelError::InvalidArgument)?;
    if count == 0 || end > device.sector_count() {
        return Err(KernelError::Io);
    }
    Ok(())
}
