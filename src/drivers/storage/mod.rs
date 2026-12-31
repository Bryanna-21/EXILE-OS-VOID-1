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
    use std::vec::Vec;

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

    /// A write-back test device whose persistence layer may reorder independent
    /// writes. Unflushed writes remain volatile and disappear from crash_image.
    struct ReorderingDisk {
        durable: Vec<[u8; SECTOR]>,
        pending: Vec<(u64, [u8; SECTOR])>,
        fail_flush: bool,
    }

    impl ReorderingDisk {
        fn new(sectors: usize) -> Self {
            Self {
                durable: std::vec![[0; SECTOR]; sectors],
                pending: Vec::new(),
                fail_flush: false,
            }
        }

        fn crash_image(&self, sector: usize) -> [u8; SECTOR] {
            self.durable[sector]
        }
    }

    impl BlockDevice for ReorderingDisk {
        fn sector_count(&self) -> u64 {
            self.durable.len() as u64
        }

        fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
            if let Some((_, data)) = self.pending.iter().rev().find(|(lba, _)| *lba == sector) {
                out.copy_from_slice(data);
                return Ok(());
            }
            out.copy_from_slice(self.durable.get(sector as usize).ok_or(KernelError::Io)?);
            Ok(())
        }

        fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
            if sector >= self.sector_count() {
                return Err(KernelError::Io);
            }
            self.pending.push((sector, *data));
            Ok(())
        }

        fn flush(&mut self) -> Result<()> {
            <Self as FlushableBlockDevice>::flush_barrier(self)
        }
    }

    impl FlushableBlockDevice for ReorderingDisk {
        fn flush_barrier(&mut self) -> Result<()> {
            if self.fail_flush {
                return Err(KernelError::Io);
            }
            // Deliberately commit in reverse order to model legal reordering
            // before the barrier. Success must still persist every prior write.
            for (sector, data) in self.pending.iter().rev() {
                self.durable[*sector as usize] = *data;
            }
            self.pending.clear();
            Ok(())
        }
    }

    #[test]
    fn flush_barrier_persists_all_prior_writes_even_when_device_reorders_them() {
        let mut device = ReorderingDisk::new(3);
        let first = [0x31; SECTOR];
        let second = [0x72; SECTOR];

        device.write(1, &first).unwrap();
        device.write(2, &second).unwrap();
        assert_eq!(device.crash_image(1), [0; SECTOR]);
        assert_eq!(device.crash_image(2), [0; SECTOR]);

        FlushableBlockDevice::flush_barrier(&mut device).unwrap();
        assert_eq!(device.crash_image(1), first);
        assert_eq!(device.crash_image(2), second);
        assert!(device.pending.is_empty());
    }

    #[test]
    fn failed_flush_barrier_does_not_claim_volatile_writes_are_durable() {
        let mut device = ReorderingDisk::new(2);
        let data = [0xa5; SECTOR];
        device.write(1, &data).unwrap();
        device.fail_flush = true;

        assert_eq!(
            FlushableBlockDevice::flush_barrier(&mut device),
            Err(KernelError::Io)
        );
        assert_eq!(device.crash_image(1), [0; SECTOR]);
        assert_eq!(device.pending.len(), 1);
    }
}
