//! Serialized adapter from the polling VirtIO-MMIO block driver to the shared
//! sector-oriented storage contract. All requests use kernel-owned DMA buffers.

use nebula_core::drivers::storage::{BlockDevice, SECTOR};
use nebula_core::error::{KernelError, Result};

#[derive(Clone, Copy, Debug)]
pub struct VirtioBlockDevice {
    sectors: u64,
}

impl VirtioBlockDevice {
    pub const fn new(sectors: u64) -> Self {
        Self { sectors }
    }
}

fn map_error(error: crate::virtio_blk::BlockError) -> KernelError {
    match error {
        crate::virtio_blk::BlockError::Timeout => KernelError::Timeout,
        crate::virtio_blk::BlockError::SectorOutOfRange => KernelError::Io,
        crate::virtio_blk::BlockError::UnsupportedVersion => KernelError::Unsupported,
        crate::virtio_blk::BlockError::BadTransport
        | crate::virtio_blk::BlockError::QueueUnavailable
        | crate::virtio_blk::BlockError::CapacityUnavailable
        | crate::virtio_blk::BlockError::IoError(_) => KernelError::Io,
        crate::virtio_blk::BlockError::DmaViolation => KernelError::PermissionDenied,
    }
}

impl BlockDevice for VirtioBlockDevice {
    fn sector_count(&self) -> u64 {
        self.sectors
    }

    fn read(&mut self, sector: u64, output: &mut [u8; SECTOR]) -> Result<()> {
        if sector >= self.sectors {
            return Err(KernelError::Io);
        }
        // The driver owns one global request queue and DMA buffer. IRQ masking is
        // the kernel's single-core serialization primitive; never expose user memory.
        crate::kernel::locked(|| crate::virtio_blk::read_sector(sector, output)).map_err(map_error)
    }

    fn write(&mut self, sector: u64, input: &[u8; SECTOR]) -> Result<()> {
        if sector >= self.sectors {
            return Err(KernelError::Io);
        }
        crate::kernel::locked(|| crate::virtio_blk::write_sector(sector, input)).map_err(map_error)
    }

    // A successful return means the device explicitly advertised and completed
    // VIRTIO_BLK_T_FLUSH. Unsupported devices remain explicitly non-durable.
    fn flush(&mut self) -> Result<()> {
        crate::kernel::locked(crate::virtio_blk::flush).map_err(map_error)
    }
}
