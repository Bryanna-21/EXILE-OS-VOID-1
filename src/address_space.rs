//! Dynamically allocated, ownership-aware address spaces.
//!
//! The page-table engine is architecture-neutral; a backend supplies the real
//! descriptor format, managed table-frame allocation, lease operations and TLB
//! invalidation. AArch64 uses three levels (shifts 30/21/12); ARMv7-A uses
//! a 16-KiB first-level root and 4-KiB second-level tables (shifts 20/12).
//! No table is published until its backing frame has been allocated and zeroed.

use crate::frame_pool::FrameLease;
use core::mem::MaybeUninit;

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
    fn release_table(
        &mut self,
        owner: u64,
        level: usize,
        physical: u64,
    ) -> Result<(), AddressSpaceError>;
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
    fn release_lease(&mut self, owner: u64, lease: FrameLease) -> Result<(), AddressSpaceError>;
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
    address_bits: u8,
    mappings: [Option<Mapping>; MAX_ADDRESS_SPACE_MAPPINGS],
    mapping_count: usize,
    live: bool,
}

impl AddressSpace {
    /// Convenience constructor for host tests and callers with a sufficiently large stack.
    /// Kernel runtime code should use `create_in_place` with heap-backed metadata.
    pub fn create<B: PageTableBackend>(
        backend: &mut B,
        id: u64,
        shifts: &[u8],
        entries: &[usize],
    ) -> Result<Self, AddressSpaceError> {
        let mut storage = MaybeUninit::<Self>::uninit();
        Self::create_in_place(&mut storage, backend, id, shifts, entries)?;
        // SAFETY: create_in_place initializes every field before returning Ok.
        Ok(unsafe { storage.assume_init() })
    }

    /// Initialize address-space metadata directly in caller-provided storage.
    ///
    /// This avoids constructing the large 512-entry mapping array as a temporary
    /// on small kernel stacks.
    pub fn create_in_place<B: PageTableBackend>(
        storage: &mut MaybeUninit<Self>,
        backend: &mut B,
        id: u64,
        shifts: &[u8],
        entries: &[usize],
    ) -> Result<(), AddressSpaceError> {
        if id == 0
            || shifts.is_empty()
            || shifts.len() > MAX_PAGE_TABLE_LEVELS
            || shifts.len() != entries.len()
            || shifts[shifts.len() - 1] != 12
            || entries
                .iter()
                .any(|&count| count == 0 || !count.is_power_of_two())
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
        let address_bits = shifts[0] + entries[0].trailing_zeros() as u8;
        if address_bits >= 64 {
            return Err(AddressSpaceError::InvalidGeometry);
        }
        let root = backend
            .allocate_table(id, 0)
            .ok_or(AddressSpaceError::TableExhausted)?;
        let destination = storage.as_mut_ptr();
        // SAFETY: storage is exclusively borrowed MaybeUninit<Self>; every field is
        // initialized below before the caller may assume the value is initialized.
        unsafe {
            core::ptr::addr_of_mut!((*destination).id).write(id);
            core::ptr::addr_of_mut!((*destination).root).write(root);
            core::ptr::addr_of_mut!((*destination).shifts).write(saved_shifts);
            core::ptr::addr_of_mut!((*destination).entries).write(saved_entries);
            core::ptr::addr_of_mut!((*destination).levels).write(shifts.len());
            core::ptr::addr_of_mut!((*destination).address_bits).write(address_bits);
            let mappings =
                core::ptr::addr_of_mut!((*destination).mappings).cast::<Option<Mapping>>();
            for index in 0..MAX_ADDRESS_SPACE_MAPPINGS {
                mappings.add(index).write(None);
            }
            core::ptr::addr_of_mut!((*destination).mapping_count).write(0);
            core::ptr::addr_of_mut!((*destination).live).write(true);
        }
        Ok(())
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

    /// Return the owner-bound frame lease recorded for an exact mapped page.
    /// The caller must keep the owning address space alive while using the lease.
    pub fn mapping_lease(&self, virtual_address: u64) -> Option<FrameLease> {
        self.mapping_slot(virtual_address)
            .and_then(|slot| self.mappings[slot].map(|mapping| mapping.lease))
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
        (0..self.entries[level]).all(|index| backend.read_entry(table, level, index) == 0)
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
        if virtual_address >> self.address_bits != 0 {
            return Err(AddressSpaceError::AddressOutOfRange);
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
        let slot = self
            .mappings
            .iter()
            .position(Option::is_none)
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
    /// Atomically map a contiguous virtual range. Leases for pages installed before
    /// a failure are released during rollback; leases after the failing page remain
    /// with the caller. The supplied slice must contain exactly one lease per page.
    pub fn map_range<B: PageTableBackend>(
        &mut self,
        backend: &mut B,
        virtual_start: u64,
        length: u64,
        leases: &[FrameLease],
        permissions: Permissions,
    ) -> Result<(), AddressSpaceError> {
        if length == 0
            || !virtual_start.is_multiple_of(4096)
            || !length.is_multiple_of(4096)
            || virtual_start.checked_add(length).is_none()
            || length / 4096 != leases.len() as u64
        {
            return Err(AddressSpaceError::InvalidRange);
        }
        for (index, &lease) in leases.iter().enumerate() {
            let offset = (index as u64)
                .checked_mul(4096)
                .ok_or(AddressSpaceError::InvalidRange)?;
            let address = virtual_start
                .checked_add(offset)
                .ok_or(AddressSpaceError::InvalidRange)?;
            if let Err(error) = self.map_page(backend, address, lease, permissions) {
                for rollback in (0..index).rev() {
                    let rollback_address = virtual_start + rollback as u64 * 4096;
                    if self.unmap_page(backend, rollback_address).is_err() {
                        return Err(AddressSpaceError::Backend);
                    }
                }
                return Err(error);
            }
        }
        Ok(())
    }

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
            table = backend
                .table_address(descriptor, level)
                .ok_or(AddressSpaceError::InvalidDescriptor)?;
        }
        let leaf_level = self.levels - 1;
        let descriptor =
            backend.read_entry(table, leaf_level, self.index(leaf_level, virtual_address));
        let physical = backend
            .leaf_address(descriptor)
            .ok_or(AddressSpaceError::NotMapped)?;
        Ok(physical | (virtual_address & 0xfff))
    }

    pub fn protect_page<B: PageTableBackend>(
        &mut self,
        backend: &mut B,
        virtual_address: u64,
        permissions: Permissions,
    ) -> Result<(), AddressSpaceError> {
        let slot = self
            .mapping_slot(virtual_address)
            .ok_or(AddressSpaceError::NotMapped)?;
        let mapping = self.mappings[slot].ok_or(AddressSpaceError::NotMapped)?;
        let mut table = self.root;
        for level in 0..self.levels - 1 {
            let descriptor = backend.read_entry(table, level, self.index(level, virtual_address));
            if backend.entry_kind(descriptor, level) != EntryKind::Table {
                return Err(AddressSpaceError::InvalidDescriptor);
            }
            table = backend
                .table_address(descriptor, level)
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
        let slot = self
            .mapping_slot(virtual_address)
            .ok_or(AddressSpaceError::NotMapped)?;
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
            tables[level + 1] = backend
                .table_address(descriptor, level)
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
        if let Err(error) = backend.release_lease(self.id, mapping.lease) {
            // Restore the still-owned mapping if lease release did not succeed.
            backend.write_entry(tables[leaf_level], leaf_level, indexes[leaf_level], leaf);
            backend.invalidate(virtual_address);
            return Err(error);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    const TABLES: usize = 12;
    const MAX_ENTRIES: usize = 4096;

    struct FakeBackend {
        tables: [[u64; MAX_ENTRIES]; TABLES],
        used: [bool; TABLES],
        leases: [Option<(FrameLease, u64)>; MAX_ADDRESS_SPACE_MAPPINGS + 1],
        invalidations: usize,
        table_limit: usize,
    }

    impl FakeBackend {
        fn new(table_limit: usize) -> Self {
            Self {
                tables: [[0; MAX_ENTRIES]; TABLES],
                used: [false; TABLES],
                leases: [None; MAX_ADDRESS_SPACE_MAPPINGS + 1],
                invalidations: 0,
                table_limit,
            }
        }

        fn add_lease(&mut self, owner: u64, address: u64, token: u64) -> FrameLease {
            let lease = FrameLease { token, address };
            let slot = self.leases.iter().position(Option::is_none).unwrap();
            self.leases[slot] = Some((lease, owner));
            lease
        }

        fn table_index(table: u64) -> usize {
            (table / 0x1000) as usize - 1
        }
    }

    impl PageTableBackend for FakeBackend {
        fn allocate_table(&mut self, _owner: u64, _level: usize) -> Option<u64> {
            let used = self.used.iter().filter(|&&value| value).count();
            if used >= self.table_limit {
                return None;
            }
            let slot = self.used.iter().position(|&value| !value)?;
            self.used[slot] = true;
            self.tables[slot].fill(0);
            Some((slot as u64 + 1) * 0x1000)
        }

        fn release_table(
            &mut self,
            _owner: u64,
            _level: usize,
            physical: u64,
        ) -> Result<(), AddressSpaceError> {
            let slot = Self::table_index(physical);
            if slot >= TABLES || !self.used[slot] || self.tables[slot].iter().any(|&v| v != 0) {
                return Err(AddressSpaceError::Backend);
            }
            self.used[slot] = false;
            Ok(())
        }

        fn read_entry(&self, table: u64, _level: usize, index: usize) -> u64 {
            self.tables[Self::table_index(table)][index]
        }

        fn write_entry(&mut self, table: u64, _level: usize, index: usize, value: u64) {
            self.tables[Self::table_index(table)][index] = value;
        }

        fn entry_kind(&self, descriptor: u64, _level: usize) -> EntryKind {
            match descriptor & 3 {
                0 => EntryKind::Empty,
                1 => EntryKind::Table,
                3 => EntryKind::Leaf,
                _ => EntryKind::Invalid,
            }
        }

        fn table_address(&self, descriptor: u64, _level: usize) -> Option<u64> {
            (descriptor & 3 == 1).then_some(descriptor & !0xfff)
        }

        fn table_descriptor(&self, physical: u64, _level: usize) -> Result<u64, AddressSpaceError> {
            if !physical.is_multiple_of(0x1000) {
                return Err(AddressSpaceError::AddressOutOfRange);
            }
            Ok(physical | 1)
        }

        fn leaf_descriptor(
            &self,
            physical: u64,
            _permissions: Permissions,
        ) -> Result<u64, AddressSpaceError> {
            if !physical.is_multiple_of(0x1000) {
                return Err(AddressSpaceError::Unaligned);
            }
            Ok(physical | 3)
        }

        fn leaf_address(&self, descriptor: u64) -> Option<u64> {
            (descriptor & 3 == 3).then_some(descriptor & !0xfff)
        }

        fn validate_lease(&self, owner: u64, lease: FrameLease) -> bool {
            self.leases
                .iter()
                .flatten()
                .any(|(known, holder)| *known == lease && *holder == owner)
        }

        fn clone_lease(
            &mut self,
            source_owner: u64,
            target_owner: u64,
            lease: FrameLease,
        ) -> Result<FrameLease, AddressSpaceError> {
            if !self.validate_lease(source_owner, lease) {
                return Err(AddressSpaceError::Ownership);
            }
            let clone = FrameLease {
                token: lease.token + 1000,
                address: lease.address,
            };
            let slot = self
                .leases
                .iter()
                .position(Option::is_none)
                .ok_or(AddressSpaceError::TableExhausted)?;
            self.leases[slot] = Some((clone, target_owner));
            Ok(clone)
        }

        fn release_lease(
            &mut self,
            owner: u64,
            lease: FrameLease,
        ) -> Result<(), AddressSpaceError> {
            let slot = self
                .leases
                .iter()
                .position(|entry| {
                    entry.is_some_and(|(known, holder)| known == lease && holder == owner)
                })
                .ok_or(AddressSpaceError::InvalidLease)?;
            self.leases[slot] = None;
            Ok(())
        }

        fn invalidate(&mut self, _virtual_address: u64) {
            self.invalidations += 1;
        }
    }

    const USER_RW: Permissions = Permissions {
        user: true,
        writable: true,
        executable: false,
        device: false,
    };

    #[test]
    fn maps_walks_protects_and_reclaims_empty_hierarchy() {
        let mut backend = FakeBackend::new(TABLES);
        let mut space =
            AddressSpace::create(&mut backend, 7, &[30, 21, 12], &[512, 512, 512]).unwrap();
        let lease = backend.add_lease(7, 0x8000, 1);
        space
            .map_page(&mut backend, 0x4000_1000, lease, USER_RW)
            .unwrap();
        assert_eq!(space.translate(&backend, 0x4000_1abc), Ok(0x8abc));
        assert_eq!(space.mapping_count(), 1);
        space
            .protect_page(
                &mut backend,
                0x4000_1000,
                Permissions {
                    writable: false,
                    ..USER_RW
                },
            )
            .unwrap();
        space.unmap_page(&mut backend, 0x4000_1000).unwrap();
        assert_eq!(
            space.translate(&backend, 0x4000_1000),
            Err(AddressSpaceError::NotMapped)
        );
        assert_eq!(backend.used.iter().filter(|&&v| v).count(), 1);
        assert!(backend.invalidations >= 3);
        space.destroy(&mut backend).unwrap();
        assert_eq!(backend.used.iter().filter(|&&v| v).count(), 0);
    }

    #[test]
    fn shared_mapping_clones_and_releases_only_target_lease() {
        let mut backend = FakeBackend::new(TABLES);
        let source = backend.add_lease(11, 0x9000, 2);
        let mut target = AddressSpace::create(&mut backend, 22, &[20, 12], &[4096, 256]).unwrap();
        target
            .map_shared_page(&mut backend, 11, source, 0x2000, USER_RW)
            .unwrap();
        assert_eq!(target.translate(&backend, 0x2fff), Ok(0x9fff));
        assert!(backend.validate_lease(11, source));
        target.unmap_page(&mut backend, 0x2000).unwrap();
        assert!(backend.validate_lease(11, source));
        target.destroy(&mut backend).unwrap();
    }

    #[test]
    fn table_exhaustion_rolls_back_unpublished_path() {
        let mut backend = FakeBackend::new(2);
        let mut space =
            AddressSpace::create(&mut backend, 5, &[30, 21, 12], &[512, 512, 512]).unwrap();
        let lease = backend.add_lease(5, 0xa000, 3);
        assert_eq!(
            space.map_page(&mut backend, 0x4000_0000, lease, USER_RW),
            Err(AddressSpaceError::TableExhausted)
        );
        assert_eq!(space.mapping_count(), 0);
        assert_eq!(backend.used.iter().filter(|&&v| v).count(), 1);
        assert_eq!(backend.read_entry(space.root_physical(), 0, 1), 0);
        assert!(backend.validate_lease(5, lease));
        space.destroy(&mut backend).unwrap();
    }

    #[test]
    fn mapping_metadata_capacity_exhaustion_is_bounded_and_recoverable() {
        const OWNER: u64 = 77;
        let mut backend = FakeBackend::new(TABLES);
        let mut space =
            AddressSpace::create(&mut backend, OWNER, &[30, 21, 12], &[512, 512, 512]).unwrap();
        let mut leases = Vec::with_capacity(MAX_ADDRESS_SPACE_MAPPINGS + 1);
        for index in 0..=MAX_ADDRESS_SPACE_MAPPINGS {
            leases.push(backend.add_lease(
                OWNER,
                0x10000 + index as u64 * 0x1000,
                index as u64 + 1,
            ));
        }
        for (index, lease) in leases.iter().take(MAX_ADDRESS_SPACE_MAPPINGS).enumerate() {
            space
                .map_page(
                    &mut backend,
                    0x4000_0000 + index as u64 * 0x1000,
                    *lease,
                    USER_RW,
                )
                .unwrap();
        }
        assert_eq!(space.mapping_count(), MAX_ADDRESS_SPACE_MAPPINGS);
        assert_eq!(
            space.map_page(
                &mut backend,
                0x4000_0000 + MAX_ADDRESS_SPACE_MAPPINGS as u64 * 0x1000,
                leases[MAX_ADDRESS_SPACE_MAPPINGS],
                USER_RW,
            ),
            Err(AddressSpaceError::MappingCapacity)
        );
        assert!(backend.validate_lease(OWNER, leases[MAX_ADDRESS_SPACE_MAPPINGS]));

        space.destroy(&mut backend).unwrap();
        for lease in leases.iter().take(MAX_ADDRESS_SPACE_MAPPINGS) {
            assert!(!backend.validate_lease(OWNER, *lease));
        }
        backend
            .release_lease(OWNER, leases[MAX_ADDRESS_SPACE_MAPPINGS])
            .unwrap();
        assert!(backend.leases.iter().all(Option::is_none));
        assert!(backend.used.iter().all(|used| !used));
    }

    #[test]
    fn rejects_duplicate_mapping_and_stale_owner_lease() {
        let mut backend = FakeBackend::new(TABLES);
        let mut space = AddressSpace::create(&mut backend, 8, &[20, 12], &[4096, 256]).unwrap();
        let lease = backend.add_lease(9, 0xb000, 4);
        assert_eq!(
            space.map_page(&mut backend, 0x1000, lease, USER_RW),
            Err(AddressSpaceError::InvalidLease)
        );
        let own = backend.add_lease(8, 0xc000, 5);
        space.map_page(&mut backend, 0x1000, own, USER_RW).unwrap();
        let duplicate = backend.add_lease(8, 0xd000, 6);
        assert_eq!(
            space.map_page(&mut backend, 0x1000, duplicate, USER_RW),
            Err(AddressSpaceError::AlreadyMapped)
        );
        space.destroy(&mut backend).unwrap();
        assert!(backend.validate_lease(8, duplicate));
    }

    #[test]
    fn maps_ranges_and_rolls_back_partial_collisions() {
        let mut backend = FakeBackend::new(TABLES);
        let mut space =
            AddressSpace::create(&mut backend, 31, &[30, 21, 12], &[512, 512, 512]).unwrap();
        let first = backend.add_lease(31, 0x10000, 31);
        let second = backend.add_lease(31, 0x11000, 32);
        space
            .map_range(&mut backend, 0x4000_1000, 8192, &[first, second], USER_RW)
            .unwrap();
        assert_eq!(space.mapping_count(), 2);
        assert_eq!(space.translate(&backend, 0x4000_1fff), Ok(0x10fff));
        assert_eq!(space.translate(&backend, 0x4000_2000), Ok(0x11000));
        space.destroy(&mut backend).unwrap();

        let mut backend = FakeBackend::new(TABLES);
        let mut space =
            AddressSpace::create(&mut backend, 32, &[30, 21, 12], &[512, 512, 512]).unwrap();
        let existing = backend.add_lease(32, 0x12000, 33);
        space
            .map_page(&mut backend, 0x4000_2000, existing, USER_RW)
            .unwrap();
        let first = backend.add_lease(32, 0x13000, 34);
        let colliding = backend.add_lease(32, 0x14000, 35);
        assert_eq!(
            space.map_range(
                &mut backend,
                0x4000_1000,
                8192,
                &[first, colliding],
                USER_RW
            ),
            Err(AddressSpaceError::AlreadyMapped)
        );
        assert_eq!(space.mapping_count(), 1);
        assert_eq!(
            space.translate(&backend, 0x4000_1000),
            Err(AddressSpaceError::NotMapped)
        );
        assert_eq!(space.translate(&backend, 0x4000_2000), Ok(0x12000));
        assert!(!backend.validate_lease(32, first));
        assert!(backend.validate_lease(32, colliding));
        space.destroy(&mut backend).unwrap();
    }
}
