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
    OverlappingRegion,
    Frame(FrameError),
    NotManaged,
    Reserved,
    Owned,
    StaleLease,
    WrongOwner,
}

pub const MAX_FRAME_LEASES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameLease {
    pub token: u64,
    pub address: u64,
}

/// Ownership for a small physically contiguous run (currently up to four pages).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameRunLease {
    pub base: u64,
    pub count: u8,
    pub leases: [Option<FrameLease>; 4],
}

#[derive(Clone, Copy)]
struct LeaseEntry {
    token: u64,
    address: u64,
    owner: u64,
}

impl From<FrameError> for PoolError {
    fn from(value: FrameError) -> Self {
        Self::Frame(value)
    }
}

pub struct FrameLeaseStore {
    entries: [Option<LeaseEntry>; MAX_FRAME_LEASES],
    generations: [u32; MAX_FRAME_LEASES],
    active: usize,
}

impl FrameLeaseStore {
    pub const fn new() -> Self {
        Self {
            entries: [None; MAX_FRAME_LEASES],
            generations: [1; MAX_FRAME_LEASES],
            active: 0,
        }
    }

    /// Copy active physical lease addresses for one owner into caller storage.
    /// Returns the number copied; excess leases are omitted when the output is short.
    pub fn owner_addresses(&self, owner: u64, output: &mut [u64]) -> usize {
        let mut count = 0;
        for entry in self.entries.iter().flatten() {
            if entry.owner == owner && count < output.len() {
                output[count] = entry.address;
                count += 1;
            }
        }
        count
    }
}

impl Default for FrameLeaseStore {
    fn default() -> Self {
        Self::new()
    }
}

const MAX_POOL_BANKS: usize = 32;
const MAX_POOL_RESERVATIONS: usize = 128;

#[derive(Clone, Copy)]
struct PoolRange {
    start: u64,
    end: u64,
}

impl PoolRange {
    const EMPTY: Self = Self { start: 0, end: 0 };
}

pub struct FramePool<'a> {
    allocator: FrameAlloc<'a>,
    lease_store: &'a mut FrameLeaseStore,
    base: u64,
    frames: usize,
    banks: [PoolRange; MAX_POOL_BANKS],
    bank_count: usize,
    reserved: [PoolRange; MAX_POOL_RESERVATIONS],
    reserved_count: usize,
}

impl<'a> FramePool<'a> {
    /// Creates a pool over a span, enabling only complete pages covered by usable banks.
    /// The allocator bitmap itself marks gaps and all later reservations as permanently used;
    /// compact range metadata replaces per-frame managed/reserved bitmaps.
    pub fn new(
        bits: &'a mut [u64],
        lease_store: &'a mut FrameLeaseStore,
        base: u64,
        frames: usize,
        usable: &[(u64, u64)],
    ) -> Result<Self, PoolError> {
        if !base.is_multiple_of(PAGE) {
            return Err(PoolError::Frame(FrameError::Unaligned));
        }
        let words = frames.checked_add(63).ok_or(PoolError::BitmapTooSmall)? / 64;
        if bits.len() < words {
            return Err(PoolError::BitmapTooSmall);
        }
        let span = (frames as u64)
            .checked_mul(PAGE)
            .ok_or(PoolError::InvalidRegion)?;
        let end = base.checked_add(span).ok_or(PoolError::InvalidRegion)?;

        // Validate every bank before touching allocator metadata.
        for (index, &(region_base, region_size)) in usable.iter().enumerate() {
            if region_size == 0 {
                return Err(PoolError::InvalidRegion);
            }
            let region_end = region_base
                .checked_add(region_size)
                .ok_or(PoolError::InvalidRegion)?;
            for &(other_base, other_size) in &usable[..index] {
                let other_end = other_base
                    .checked_add(other_size)
                    .ok_or(PoolError::InvalidRegion)?;
                if region_base < other_end && other_base < region_end {
                    return Err(PoolError::OverlappingRegion);
                }
            }
        }

        let mut banks = [PoolRange::EMPTY; MAX_POOL_BANKS];
        let mut bank_count = 0usize;
        for &(region_base, region_size) in usable {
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
            if bank_count == MAX_POOL_BANKS {
                return Err(PoolError::InvalidRegion);
            }
            banks[bank_count] = PoolRange {
                start: aligned_start,
                end: aligned_end,
            };
            bank_count += 1;
        }

        lease_store.entries.fill(None);
        lease_store.generations.fill(1);
        lease_store.active = 0;
        let mut allocator = FrameAlloc::new_reserved(bits, base, frames)?;
        for bank in banks.iter().take(bank_count) {
            let count = ((bank.end - bank.start) / PAGE) as usize;
            allocator.free_contig(bank.start, count)?;
        }

        Ok(Self {
            allocator,
            lease_store,
            base,
            frames,
            banks,
            bank_count,
            reserved: [PoolRange::EMPTY; MAX_POOL_RESERVATIONS],
            reserved_count: 0,
        })
    }

    fn is_managed_page(&self, address: u64) -> bool {
        self.banks.iter().take(self.bank_count).any(|range| {
            range.start <= address
                && address
                    .checked_add(PAGE)
                    .is_some_and(|end| end <= range.end)
        })
    }

    fn is_reserved_page(&self, address: u64) -> bool {
        self.reserved
            .iter()
            .take(self.reserved_count)
            .any(|range| range.start <= address && address < range.end)
    }

    fn add_reserved_range(&mut self, start: u64, end: u64) -> Result<(), PoolError> {
        let mut merged = PoolRange { start, end };
        let mut index = 0usize;
        while index < self.reserved_count {
            let current = self.reserved[index];
            if current.start <= merged.end && merged.start <= current.end {
                merged.start = merged.start.min(current.start);
                merged.end = merged.end.max(current.end);
                self.reserved_count -= 1;
                self.reserved[index] = self.reserved[self.reserved_count];
                self.reserved[self.reserved_count] = PoolRange::EMPTY;
            } else {
                index += 1;
            }
        }
        if self.reserved_count == MAX_POOL_RESERVATIONS {
            return Err(PoolError::InvalidRegion);
        }
        self.reserved[self.reserved_count] = merged;
        self.reserved_count += 1;
        Ok(())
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

    fn lease_slot(&self, token: u64, address: u64) -> Result<(usize, LeaseEntry), PoolError> {
        let slot = (token & 0xffff) as usize;
        if slot >= MAX_FRAME_LEASES {
            return Err(PoolError::StaleLease);
        }
        let entry = self.lease_store.entries[slot].ok_or(PoolError::StaleLease)?;
        if entry.token != token || entry.address != address {
            return Err(PoolError::StaleLease);
        }
        Ok((slot, entry))
    }

    fn allocate_lease_slot(&mut self, address: u64, owner: u64) -> Option<FrameLease> {
        let slot = self.lease_store.entries.iter().position(Option::is_none)?;
        let generation = self.lease_store.generations[slot].max(1);
        let token = ((generation as u64) << 16) | slot as u64;
        self.lease_store.entries[slot] = Some(LeaseEntry {
            token,
            address,
            owner,
        });
        self.lease_store.active += 1;
        Some(FrameLease { token, address })
    }

    /// Allocate one frame and bind its first lease to a process or kernel owner.
    pub fn alloc_owned(&mut self, owner: u64) -> Option<FrameLease> {
        if !self.lease_store.entries.iter().any(Option::is_none) {
            return None;
        }
        let address = self.allocator.alloc()?;
        match self.allocate_lease_slot(address, owner) {
            Some(lease) => Some(lease),
            None => {
                let _ = self.allocator.free_contig(address, 1);
                None
            }
        }
    }

    /// Create a second ownership lease for a shared frame.
    pub fn clone_lease(
        &mut self,
        owner: u64,
        new_owner: u64,
        lease: FrameLease,
    ) -> Result<FrameLease, PoolError> {
        let (_, entry) = self.lease_slot(lease.token, lease.address)?;
        if entry.owner != owner {
            return Err(PoolError::WrongOwner);
        }
        self.allocate_lease_slot(entry.address, new_owner)
            .ok_or(PoolError::Owned)
    }

    /// Release one owner's lease. The physical frame returns only after its final lease.
    pub fn release_lease(&mut self, owner: u64, lease: FrameLease) -> Result<(), PoolError> {
        let (slot, entry) = self.lease_slot(lease.token, lease.address)?;
        if entry.owner != owner {
            return Err(PoolError::WrongOwner);
        }
        self.lease_store.entries[slot] = None;
        self.lease_store.active -= 1;
        self.lease_store.generations[slot] =
            self.lease_store.generations[slot].wrapping_add(1).max(1);
        if !self
            .lease_store
            .entries
            .iter()
            .flatten()
            .any(|other| other.address == entry.address)
        {
            self.allocator.free_contig(entry.address, 1)?;
        }
        Ok(())
    }

    /// Validate that a lease token still names the requested frame and owner.
    /// This is intentionally read-only so page-table backends can reject stale or
    /// cross-process ownership before publishing a descriptor.
    pub fn validate_lease(&self, owner: u64, lease: FrameLease) -> bool {
        self.lease_slot(lease.token, lease.address)
            .is_ok_and(|(_, entry)| entry.owner == owner)
    }

    /// Allocate up to four contiguous pages with physical-start alignment and
    /// an independent ownership lease for every page in the run.
    pub fn alloc_run_owned(
        &mut self,
        owner: u64,
        count: usize,
        alignment_pages: usize,
    ) -> Option<FrameRunLease> {
        if count == 0 || count > 4 || alignment_pages == 0 || !alignment_pages.is_power_of_two() {
            return None;
        }
        if self
            .lease_store
            .entries
            .iter()
            .filter(|entry| entry.is_none())
            .count()
            < count
        {
            return None;
        }
        let base = self
            .allocator
            .alloc_contig_aligned(count, alignment_pages)?;
        let mut leases = [None; 4];
        for index in 0..count {
            let address = base + index as u64 * PAGE;
            match self.allocate_lease_slot(address, owner) {
                Some(lease) => leases[index] = Some(lease),
                None => {
                    for lease in leases.iter().flatten().copied() {
                        if let Ok((slot, _)) = self.lease_slot(lease.token, lease.address) {
                            self.lease_store.entries[slot] = None;
                            self.lease_store.active -= 1;
                            self.lease_store.generations[slot] =
                                self.lease_store.generations[slot].wrapping_add(1).max(1);
                        }
                    }
                    let _ = self.allocator.free_contig(base, count);
                    return None;
                }
            }
        }
        Some(FrameRunLease {
            base,
            count: count as u8,
            leases,
        })
    }

    /// Release every page lease in a run after validating the complete run first.
    pub fn release_run_owned(&mut self, owner: u64, run: FrameRunLease) -> Result<(), PoolError> {
        let count = run.count as usize;
        if count == 0 || count > 4 || !run.base.is_multiple_of(PAGE) {
            return Err(PoolError::StaleLease);
        }
        for index in 0..count {
            let lease = run.leases[index].ok_or(PoolError::StaleLease)?;
            if lease.address != run.base + index as u64 * PAGE {
                return Err(PoolError::StaleLease);
            }
            let (_, entry) = self.lease_slot(lease.token, lease.address)?;
            if entry.owner != owner {
                return Err(PoolError::WrongOwner);
            }
        }
        if run.leases[count..].iter().any(Option::is_some) {
            return Err(PoolError::StaleLease);
        }
        for lease in run.leases.iter().take(count).flatten().copied() {
            self.release_lease(owner, lease)?;
        }
        Ok(())
    }

    pub fn lease_count(&self, address: u64) -> usize {
        self.lease_store
            .entries
            .iter()
            .flatten()
            .filter(|entry| entry.address == address)
            .count()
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
        let rounded_start = lo & !(PAGE - 1);
        let rounded_end = hi.checked_add(PAGE - 1).ok_or(PoolError::InvalidRegion)? & !(PAGE - 1);
        if self
            .lease_store
            .entries
            .iter()
            .flatten()
            .any(|entry| entry.address >= rounded_start && entry.address < rounded_end)
        {
            return Err(PoolError::Owned);
        }
        self.add_reserved_range(rounded_start, rounded_end)?;
        self.allocator.reserve(addr, len);
        Ok(())
    }

    /// Allocate and lease one page from a physical range that the architecture
    /// guarantees is already identity mapped. Reservations and bank holes remain
    /// excluded by the underlying allocator.
    pub fn alloc_owned_in_range(
        &mut self,
        owner: u64,
        range_start: u64,
        range_end: u64,
    ) -> Option<FrameLease> {
        if !self.lease_store.entries.iter().any(Option::is_none) {
            return None;
        }
        let address = self
            .allocator
            .alloc_contig_in_range(1, range_start, range_end)?;
        match self.allocate_lease_slot(address, owner) {
            Some(lease) => Some(lease),
            None => {
                let _ = self.allocator.free_contig(address, 1);
                None
            }
        }
    }

    pub fn alloc(&mut self) -> Option<u64> {
        self.allocator.alloc()
    }

    pub fn alloc_contig(&mut self, count: usize) -> Option<u64> {
        self.allocator.alloc_contig(count)
    }

    /// Release only frames that belong to a usable bank and were not reserved by boot.
    pub fn free_contig(&mut self, addr: u64, count: usize) -> Result<(), PoolError> {
        self.indices(addr, count)?;
        let span = (count as u64)
            .checked_mul(PAGE)
            .ok_or(PoolError::Frame(FrameError::OutOfRange))?;
        let range_end = addr
            .checked_add(span)
            .ok_or(PoolError::Frame(FrameError::OutOfRange))?;
        // Walk bank intervals once; adjacent usable banks may jointly cover the range.
        let mut cursor = addr;
        while cursor < range_end {
            let Some(bank) = self
                .banks
                .iter()
                .take(self.bank_count)
                .find(|bank| bank.start <= cursor && cursor < bank.end)
            else {
                return Err(PoolError::NotManaged);
            };
            cursor = bank.end.min(range_end);
        }
        if self
            .reserved
            .iter()
            .take(self.reserved_count)
            .any(|range| range.start < range_end && addr < range.end)
        {
            return Err(PoolError::Reserved);
        }
        // Check the bounded lease registry once for the whole range, rather than
        // rescanning all lease slots for every page in a large contiguous release.
        if self.lease_store.active != 0
            && self
                .lease_store
                .entries
                .iter()
                .flatten()
                .any(|entry| entry.address >= addr && entry.address < range_end)
        {
            return Err(PoolError::Owned);
        }
        self.allocator.free_contig(addr, count)?;
        Ok(())
    }

    /// Copy the active physical lease addresses belonging to one process owner.
    pub fn owner_lease_addresses(&self, owner: u64, output: &mut [u64]) -> usize {
        self.lease_store.owner_addresses(owner, output)
    }

    pub fn free_frames(&self) -> usize {
        self.allocator.free_frames()
    }

    pub fn total_frames(&self) -> usize {
        self.frames
    }

    pub fn is_managed(&self, addr: u64) -> bool {
        addr.is_multiple_of(PAGE) && self.is_managed_page(addr)
    }

    pub fn is_reserved(&self, addr: u64) -> bool {
        addr.is_multiple_of(PAGE) && self.is_reserved_page(addr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discontiguous_banks_never_allocate_the_gap() {
        let mut bits = [0; 2];
        let mut lease_store = FrameLeaseStore::new();
        let banks = [(0x1000, 3 * PAGE), (0x6000, 2 * PAGE)];
        let mut pool = FramePool::new(&mut bits, &mut lease_store, 0x1000, 8, &banks).unwrap();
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
    fn lease_store_capacity_exhaustion_is_deterministic_and_recoverable() {
        const FRAME_COUNT: usize = MAX_FRAME_LEASES * 2;
        const OWNER: u64 = 0x55;
        let mut bits = [0u64; 128];
        let mut lease_store = FrameLeaseStore::new();
        let banks = [(0x1000, FRAME_COUNT as u64 * PAGE)];
        let mut pool =
            FramePool::new(&mut bits, &mut lease_store, 0x1000, FRAME_COUNT, &banks).unwrap();
        let mut leases = Vec::with_capacity(MAX_FRAME_LEASES);
        for _ in 0..MAX_FRAME_LEASES {
            leases.push(pool.alloc_owned(OWNER).expect("lease capacity available"));
        }
        assert_eq!(pool.free_frames(), MAX_FRAME_LEASES);
        assert!(pool.alloc_owned(OWNER).is_none());
        assert_eq!(pool.free_frames(), MAX_FRAME_LEASES);

        for lease in leases {
            pool.release_lease(OWNER, lease).unwrap();
        }
        assert_eq!(pool.free_frames(), FRAME_COUNT);
        let recovered = pool.alloc_owned(OWNER).expect("lease slot recovered");
        pool.release_lease(OWNER, recovered).unwrap();
        assert_eq!(pool.free_frames(), FRAME_COUNT);
    }

    #[test]
    fn reservation_cannot_be_released_and_is_idempotent() {
        let mut bits = [0; 1];
        let mut lease_store = FrameLeaseStore::new();
        let mut pool = FramePool::new(
            &mut bits,
            &mut lease_store,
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
        let mut bits = [0; 1];
        let mut lease_store = FrameLeaseStore::new();
        let mut pool = FramePool::new(
            &mut bits,
            &mut lease_store,
            0x1000,
            8,
            &[(0x1800, 4 * PAGE)],
        )
        .unwrap();
        assert_eq!(pool.free_frames(), 3);
        assert_eq!(pool.free_contig(0x1000, 1), Err(PoolError::NotManaged));
        assert_eq!(pool.free_contig(0x5000, 1), Err(PoolError::NotManaged));
    }

    #[test]
    fn contiguous_free_rejects_a_lease_anywhere_inside_the_range() {
        let mut bits = [0u64; 1];
        let mut leases = FrameLeaseStore::new();
        let mut pool =
            FramePool::new(&mut bits, &mut leases, 0x1000, 8, &[(0x1000, 8 * PAGE)]).unwrap();
        let first = pool.alloc_contig(1).unwrap();
        let owned = pool.alloc_owned(7).unwrap();
        let tail = pool.alloc_contig(2).unwrap();
        assert_eq!(first, 0x1000);
        assert_eq!(owned.address, 0x2000);
        assert_eq!(tail, 0x3000);
        assert_eq!(pool.free_contig(first, 4), Err(PoolError::Owned));
        assert_eq!(pool.free_frames(), 4);
        pool.release_lease(7, owned).unwrap();
        pool.free_contig(first, 1).unwrap();
        pool.free_contig(tail, 2).unwrap();
        assert_eq!(pool.free_frames(), 8);
    }

    #[test]
    fn frame_leases_enforce_owner_and_reclaim_only_after_last_release() {
        let mut bits = [0; 1];
        let mut lease_store = FrameLeaseStore::new();
        let mut pool = FramePool::new(
            &mut bits,
            &mut lease_store,
            0x1000,
            8,
            &[(0x1000, 8 * PAGE)],
        )
        .unwrap();
        let first = pool.alloc_owned(10).unwrap();
        assert_eq!(pool.free_contig(first.address, 1), Err(PoolError::Owned));
        let shared = pool.clone_lease(10, 20, first).unwrap();
        assert_eq!(pool.lease_count(first.address), 2);
        assert_eq!(pool.release_lease(30, first), Err(PoolError::WrongOwner));
        pool.release_lease(10, first).unwrap();
        assert_eq!(pool.free_frames(), 7);
        assert_eq!(pool.lease_count(first.address), 1);
        pool.release_lease(20, shared).unwrap();
        assert_eq!(pool.free_frames(), 8);
        assert_eq!(pool.release_lease(20, shared), Err(PoolError::StaleLease));
    }

    #[test]
    fn aligned_run_leases_preserve_alignment_and_shared_frame_lifetime() {
        let mut bits = [0; 1];
        let mut lease_store = FrameLeaseStore::new();
        let mut pool = FramePool::new(
            &mut bits,
            &mut lease_store,
            0x1000,
            16,
            &[(0x1000, 16 * PAGE)],
        )
        .unwrap();
        let run = pool.alloc_run_owned(41, 4, 4).unwrap();
        assert_eq!(run.base % (4 * PAGE), 0);
        assert_eq!(run.count, 4);
        let first = run.leases[0].unwrap();
        assert!(pool.validate_lease(41, first));
        assert!(!pool.validate_lease(42, first));
        let shared = pool.clone_lease(41, 42, first).unwrap();
        pool.release_run_owned(41, run).unwrap();
        assert_eq!(pool.lease_count(first.address), 1);
        assert_eq!(pool.free_frames(), 15);
        pool.release_lease(42, shared).unwrap();
        assert_eq!(pool.free_frames(), 16);
        assert!(!pool.validate_lease(42, shared));
    }

    #[test]
    fn leases_cannot_be_reserved_while_owned() {
        let mut bits = [0; 1];
        let mut lease_store = FrameLeaseStore::new();
        let mut pool = FramePool::new(
            &mut bits,
            &mut lease_store,
            0x1000,
            8,
            &[(0x1000, 8 * PAGE)],
        )
        .unwrap();
        let lease = pool.alloc_owned(7).unwrap();
        assert_eq!(pool.reserve(lease.address, PAGE), Err(PoolError::Owned));
        pool.release_lease(7, lease).unwrap();
        pool.reserve(lease.address, PAGE).unwrap();
        assert!(pool.is_reserved(lease.address));
    }

    #[test]
    fn owned_table_frames_can_be_allocated_only_from_mapped_ranges() {
        let mut bits = [0; 1];
        let mut lease_store = FrameLeaseStore::new();
        let banks = [(0x1000, 8 * PAGE), (0x9000, 8 * PAGE)];
        let mut pool = FramePool::new(&mut bits, &mut lease_store, 0x1000, 16, &banks).unwrap();
        pool.reserve(0xa000, PAGE).unwrap();

        let first = pool
            .alloc_owned_in_range(77, 0x9000, 0x11000)
            .expect("mapped range should contain a free page");
        let second = pool
            .alloc_owned_in_range(77, 0x9000, 0x11000)
            .expect("mapped range should contain another free page");
        assert_eq!(first.address, 0x9000);
        assert_eq!(second.address, 0xb000);
        assert!(pool.is_managed(first.address));
        assert!(pool.is_managed(second.address));
        assert!(!pool.is_reserved(first.address));
        assert!(!pool.is_reserved(second.address));
        assert_eq!(pool.alloc_owned_in_range(77, 0x11000, 0x13000), None);
        pool.release_lease(77, first).unwrap();
        pool.release_lease(77, second).unwrap();
    }

    #[test]
    fn overlapping_banks_are_rejected() {
        let mut bits = [0; 2];
        let mut lease_store = FrameLeaseStore::new();
        let banks = [(0x1000, 3 * PAGE), (0x3000, 2 * PAGE)];
        assert_eq!(
            FramePool::new(&mut bits, &mut lease_store, 0x1000, 8, &banks,).err(),
            Some(PoolError::OverlappingRegion)
        );
    }

    #[test]
    fn adjacent_banks_are_valid_and_exhaustion_is_deterministic() {
        let mut bits = [0; 1];
        let mut lease_store = FrameLeaseStore::new();
        let banks = [(0x1000, 2 * PAGE), (0x3000, 2 * PAGE)];
        let mut pool = FramePool::new(&mut bits, &mut lease_store, 0x1000, 4, &banks).unwrap();
        assert_eq!(pool.free_frames(), 4);
        let adjacent_run = pool.alloc_contig(4).unwrap();
        assert_eq!(adjacent_run, 0x1000);
        pool.free_contig(adjacent_run, 4).unwrap();
        assert_eq!(pool.free_frames(), 4);
        for _ in 0..4 {
            assert!(pool.alloc().is_some());
        }
        assert_eq!(pool.alloc(), None);
    }

    #[test]
    fn repeated_shared_lease_churn_restores_every_frame_and_rejects_stale_tokens() {
        let mut bits = [0u64; 1];
        let mut leases = FrameLeaseStore::new();
        let mut pool =
            FramePool::new(&mut bits, &mut leases, 0x1000, 32, &[(0x1000, 32 * PAGE)]).unwrap();
        let baseline = pool.free_frames();
        for cycle in 0..512u64 {
            let owner = cycle + 1;
            let recipient = owner + 10_000;
            let original = pool.alloc_owned(owner).unwrap();
            let shared = pool.clone_lease(owner, recipient, original).unwrap();
            assert_eq!(pool.lease_count(original.address), 2);
            assert_eq!(pool.free_frames(), baseline - 1);
            pool.release_lease(owner, original).unwrap();
            assert_eq!(pool.lease_count(original.address), 1);
            assert_eq!(pool.free_frames(), baseline - 1);
            assert_eq!(
                pool.release_lease(owner, original),
                Err(PoolError::StaleLease)
            );
            pool.release_lease(recipient, shared).unwrap();
            assert_eq!(pool.free_frames(), baseline);
            assert_eq!(
                pool.release_lease(recipient, shared),
                Err(PoolError::StaleLease)
            );
        }
    }

    #[test]
    fn malformed_regions_and_metadata_capacity_are_rejected() {
        let mut bits = [0; 1];
        let mut lease_store = FrameLeaseStore::new();
        assert_eq!(
            FramePool::new(&mut bits, &mut lease_store, 0x1000, 8, &[(u64::MAX - 3, 8)]).err(),
            Some(PoolError::InvalidRegion)
        );
        assert_eq!(
            FramePool::new(&mut bits[..0], &mut lease_store, 0x1000, 8, &[],).err(),
            Some(PoolError::BitmapTooSmall)
        );
    }
}
