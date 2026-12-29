//! Borrowed in-memory block device for deterministic tests and recovery environments.
use super::{BlockDevice, FlushableBlockDevice, SECTOR};
use crate::error::{KernelError, Result};

pub struct RamDisk<'a> {
    bytes: &'a mut [u8],
}

impl<'a> RamDisk<'a> {
    pub fn new(bytes: &'a mut [u8]) -> Result<Self> {
        if bytes.is_empty() || bytes.len() % SECTOR != 0 {
            return Err(KernelError::InvalidArgument);
        }
        Ok(Self { bytes })
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.bytes
    }

    fn sector_range(&self, sector: u64) -> Result<core::ops::Range<usize>> {
        let start = usize::try_from(sector)
            .ok()
            .and_then(|s| s.checked_mul(SECTOR))
            .ok_or(KernelError::Io)?;
        let end = start.checked_add(SECTOR).ok_or(KernelError::Io)?;
        if end > self.bytes.len() {
            return Err(KernelError::Io);
        }
        Ok(start..end)
    }
}

impl BlockDevice for RamDisk<'_> {
    fn sector_count(&self) -> u64 {
        (self.bytes.len() / SECTOR) as u64
    }

    fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
        out.copy_from_slice(&self.bytes[self.sector_range(sector)?]);
        Ok(())
    }

    fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
        let range = self.sector_range(sector)?;
        self.bytes[range].copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        // Writes are immediately visible in the borrowed memory image.
        Ok(())
    }
}

impl FlushableBlockDevice for RamDisk<'_> {
    fn flush_barrier(&mut self) -> Result<()> {
        // Writes are immediately visible in the backing memory slice.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_and_persistence() {
        let mut image = [0u8; SECTOR * 2];
        let mut disk = RamDisk::new(&mut image).unwrap();
        let mut block = [0u8; SECTOR];
        block[0] = 0xa5;
        disk.write(1, &block).unwrap();
        let mut out = [0u8; SECTOR];
        disk.read(1, &mut out).unwrap();
        assert_eq!(out[0], 0xa5);
        assert_eq!(disk.read(2, &mut out), Err(KernelError::Io));
    }
}
