//! Sector-oriented block-device contract shared by storage drivers and filesystems.
use crate::error::{KernelError, Result};

pub const SECTOR: usize = 512;

pub trait BlockDevice {
    fn sector_count(&self) -> u64;
    fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()>;
    fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()>;
    /// Request a best-effort flush. Unsupported by default; callers must not
    /// infer a persistence barrier from an implementation that does not opt in.
    fn flush(&mut self) -> Result<()> {
        Err(KernelError::Unsupported)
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


#[cfg(test)]
mod flush_tests {
    use super::*;

    struct NoFlush;

    impl BlockDevice for NoFlush {
        fn sector_count(&self) -> u64 {
            1
        }

        fn read(&mut self, _sector: u64, _out: &mut [u8; SECTOR]) -> Result<()> {
            Ok(())
        }

        fn write(&mut self, _sector: u64, _data: &[u8; SECTOR]) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn default_flush_does_not_claim_durability() {
        let mut device = NoFlush;
        assert_eq!(device.flush(), Err(KernelError::Unsupported));
    }
}
