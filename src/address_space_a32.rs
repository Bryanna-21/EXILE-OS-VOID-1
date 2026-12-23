//! ARMv7-A short-descriptor backend with managed, aligned table-frame runs.
//!
//! The first-level translation table occupies four contiguous 4-KiB frames aligned
//! to 16 KiB. Coarse second-level tables occupy one managed 4-KiB frame (the
//! architecture consumes its first 1 KiB). The caller must serialize edits and
//! keep managed RAM identity mapped. The kernel process switch path activates these
//! managed roots for user processes and retains static roots for kernel threads.
use crate::address_space::{AddressSpaceError, EntryKind, PageTableBackend, Permissions};
use crate::frame_pool::{FrameLease, FramePool, FrameRunLease};
use crate::pt;
use crate::pt32;

const PAGE_BYTES: usize = 4096;
const L1_ENTRIES: usize = 4096;
const L2_ENTRIES: usize = 256;
// Bounded static registry for dynamically managed translation tables.
const MAX_MANAGED_TABLES: usize = 512;

#[derive(Clone, Copy)]
struct TableRecord {
    owner: u64,
    level: usize,
    run: FrameRunLease,
}

pub struct Armv7PageTableState {
    tables: [Option<TableRecord>; MAX_MANAGED_TABLES],
}

impl Armv7PageTableState {
    pub const fn new() -> Self {
        Self {
            tables: [None; MAX_MANAGED_TABLES],
        }
    }
}

impl Armv7PageTableState {
    pub const fn registry_capacity(&self) -> usize {
        MAX_MANAGED_TABLES
    }

    pub fn live_tables(&self) -> usize {
        self.tables.iter().filter(|record| record.is_some()).count()
    }
}

pub struct Armv7PageTableBackend<'pool, 'memory, 'state> {
    frames: &'pool mut FramePool<'memory>,
    state: &'state mut Armv7PageTableState,
}

impl<'pool, 'memory, 'state> Armv7PageTableBackend<'pool, 'memory, 'state> {
    pub fn new(
        frames: &'pool mut FramePool<'memory>,
        state: &'state mut Armv7PageTableState,
    ) -> Self {
        Self { frames, state }
    }

    fn table_ptr(physical: u64) -> *mut u32 {
        physical as usize as *mut u32
    }

    fn record_slot(&self, owner: u64, level: usize, physical: u64) -> Option<usize> {
        self.state.tables.iter().position(|record| {
            record.is_some_and(|known| {
                known.owner == owner && known.level == level && known.run.base == physical
            })
        })
    }

    fn kind(permissions: Permissions) -> pt::Kind {
        if permissions.device {
            pt::Kind::Device
        } else if permissions.user {
            if permissions.writable {
                pt::Kind::UserData
            } else if permissions.executable {
                pt::Kind::UserText
            } else {
                pt::Kind::UserRodata
            }
        } else if permissions.writable {
            pt::Kind::Data
        } else if permissions.executable {
            pt::Kind::Text
        } else {
            pt::Kind::Rodata
        }
    }

    fn entries(level: usize) -> Option<usize> {
        match level {
            0 => Some(L1_ENTRIES),
            1 => Some(L2_ENTRIES),
            _ => None,
        }
    }
}

impl PageTableBackend for Armv7PageTableBackend<'_, '_, '_> {
    fn allocate_table(&mut self, owner: u64, level: usize) -> Option<u64> {
        let slot = self.state.tables.iter().position(Option::is_none)?;
        let (count, alignment_pages) = match level {
            0 => (4, 4), // 16-KiB TTBR root, aligned to 16 KiB.
            1 => (1, 1),
            _ => return None,
        };
        let run = self.frames.alloc_run_owned(owner, count, alignment_pages)?;
        if run.base > u32::MAX as u64 || (level == 0 && !run.base.is_multiple_of(16 * 1024)) {
            let _ = self.frames.release_run_owned(owner, run);
            return None;
        }
        let bytes = count * PAGE_BYTES;
        // SAFETY: the run is exclusive, aligned, and held by the recorded leases.
        unsafe { core::ptr::write_bytes(Self::table_ptr(run.base) as *mut u8, 0, bytes) };
        self.state.tables[slot] = Some(TableRecord { owner, level, run });
        Some(run.base)
    }

    fn release_table(
        &mut self,
        owner: u64,
        level: usize,
        physical: u64,
    ) -> Result<(), AddressSpaceError> {
        let slot = self
            .record_slot(owner, level, physical)
            .ok_or(AddressSpaceError::Ownership)?;
        let record = self.state.tables[slot].ok_or(AddressSpaceError::Backend)?;
        let count = Self::entries(level).ok_or(AddressSpaceError::InvalidGeometry)?;
        // SAFETY: the table record proves this is a live table owned by this backend.
        if level != 0 {
            let entries = unsafe { core::slice::from_raw_parts(Self::table_ptr(physical), count) };
            if entries.iter().any(|entry| *entry != 0) {
                return Err(AddressSpaceError::Backend);
            }
        }
        self.frames
            .release_run_owned(owner, record.run)
            .map_err(|_| AddressSpaceError::InvalidLease)?;
        self.state.tables[slot] = None;
        Ok(())
    }

    fn read_entry(&self, table: u64, level: usize, index: usize) -> u64 {
        assert!(index < Self::entries(level).expect("invalid ARM table level"));
        // SAFETY: the address-space engine validates table descriptors and serializes access.
        unsafe { core::ptr::read_volatile(Self::table_ptr(table).add(index)) as u64 }
    }

    fn write_entry(&mut self, table: u64, level: usize, index: usize, value: u64) {
        assert!(index < Self::entries(level).expect("invalid ARM table level"));
        assert!(value <= u32::MAX as u64);
        // SAFETY: the address-space engine owns this table and serializes writes.
        unsafe { core::ptr::write_volatile(Self::table_ptr(table).add(index), value as u32) };
    }

    fn entry_kind(&self, descriptor: u64, level: usize) -> EntryKind {
        match level {
            0 => match descriptor & 0b11 {
                0 => EntryKind::Empty,
                1 => EntryKind::Table,
                2 => EntryKind::Leaf,
                _ => EntryKind::Invalid,
            },
            1 => {
                if descriptor & 0b10 == 0 {
                    EntryKind::Empty
                } else {
                    EntryKind::Leaf
                }
            }
            _ => EntryKind::Invalid,
        }
    }

    fn table_address(&self, descriptor: u64, level: usize) -> Option<u64> {
        (level == 0 && self.entry_kind(descriptor, level) == EntryKind::Table)
            .then_some(descriptor & 0xffff_fc00)
    }

    fn table_descriptor(&self, physical: u64, level: usize) -> Result<u64, AddressSpaceError> {
        if level != 0 || physical > u32::MAX as u64 || !physical.is_multiple_of(1024) {
            return Err(AddressSpaceError::AddressOutOfRange);
        }
        Ok(pt32::table(physical as u32) as u64)
    }

    fn leaf_descriptor(
        &self,
        physical: u64,
        permissions: Permissions,
    ) -> Result<u64, AddressSpaceError> {
        if !physical.is_multiple_of(PAGE_BYTES as u64) {
            return Err(AddressSpaceError::Unaligned);
        }
        if physical > u32::MAX as u64 {
            return Err(AddressSpaceError::AddressOutOfRange);
        }
        Ok(pt32::small_page(physical as u32, Self::kind(permissions)) as u64)
    }

    fn leaf_address(&self, descriptor: u64) -> Option<u64> {
        (descriptor & 0b10 != 0).then_some(descriptor & 0xffff_f000)
    }

    fn validate_lease(&self, owner: u64, lease: FrameLease) -> bool {
        self.frames.validate_lease(owner, lease)
    }

    fn clone_lease(
        &mut self,
        source_owner: u64,
        target_owner: u64,
        lease: FrameLease,
    ) -> Result<FrameLease, AddressSpaceError> {
        self.frames
            .clone_lease(source_owner, target_owner, lease)
            .map_err(|_| AddressSpaceError::Ownership)
    }

    fn release_lease(&mut self, owner: u64, lease: FrameLease) -> Result<(), AddressSpaceError> {
        self.frames
            .release_lease(owner, lease)
            .map_err(|_| AddressSpaceError::InvalidLease)
    }

    fn invalidate(&mut self, virtual_address: u64) {
        let operand = virtual_address as u32;
        // SAFETY: invalidate the unified TLB entry for this MVA after descriptor writes.
        unsafe {
            core::arch::asm!(
                "dsb ishst",
                "mcr p15, 0, {va}, c8, c7, 1",
                "dsb ish",
                "isb",
                va = in(reg) operand,
                options(nostack)
            );
        }
    }
}
