//! Dynamically allocated, ownership-aware address spaces.
//!
//! The page-table engine is architecture-neutral; a backend supplies the real
//! descriptor format, managed table-frame allocation, lease operations and TLB
//! invalidation. AArch64 uses three levels (shifts 30/21/12); ARMv7-A uses
//! a 16-KiB first-level root and 4-KiB second-level tables (shifts 20/12).
//! No table is published until its backing frame has been allocated and zeroed.

use crate::frame_pool::FrameLease;

pub const MAX_ADDRESS_SPACE_MAPPINGS: usize = 512;
pub const MAX_PAGE_TABLE_LEVELS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permissions {
    pub user: bool,
    pub writable: bool,
    pub executable: bool,
    pub device: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressSpaceError {
    InvalidGeometry,
    InvalidRange,
    Unaligned,
    AddressOutOfRange,
    AlreadyMapped,
    NotMapped,
    MappingCapacity,
    TableExhausted,
    InvalidDescriptor,
    InvalidLease,
    Ownership,
    Backend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Empty,
    Table,
    Leaf,
    Invalid,
}

/// Backend contract for real architecture page tables and managed frame leases.
///
/// `allocate_table` must return a zeroed, page-aligned table frame. For ARMv7-A
/// level zero, the allocation must satisfy the architecture's 16-KiB root
/// alignment and size requirement. `release_table` may only be called after
/// the parent descriptor has been cleared and the table is unreachable.
pub trait PageTableBackend {
    fn allocate_table(&mut self, owner: u64, level: usize) -> Option<u64>;
    fn release_table(&mut self, owner: u64, level: usize, physical: u64)
        -> Result<(), AddressSpaceError>;
    fn read_entry(&self, table: u64, level: usize, index: usize) -> u64;
    fn write_entry(&mut self, table: u64, level: usize, index: usize, value: u64);
    fn entry_kind(&self, descriptor: u64, level: usize) -> EntryKind;
    fn table_address(&self, descriptor: u64, level: usize) -> Option<u64>;
    fn table_descriptor(&self, physical: u64, level: usize) -> Result<u64, AddressSpaceError>;
    fn leaf_descriptor(
        &self,
        physical: u64,
        permissions: Permissions,
    ) -> Result<u64, AddressSpaceError>;
    fn leaf_address(&self, descriptor: u64) -> Option<u64>;
    fn validate_lease(&self, owner: u64, lease: FrameLease) -> bool;
    fn clone_lease(
        &mut self,
        source_owner: u64,
        target_owner: u64,
        lease: FrameLease,
    ) -> Result<FrameLease, AddressSpaceError>;
    fn release_lease(
        &mut self,
        owner: u64,
        lease: FrameLease,
    ) -> Result<(), AddressSpaceError>;
    fn invalidate(&mut self, virtual_address: u64);
}

#[derive(Clone, Copy)]
struct Mapping {
    virtual_address: u64,
    physical_address: u64,
    lease: FrameLease,
}

#[derive(Clone, Copy)]
struct CreatedTable {
    parent: u64,
    parent_level: usize,
    parent_index: usize,
    child: u64,
}

/// An address space owns its root, every table reachable from that root, and
/// one frame lease for every installed leaf mapping.
pub struct AddressSpace {
    id: u64,
    root: u64,
    shifts: [u8; MAX_PAGE_TABLE_LEVELS],
    entries: [usize; MAX_PAGE_TABLE_LEVELS],
    levels: usize,
    mappings: [Option<Mapping>; MAX_ADDRESS_SPACE_MAPPINGS],
    mapping_count: usize,
    live: bool,
}

impl AddressSpace {
    pub fn create<B: PageTableBackend>(
        backend: &mut B,
        id: u64,
        shifts: &[u8],
        entries: &[usize],
    ) -> Result<Self, AddressSpaceError> {
        if id == 0
            || shifts.is_empty()
            || shifts.len() > MAX_PAGE_TABLE_LEVELS
            || shifts.len() != entries.len()
            || shifts[shifts.len() - 1] != 12
            || entries.iter().any(|&count| count == 0 || !count.is_power_of_two())
        {
            return Err(AddressSpaceError::InvalidGeometry);
        }
        for pair in shifts.windows(2) {
            if pair[0] <= pair[1] {
                return Err(AddressSpaceError::InvalidGeometry);
            }
        }
        let mut saved_shifts = [0; MAX_PAGE_TABLE_LEVELS];
        let mut saved_entries = [0; MAX_PAGE_TABLE_LEVELS];
        saved_shifts[..shifts.len()].copy_from_slice(shifts);
        saved_entries[..entries.len()].copy_from_slice(entries);
        let root = backend
            .allocate_table(id, 0)
            .ok_or(AddressSpaceError::TableExhausted)?;
        Ok(Self {
            id,
            root,
            shifts: saved_shifts,
            entries: saved_entries,
            levels: shifts.len(),
            mappings: [None; MAX_ADDRESS_SPACE_MAPPINGS],
            mapping_count: 0,
            live: true,
        })
    }

    pub const fn id(&self) -> u64 {
        self.id
    }

    pub const fn root_physical(&self) -> u64 {
        self.root
    }

    pub const fn mapping_count(&self) -> usize {
        self.mapping_count
    }

    fn index(&self, level: usize, address: u64) -> usize {
        let bits = self.entries[level].trailing_zeros();
        ((address >> self.shifts[level]) & ((1u64 << bits) - 1)) as usize
    }

    fn mapping_slot(&self, virtual_address: u64) -> Option<usize> {
        self.mappings
            .iter()
            .position(|mapping| mapping.is_some_and(|m| m.virtual_address == virtual_address))
    }

    fn table_empty<B: PageTableBackend>(&self, backend: &B, table: u64, level: usize) -> bool {
        (0..self.entries[level]).all(|index| {
            backend.read_entry(table, level, index) == 0
        })
    }

    fn rollback_created<B: PageTableBackend>(
        &self,
        backend: &mut B,
        created: &[Option<CreatedTable>; MAX_PAGE_TABLE_LEVELS],
    ) {
        for item in created.iter().rev().flatten() {
            backend.write_entry(item.parent, item.parent_level, item.parent_index, 0);
            let _ = backend.release_table(self.id, item.parent_level + 1, item.child);
        }
    }

    /// Install a mapping and transfer the supplied lease into this address space.
    pub fn map_page<B: PageTableBackend>(
        &mut self,
        backend: &mut B,
        virtual_address: u64,
        lease: FrameLease,
        permissions: Permissions,
    ) -> Result<(), AddressSpaceError> {
        if !self.live {
            return Err(AddressSpaceError::Backend);
        }
        if !virtual_address.is_multiple_of(4096) || !lease.address.is_multiple_of(4096) {
            return Err(AddressSpaceError::Unaligned);
        }
        if self.mapping_count == MAX_ADDRESS_SPACE_MAPPINGS {
            return Err(AddressSpaceError::MappingCapacity);
        }
        if self.mapping_slot(virtual_address).is_some() {
            return Err(AddressSpaceError::AlreadyMapped);
        }
        if !backend.validate_lease(self.id, lease) {
            return Err(AddressSpaceError::InvalidLease);
        }

        let leaf_descriptor = backend.leaf_descriptor(lease.address, permissions)?;
        let mut created = [None; MAX_PAGE_TABLE_LEVELS];
        let mut created_count = 0usize;
        let mut table = self.root;

        for level in 0..self.levels - 1 {
            let index = self.index(level, virtual_address);
            let descriptor = backend.read_entry(table, level, index);
            match backend.entry_kind(descriptor, level) {
                EntryKind::Table => {
                    table = backend
                        .table_address(descriptor, level)
                        .ok_or(AddressSpaceError::InvalidDescriptor)?;
                }
                EntryKind::Empty => {
                    let child = match backend.allocate_table(self.id, level + 1) {
                        Some(child) => child,
                        None => {
                            self.rollback_created(backend, &created);
                            return Err(AddressSpaceError::TableExhausted);
                        }
                    };
                    let parent_descriptor = match backend.table_descriptor(child, level) {
                        Ok(value) => value,
                        Err(error) => {
                            let _ = backend.release_table(self.id, level + 1, child);
                            self.rollback_created(backend, &created);
                            return Err(error);
                        }
                    };
                    // Allocation returns a fully initialized table. Publish only now.
                    backend.write_entry(table, level, index, parent_descriptor);
                    created[created_count] = Some(CreatedTable {
                        parent: table,
                        parent_level: level,
                        parent_index: index,
                        child,
                    });
                    created_count += 1;
                    table = child;
                }
                EntryKind::Leaf | EntryKind::Invalid => {
                    self.rollback_created(backend, &created);
                    return Err(AddressSpaceError::InvalidDescriptor);
                }
            }
        }

        let leaf_level = self.levels - 1;
        let leaf_index = self.index(leaf_level, virtual_address);
        if backend.read_entry(table, leaf_level, leaf_index) != 0 {
            self.rollback_created(backend, &created);
            return Err(AddressSpaceError::AlreadyMapped);
        }
        backend.write_entry(table, leaf_level, leaf_index, leaf_descriptor);
        backend.invalidate(virtual_address);
        let slot = self.mappings.iter().position(Option::is_none)
            .ok_or(AddressSpaceError::MappingCapacity)?;
        self.mappings[slot] = Some(Mapping {
            virtual_address,
            physical_address: lease.address,
            lease,
        });
        self.mapping_count += 1;
        Ok(())
    }

    /// Share a frame by cloning a genuine source-owner lease before mapping it.
    /// The cloned lease is released automatically if any part of mapping fails.
    pub fn map_shared_page<B: PageTableBackend>(
        &mut self,
        backend: &mut B,
        source_owner: u64,
        source_lease: FrameLease,
        virtual_address: u64,
        permissions: Permissions,
    ) -> Result<(), AddressSpaceError> {
        let shared = backend.clone_lease(source_owner, self.id, source_lease)?;
        if let Err(error) = self.map_page(backend, virtual_address, shared, permissions) {
            let _ = backend.release_lease(self.id, shared);
            return Err(error);
        }
        Ok(())
    }

    pub fn translate<B: PageTableBackend>(
        &self,
        backend: &B,
        virtual_address: u64,
    ) -> Result<u64, AddressSpaceError> {
        if !self.live {
            return Err(AddressSpaceError::Backend);
        }
        let mut table = self.root;
        for level in 0..self.levels - 1 {
            let index = self.index(level, virtual_address);
            let descriptor = backend.read_entry(table, level, index);
            if backend.entry_kind(descriptor, level) != EntryKind::Table {
                return Err(AddressSpaceError::NotMapped);
            }
            table = backend.table_address(descriptor, level)
                .ok_or(AddressSpaceError::InvalidDescriptor)?;
        }
        let leaf_level = self.levels - 1;
        let descriptor = backend.read_entry(table, leaf_level, self.index(leaf_level, virtual_address));
        let physical = backend.leaf_address(descriptor).ok_or(AddressSpaceError::NotMapped)?;
        Ok(physical | (virtual_address & 0xfff))
    }

    pub fn protect_page<B: PageTableBackend>(
        &mut self,
        backend: &mut B,
        virtual_address: u64,
        permissions: Permissions,
    ) -> Result<(), AddressSpaceError> {
        let slot = self.mapping_slot(virtual_address).ok_or(AddressSpaceError::NotMapped)?;
        let mapping = self.mappings[slot].ok_or(AddressSpaceError::NotMapped)?;
        let mut table = self.root;
        for level in 0..self.levels - 1 {
            let descriptor = backend.read_entry(table, level, self.index(level, virtual_address));
            if backend.entry_kind(descriptor, level) != EntryKind::Table {
                return Err(AddressSpaceError::InvalidDescriptor);
            }
            table = backend.table_address(descriptor, level)
                .ok_or(AddressSpaceError::InvalidDescriptor)?;
        }
        let leaf_level = self.levels - 1;
        let index = self.index(leaf_level, virtual_address);
        let descriptor = backend.leaf_descriptor(mapping.physical_address, permissions)?;
        backend.write_entry(table, leaf_level, index, descriptor);
        backend.invalidate(virtual_address);
        Ok(())
    }

    pub fn unmap_page<B: PageTableBackend>(
        &mut self,
        backend: &mut B,
        virtual_address: u64,
    ) -> Result<(), AddressSpaceError> {
        let slot = self.mapping_slot(virtual_address).ok_or(AddressSpaceError::NotMapped)?;
        let mapping = self.mappings[slot].ok_or(AddressSpaceError::NotMapped)?;
        let mut tables = [0u64; MAX_PAGE_TABLE_LEVELS];
        let mut indexes = [0usize; MAX_PAGE_TABLE_LEVELS];
        tables[0] = self.root;
        for level in 0..self.levels - 1 {
            indexes[level] = self.index(level, virtual_address);
            let descriptor = backend.read_entry(tables[level], level, indexes[level]);
            if backend.entry_kind(descriptor, level) != EntryKind::Table {
                return Err(AddressSpaceError::InvalidDescriptor);
            }
            tables[level + 1] = backend.table_address(descriptor, level)
                .ok_or(AddressSpaceError::InvalidDescriptor)?;
        }
        let leaf_level = self.levels - 1;
        indexes[leaf_level] = self.index(leaf_level, virtual_address);
        let leaf = backend.read_entry(tables[leaf_level], leaf_level, indexes[leaf_level]);
        if backend.leaf_address(leaf) != Some(mapping.physical_address) {
            return Err(AddressSpaceError::InvalidDescriptor);
        }
        backend.write_entry(tables[leaf_level], leaf_level, indexes[leaf_level], 0);
        backend.invalidate(virtual_address);
        backend.release_lease(self.id, mapping.lease)?;
        self.mappings[slot] = None;
        self.mapping_count -= 1;

        // Unlink and reclaim empty intermediate tables from the bottom upward.
        for level in (1..self.levels).rev() {
            let child = tables[level];
            if !self.table_empty(backend, child, level) {
                break;
            }
            backend.write_entry(tables[level - 1], level - 1, indexes[level - 1], 0);
            backend.invalidate(virtual_address);
            backend.release_table(self.id, level, child)?;
        }
        Ok(())
    }

    /// Destroy the address space. Every mapping lease is released before the
    /// root is reclaimed; the caller must first stop execution on this root.
    pub fn destroy<B: PageTableBackend>(
        &mut self,
        backend: &mut B,
    ) -> Result<(), AddressSpaceError> {
        if !self.live {
            return Err(AddressSpaceError::Backend);
        }
        for index in 0..self.mappings.len() {
            if let Some(mapping) = self.mappings[index] {
                self.unmap_page(backend, mapping.virtual_address)?;
            }
        }
        backend.release_table(self.id, 0, self.root)?;
        self.root = 0;
        self.live = false;
        Ok(())
    }
}
