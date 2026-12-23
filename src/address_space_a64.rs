//! Managed-frame-backed AArch64 page-table backend.
//!
//! This backend implements the generic address-space engine against real 4-KiB
//! AArch64 translation-table pages. The caller must hold the kernel's page-table
//! serialization lock and the allocated RAM must remain identity mapped while
//! edits are performed. It deliberately does not activate TTBR0: architecture
//! activation remains a separate integration gate until process switching has
//! been migrated from the legacy per-slot roots.
use crate::address_space::{AddressSpaceError, EntryKind, PageTableBackend, Permissions};
use crate::frame_pool::{FrameLease, FramePool};
use crate::pt;

const PAGE_BYTES: usize = 4096;
const ENTRIES_PER_TABLE: usize = 512;
// Bounded static registry for dynamically managed translation tables.
const MAX_MANAGED_TABLES: usize = 512;

#[derive(Clone, Copy)]
struct TableRecord {
    owner: u64,
    level: usize,
    lease: FrameLease,
}

/// AArch64 backend using FramePool ownership leases for every translation table
/// and every mapped leaf. No heap allocation is required.
pub struct Aarch64PageTableState {
    tables: [Option<TableRecord>; MAX_MANAGED_TABLES],
}

impl Aarch64PageTableState {
    pub const fn new() -> Self {
        Self {
            tables: [None; MAX_MANAGED_TABLES],
        }
    }
}

impl Aarch64PageTableState {
    pub const fn registry_capacity(&self) -> usize {
        MAX_MANAGED_TABLES
    }

    pub fn live_tables(&self) -> usize {
        self.tables.iter().filter(|record| record.is_some()).count()
    }
}

pub struct Aarch64PageTableBackend<'pool, 'memory, 'state> {
    frames: &'pool mut FramePool<'memory>,
    state: &'state mut Aarch64PageTableState,
}

impl<'pool, 'memory, 'state> Aarch64PageTableBackend<'pool, 'memory, 'state> {
    pub fn new(
        frames: &'pool mut FramePool<'memory>,
        state: &'state mut Aarch64PageTableState,
    ) -> Self {
        Self { frames, state }
    }

    fn table_ptr(physical: u64) -> *mut u64 {
        physical as usize as *mut u64
    }

    fn record_slot(&self, owner: u64, level: usize, physical: u64) -> Option<usize> {
        self.state.tables.iter().position(|record| {
            record.is_some_and(|known| {
                known.owner == owner && known.level == level && known.lease.address == physical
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
}

impl PageTableBackend for Aarch64PageTableBackend<'_, '_, '_> {
    fn allocate_table(&mut self, owner: u64, level: usize) -> Option<u64> {
        if level >= 3 {
            return None;
        }
        let slot = self.state.tables.iter().position(Option::is_none)?;
        let lease = self.frames.alloc_owned(owner)?;
        if !lease.address.is_multiple_of(PAGE_BYTES as u64) || lease.address & !pt::ADDR_MASK != 0 {
            let _ = self.frames.release_lease(owner, lease);
            return None;
        }
        // SAFETY: FramePool returns an exclusive, page-aligned managed frame. The
        // backend owns its lease and the kernel identity map covers managed RAM.
        unsafe {
            core::ptr::write_bytes(Self::table_ptr(lease.address).cast::<u8>(), 0, PAGE_BYTES);
        }
        self.state.tables[slot] = Some(TableRecord {
            owner,
            level,
            lease,
        });
        Some(lease.address)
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
        // A table is reclaimable only after every descriptor has been cleared.
        // SAFETY: the record proves this address is a live table frame owned here.
        if level != 0 {
            let entries = unsafe {
                core::slice::from_raw_parts(Self::table_ptr(physical), ENTRIES_PER_TABLE)
            };
            if entries.iter().any(|entry| *entry != 0) {
                return Err(AddressSpaceError::Backend);
            }
        }
        let record = self.state.tables[slot].ok_or(AddressSpaceError::Backend)?;
        self.frames
            .release_lease(owner, record.lease)
            .map_err(|_| AddressSpaceError::InvalidLease)?;
        self.state.tables[slot] = None;
        Ok(())
    }

    fn read_entry(&self, table: u64, _level: usize, index: usize) -> u64 {
        assert!(index < ENTRIES_PER_TABLE);
        // SAFETY: the address-space engine obtains table addresses only from valid
        // backend descriptors; callers serialize table lifetime and mutation.
        unsafe { core::ptr::read_volatile(Self::table_ptr(table).add(index)) }
    }

    fn write_entry(&mut self, table: u64, _level: usize, index: usize, value: u64) {
        assert!(index < ENTRIES_PER_TABLE);
        // SAFETY: the address-space engine owns this table and serializes writes.
        unsafe { core::ptr::write_volatile(Self::table_ptr(table).add(index), value) };
    }

    fn entry_kind(&self, descriptor: u64, level: usize) -> EntryKind {
        match descriptor & 0b11 {
            0 => EntryKind::Empty,
            0b11 if level < 2 => EntryKind::Table,
            0b11 => EntryKind::Leaf,
            0b01 => EntryKind::Leaf, // Valid block descriptor; not descended by this engine.
            _ => EntryKind::Invalid,
        }
    }

    fn table_address(&self, descriptor: u64, level: usize) -> Option<u64> {
        (self.entry_kind(descriptor, level) == EntryKind::Table)
            .then_some(descriptor & pt::ADDR_MASK)
    }

    fn table_descriptor(&self, physical: u64, level: usize) -> Result<u64, AddressSpaceError> {
        if level >= 2
            || !physical.is_multiple_of(PAGE_BYTES as u64)
            || physical & !pt::ADDR_MASK != 0
        {
            return Err(AddressSpaceError::AddressOutOfRange);
        }
        Ok(pt::table_desc(physical))
    }

    fn leaf_descriptor(
        &self,
        physical: u64,
        permissions: Permissions,
    ) -> Result<u64, AddressSpaceError> {
        if !physical.is_multiple_of(PAGE_BYTES as u64) {
            return Err(AddressSpaceError::Unaligned);
        }
        if physical & !pt::ADDR_MASK != 0 {
            return Err(AddressSpaceError::AddressOutOfRange);
        }
        Ok(pt::page_desc(physical, Self::kind(permissions)))
    }

    fn leaf_address(&self, descriptor: u64) -> Option<u64> {
        (descriptor & 0b11 == pt::PAGE_DESC).then_some(descriptor & pt::ADDR_MASK)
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
        let operand = (virtual_address >> 12) & 0x0000_ffff_ffff;
        // SAFETY: this is the architecturally required local/shareable EL1 stage-1
        // invalidation sequence for a 4-KiB translation, under page-table lock.
        unsafe {
            core::arch::asm!(
                "dsb ishst",
                "tlbi vae1is, {va}",
                "dsb ish",
                "isb",
                va = in(reg) operand,
                options(nostack)
            );
        }
    }
}
