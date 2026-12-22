//! Managed physical frame pool with usable-bank, reservation and ownership checks.
//!
//! The underlying bitmap allocator remains available for legacy callers. Kernel memory
//! management should use FramePool so gaps, reserved overlays and non-RAM addresses cannot
//! accidentally be returned to callers or released as ordinary frames.

use crate::frame::{FrameAlloc, FrameError, PAGE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolError {
    BitmapTooSmall,
    InvalidRegion,
    Frame(FrameError),
    NotManaged,
    Reserved,
}

impl From<FrameError> for PoolError {
    fn from(value: FrameError) -> Self {
        Self::Frame(value)
    }
}

pub struct FramePool<'a> {
    allocator: FrameAlloc<'a>,
    managed: &'a mut [u64],
    reserved: &'a mut [u64],
    base: u64,
    frames: usize,
}

impl<'a> FramePool<'a> {
    /// Creates a pool over the address span, enabling only complete pages covered by
    /// usable ranges. Ranges may be discontiguous; gaps remain permanently unavailable.
    pub fn new(
        bits: &'a mut [u64],
        managed: &'a mut [u64],
        reserved: &'a mut [u64],
        base: u64,
        frames: usize,
        usable: &[(u64, u64)],
    ) -> Result<Self, PoolError> {
        if !base.is_multiple_of(PAGE) {
            return Err(PoolError::Frame(FrameError::Unaligned));
        }
        let words = frames
            .checked_add(63)
            .ok_or(PoolError::BitmapTooSmall)?
            / 64;
        if bits.len() < words || managed.len() < words || reserved.len() < words {
            return Err(PoolError::BitmapTooSmall);
        }
        let span = (frames as u64)
            .checked_mul(PAGE)
            .ok_or(PoolError::InvalidRegion)?;
        let end = base.checked_add(span).ok_or(PoolError::InvalidRegion)?;
        managed.fill(0);
        reserved.fill(0);
        let mut allocator = FrameAlloc::new(bits, base, frames)?;
        allocator.reserve(base, span);

        for &(region_base, region_size) in usable {
            if region_size == 0 {
                return Err(PoolError::InvalidRegion);
            }
            let region_end = region_base
                .checked_add(region_size)
                .ok_or(PoolError::InvalidRegion)?;
            let clipped_start = region_base.max(base);
            let clipped_end = region_end.min(end);
            if clipped_start >= clipped_end {
                continue;
            }
            let aligned_start = clipped_start
                .checked_add(PAGE - 1)
                .ok_or(PoolError::InvalidRegion)?
                & !(PAGE - 1);
            let aligned_end = clipped_end & !(PAGE - 1);
            if aligned_start >= aligned_end {
                continue;
            }
            let first = ((aligned_start - base) / PAGE) as usize;
            let last = ((aligned_end - base) / PAGE) as usize;
            for index in first..last {
                if !Self::bit(managed, index) {
                    Self::set_bit(managed, index, true);
                    allocator.free_contig(base + index as u64 * PAGE, 1)?;
                }
            }
        }
        Ok(Self {
            allocator,
            managed,
            reserved,
            base,
            frames,
        })
    }

    fn bit(map: &[u64], index: usize) -> bool {
        map[index / 64] & (1u64 << (index % 64)) != 0
    }

    fn set_bit(map: &mut [u64], index: usize, value: bool) {
        if value {
            map[index / 64] |= 1u64 << (index % 64);
        } else {
            map[index / 64] &= !(1u64 << (index % 64));
        }
    }

    fn indices(&self, addr: u64, count: usize) -> Result<(usize, usize), PoolError> {
        if !addr.is_multiple_of(PAGE) {
            return Err(PoolError::Frame(FrameError::Unaligned));
        }
        if addr < self.base {
            return Err(PoolError::Frame(FrameError::OutOfRange));
        }
        let start = usize::try_from((addr - self.base) / PAGE)
            .map_err(|_| PoolError::Frame(FrameError::OutOfRange))?;
        let end = start
            .checked_add(count)
            .ok_or(PoolError::Frame(FrameError::OutOfRange))?;
        if count == 0 || end > self.frames {
            return Err(PoolError::Frame(FrameError::OutOfRange));
        }
        Ok((start, end))
    }

    /// Exclude a physical range permanently from ordinary allocation.
    pub fn reserve(&mut self, addr: u64, len: u64) -> Result<(), PoolError> {
        if len == 0 {
            return Ok(());
        }
        let end_addr = addr.checked_add(len).ok_or(PoolError::InvalidRegion)?;
        let span_end = self.base + self.frames as u64 * PAGE;
        let lo = addr.max(self.base);
        let hi = end_addr.min(span_end);
        if lo >= hi {
            return Ok(());
        }
        let first = ((lo - self.base) / PAGE) as usize;
        let last = (((hi - self.base)
            .checked_add(PAGE - 1)
            .ok_or(PoolError::InvalidRegion)?)
            / PAGE)
            .min(self.frames as u64) as usize;
        for index in first..last {
            if Self::bit(self.managed, index) {
                Self::set_bit(self.reserved, index, true);
            }
        }
        self.allocator.reserve(addr, len);
        Ok(())
    }

    pub fn alloc(&mut self) -> Option<u64> {
        self.allocator.alloc()
    }

    pub fn alloc_contig(&mut self, count: usize) -> Option<u64> {
        self.allocator.alloc_contig(count)
    }

    /// Release only frames that belong to a usable bank and were not reserved by boot.
    pub fn free_contig(&mut self, addr: u64, count: usize) -> Result<(), PoolError> {
        let (start, end) = self.indices(addr, count)?;
        for index in start..end {
            if !Self::bit(self.managed, index) {
                return Err(PoolError::NotManaged);
            }
            if Self::bit(self.reserved, index) {
                return Err(PoolError::Reserved);
            }
        }
        self.allocator.free_contig(addr, count)?;
        Ok(())
    }

    pub fn free_frames(&self) -> usize {
        self.allocator.free_frames()
    }

    pub fn total_frames(&self) -> usize {
        self.frames
    }

    pub fn is_managed(&self, addr: u64) -> bool {
        if !addr.is_multiple_of(PAGE) || addr < self.base {
            return false;
        }
        let index = ((addr - self.base) / PAGE) as usize;
        index < self.frames && Self::bit(self.managed, index)
    }

    pub fn is_reserved(&self, addr: u64) -> bool {
        if !addr.is_multiple_of(PAGE) || addr < self.base {
            return false;
        }
        let index = ((addr - self.base) / PAGE) as usize;
        index < self.frames && Self::bit(self.reserved, index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discontiguous_banks_never_allocate_the_gap() {
        let (mut bits, mut managed, mut reserved) = ([0; 2], [0; 2], [0; 2]);
        let banks = [(0x1000, 3 * PAGE), (0x6000, 2 * PAGE)];
        let mut pool =
            FramePool::new(&mut bits, &mut managed, &mut reserved, 0x1000, 8, &banks).unwrap();
        assert_eq!(pool.free_frames(), 5);
        let mut allocated = [0; 5];
        for address in &mut allocated {
            *address = pool.alloc().unwrap();
        }
        assert!(
            allocated
                .iter()
                .all(|p| (0x1000..0x4000).contains(p) || (0x6000..0x8000).contains(p))
        );
        assert_eq!(pool.alloc(), None);
    }

    #[test]
    fn reservation_cannot_be_released_and_is_idempotent() {
        let (mut bits, mut managed, mut reserved) = ([0; 1], [0; 1], [0; 1]);
        let mut pool = FramePool::new(
            &mut bits,
            &mut managed,
            &mut reserved,
            0x1000,
            8,
            &[(0x1000, 8 * PAGE)],
        )
        .unwrap();
        let frame = pool.alloc().unwrap();
        pool.reserve(frame, PAGE).unwrap();
        assert!(pool.is_reserved(frame));
        assert_eq!(pool.free_contig(frame, 1), Err(PoolError::Reserved));
        assert_eq!(pool.free_frames(), 7);
        pool.reserve(frame, PAGE).unwrap();
        assert_eq!(pool.free_frames(), 7);
    }

    #[test]
    fn non_ram_gaps_and_unaligned_edges_are_not_releasable() {
        let (mut bits, mut managed, mut reserved) = ([0; 1], [0; 1], [0; 1]);
        let mut pool = FramePool::new(
            &mut bits,
            &mut managed,
            &mut reserved,
            0x1000,
            8,
            &[(0x1800, 4 * PAGE)],
        )
        .unwrap();
        assert_eq!(pool.free_frames(), 3);
        assert_eq!(pool.free_contig(0x1000, 1), Err(PoolError::NotManaged));
        assert_eq!(pool.free_contig(0x4000, 1), Err(PoolError::NotManaged));
    }

    #[test]
    fn malformed_regions_and_metadata_capacity_are_rejected() {
        let (mut bits, mut managed, mut reserved) = ([0; 1], [0; 1], [0; 1]);
        assert_eq!(
            FramePool::new(
                &mut bits,
                &mut managed,
                &mut reserved,
                0x1000,
                8,
                &[(u64::MAX - 3, 8)]
            )
            .err(),
            Some(PoolError::InvalidRegion)
        );
        assert_eq!(
            FramePool::new(&mut bits[..0], &mut managed, &mut reserved, 0x1000, 8, &[]).err(),
            Some(PoolError::BitmapTooSmall)
        );
    }
}
