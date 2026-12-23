//! Physical frame allocator over a caller-supplied bitmap (1 bit per 4 KiB frame).

pub const PAGE: u64 = 4096;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum FrameError {
    BitmapTooSmall,
    OutOfRange,
    Unaligned,
    DoubleFree,
}

pub struct FrameAlloc<'a> {
    bits: &'a mut [u64],
    base: u64,
    frames: usize,
    free: usize,
    hint: usize,
}

impl<'a> FrameAlloc<'a> {
    /// `bits` must hold at least `frames` bits. All frames start free.
    pub fn new(bits: &'a mut [u64], base: u64, frames: usize) -> Result<Self, FrameError> {
        if !base.is_multiple_of(PAGE) {
            return Err(FrameError::Unaligned);
        }
        if bits
            .len()
            .checked_mul(64)
            .ok_or(FrameError::BitmapTooSmall)?
            < frames
        {
            return Err(FrameError::BitmapTooSmall);
        }
        for w in bits.iter_mut() {
            *w = u64::MAX; // 1 = used; padding bits stay used.
        }
        let mut a = FrameAlloc {
            bits,
            base,
            frames,
            free: 0,
            hint: 0,
        };
        for i in 0..frames {
            a.set(i, false);
        }
        a.free = frames;
        Ok(a)
    }

    /// Construct an allocator with every frame initially reserved.
    pub fn new_reserved(bits: &'a mut [u64], base: u64, frames: usize) -> Result<Self, FrameError> {
        if !base.is_multiple_of(PAGE) {
            return Err(FrameError::Unaligned);
        }
        if bits
            .len()
            .checked_mul(64)
            .ok_or(FrameError::BitmapTooSmall)?
            < frames
        {
            return Err(FrameError::BitmapTooSmall);
        }
        bits.fill(u64::MAX);
        Ok(Self {
            bits,
            base,
            frames,
            free: 0,
            hint: 0,
        })
    }

    fn get(&self, i: usize) -> bool {
        self.bits[i / 64] >> (i % 64) & 1 == 1
    }

    fn set(&mut self, i: usize, used: bool) {
        if used {
            self.bits[i / 64] |= 1 << (i % 64);
        } else {
            self.bits[i / 64] &= !(1 << (i % 64));
        }
    }

    pub fn free_frames(&self) -> usize {
        self.free
    }

    pub fn total_frames(&self) -> usize {
        self.frames
    }

    /// Allocate `n` physically contiguous frames; returns the physical address.
    pub fn alloc_contig(&mut self, n: usize) -> Option<u64> {
        self.alloc_contig_aligned(n, 1)
    }

    /// Allocate a contiguous run whose physical start is aligned to `alignment_pages` pages.
    /// Alignment must be a non-zero power of two.
    pub fn alloc_contig_aligned(&mut self, n: usize, alignment_pages: usize) -> Option<u64> {
        if n == 0 || n > self.free || alignment_pages == 0 || !alignment_pages.is_power_of_two() {
            return None;
        }
        let base_page = self.base / PAGE;
        // Two passes: from hint to end, then from start. Runs never wrap.
        for pass in 0..2 {
            let (lo, hi) = if pass == 0 {
                (self.hint, self.frames)
            } else {
                (0, self.frames)
            };
            let mut start = lo;
            while start < hi {
                let physical_page = base_page.checked_add(start as u64)?;
                let aligned_page = physical_page.checked_add(alignment_pages as u64 - 1)?
                    & !((alignment_pages as u64) - 1);
                start = usize::try_from(aligned_page.checked_sub(base_page)?).ok()?;
                let end = start.checked_add(n)?;
                if end > hi {
                    break;
                }
                if (start..end).all(|index| !self.get(index)) {
                    for index in start..end {
                        self.set(index, true);
                    }
                    self.free -= n;
                    self.hint = end % self.frames.max(1);
                    return Some(self.base + start as u64 * PAGE);
                }
                start = start.checked_add(alignment_pages)?;
            }
            if self.hint == 0 {
                break;
            }
        }
        None
    }
    /// Allocate a contiguous run wholly inside a caller-designated mapped physical range.
    /// The range is clipped to the allocator and rounded inward to complete pages. This is
    /// used for early page-table backing so the kernel never writes through an unmapped alias.
    pub fn alloc_contig_in_range(
        &mut self,
        n: usize,
        range_start: u64,
        range_end: u64,
    ) -> Option<u64> {
        if n == 0 || n > self.free || range_start >= range_end {
            return None;
        }
        let allocator_end = self
            .base
            .checked_add((self.frames as u64).checked_mul(PAGE)?)?;
        let clipped_start = range_start.max(self.base);
        let clipped_end = range_end.min(allocator_end);
        if clipped_start >= clipped_end {
            return None;
        }
        let start = usize::try_from(
            clipped_start
                .checked_add(PAGE - 1)?
                .checked_sub(self.base)?
                / PAGE,
        )
        .ok()?;
        let end = usize::try_from(clipped_end.checked_sub(self.base)? / PAGE).ok()?;
        let last = end.checked_sub(n)?;
        if start > last {
            return None;
        }
        // Prefer the allocator hint, then wrap once within the permitted range.
        for pass in 0..2 {
            let (lo, hi) = if pass == 0 {
                (start.max(self.hint), last)
            } else {
                (start, last.min(self.hint.saturating_sub(1)))
            };
            if lo > hi {
                continue;
            }
            for candidate in lo..=hi {
                let finish = candidate.checked_add(n)?;
                if (candidate..finish).all(|index| !self.get(index)) {
                    for index in candidate..finish {
                        self.set(index, true);
                    }
                    self.free -= n;
                    self.hint = finish % self.frames.max(1);
                    return Some(self.base + candidate as u64 * PAGE);
                }
            }
        }
        None
    }

    pub fn alloc(&mut self) -> Option<u64> {
        self.alloc_contig(1)
    }

    /// Mark a physical range used (kernel image, DTB, MMIO holes inside RAM).
    pub fn reserve(&mut self, addr: u64, len: u64) {
        let Some(end_addr) = addr.checked_add(len) else {
            return;
        };
        if len == 0 {
            return;
        }
        let allocator_end = self
            .base
            .saturating_add((self.frames as u64).saturating_mul(PAGE));
        let clipped_start = addr.max(self.base);
        let clipped_end = end_addr.min(allocator_end);
        if clipped_start >= clipped_end {
            return;
        }
        let start = ((clipped_start - self.base) / PAGE) as usize;
        let end = ((clipped_end - self.base).div_ceil(PAGE) as usize).min(self.frames);
        for i in start..end {
            if !self.get(i) {
                self.set(i, true);
                self.free -= 1;
            }
        }
    }

    pub fn free_contig(&mut self, addr: u64, n: usize) -> Result<(), FrameError> {
        if !addr.is_multiple_of(PAGE) {
            return Err(FrameError::Unaligned);
        }
        if addr < self.base {
            return Err(FrameError::OutOfRange);
        }
        let start = ((addr - self.base) / PAGE) as usize;
        let end = start.checked_add(n).ok_or(FrameError::OutOfRange)?;
        if n == 0 || end > self.frames {
            return Err(FrameError::OutOfRange);
        }
        if (start..end).any(|i| !self.get(i)) {
            return Err(FrameError::DoubleFree);
        }
        for i in start..end {
            self.set(i, false);
        }
        self.free += n;
        if start < self.hint {
            self.hint = start;
        }
        Ok(())
    }
}
