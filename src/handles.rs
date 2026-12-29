//! Bounded generational resource handles with explicit rights and ownership.
//! Object storage remains owned by the kernel subsystem; this table grants revocable access.

pub const MAX_HANDLES: usize = 64;
pub type Rights = u16;
pub const RIGHT_READ: Rights = 1 << 0;
pub const RIGHT_WRITE: Rights = 1 << 1;
pub const RIGHT_TRANSFER: Rights = 1 << 2;
pub const RIGHT_CONTROL: Rights = 1 << 3;
pub const RIGHTS_ALL: Rights = RIGHT_READ | RIGHT_WRITE | RIGHT_TRANSFER | RIGHT_CONTROL;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectType {
    Channel,
    Event,
    File,
    Device,
    Process,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleError {
    Full,
    Invalid,
    Stale,
    WrongOwner,
    Unauthorized,
    NotTransferable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub handle: u64,
    pub object_id: u32,
    pub owner_pid: u64,
    pub rights: Rights,
    pub object_type: ObjectType,
}

pub struct HandleTable {
    entries: [Option<Entry>; MAX_HANDLES],
    generations: [u32; MAX_HANDLES],
}

impl Default for HandleTable {
    fn default() -> Self {
        Self::new()
    }
}

impl HandleTable {
    pub const fn new() -> Self {
        Self {
            entries: [None; MAX_HANDLES],
            generations: [1; MAX_HANDLES],
        }
    }

    fn encode(slot: usize, generation: u32) -> u64 {
        ((generation as u64) << 8) | slot as u64
    }

    pub fn insert(
        &mut self,
        owner_pid: u64,
        object_id: u32,
        object_type: ObjectType,
        rights: Rights,
    ) -> Result<u64, HandleError> {
        if owner_pid == 0 || rights == 0 || rights & !RIGHTS_ALL != 0 {
            return Err(HandleError::Invalid);
        }
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(HandleError::Full)?;
        let handle = Self::encode(slot, self.generations[slot]);
        self.entries[slot] = Some(Entry {
            handle,
            object_id,
            owner_pid,
            rights,
            object_type,
        });
        Ok(handle)
    }

    fn find(&self, handle: u64) -> Result<(usize, Entry), HandleError> {
        let slot = (handle & 0xff) as usize;
        if slot >= MAX_HANDLES {
            return Err(HandleError::Invalid);
        }
        let entry = self.entries[slot].ok_or(HandleError::Stale)?;
        if entry.handle != handle || (handle >> 8) as u32 != self.generations[slot] {
            return Err(HandleError::Stale);
        }
        Ok((slot, entry))
    }

    pub fn authorize(
        &self,
        owner_pid: u64,
        handle: u64,
        required: Rights,
    ) -> Result<Entry, HandleError> {
        let (_, entry) = self.find(handle)?;
        if entry.owner_pid != owner_pid {
            return Err(HandleError::WrongOwner);
        }
        if entry.rights & required != required {
            return Err(HandleError::Unauthorized);
        }
        Ok(entry)
    }

    /// Authorize access to a kernel object without exposing its internal object ID
    /// as a user-controlled authority token. A matching capability must belong to
    /// the caller and contain every requested right.
    pub fn authorize_object(
        &self,
        owner_pid: u64,
        object_id: u32,
        object_type: ObjectType,
        required: Rights,
    ) -> Result<Entry, HandleError> {
        if owner_pid == 0 || required == 0 || required & !RIGHTS_ALL != 0 {
            return Err(HandleError::Invalid);
        }
        let mut matching_object = false;
        for entry in self.entries.iter().flatten() {
            if entry.object_id != object_id || entry.object_type != object_type {
                continue;
            }
            matching_object = true;
            if entry.owner_pid == owner_pid && entry.rights & required == required {
                return Ok(*entry);
            }
        }
        if matching_object {
            Err(HandleError::Unauthorized)
        } else {
            Err(HandleError::Stale)
        }
    }

    /// Look up one exact capability after checking its owner.
    pub fn lookup(&self, owner_pid: u64, handle: u64) -> Result<Entry, HandleError> {
        if owner_pid == 0 {
            return Err(HandleError::Invalid);
        }
        let (_, entry) = self.find(handle)?;
        if entry.owner_pid != owner_pid {
            return Err(HandleError::WrongOwner);
        }
        Ok(entry)
    }

    /// Return the next capability owned by a process at or after a slot cursor.
    ///
    /// The cursor is a table slot, not a handle or object identifier. Callers
    /// must treat returned handles as opaque generation-tagged values.
    pub fn owned_from(&self, owner_pid: u64, cursor: usize) -> Option<(usize, Entry)> {
        if owner_pid == 0 || cursor >= MAX_HANDLES {
            return None;
        }
        (cursor..MAX_HANDLES).find_map(|slot| {
            self.entries[slot]
                .filter(|entry| entry.owner_pid == owner_pid)
                .map(|entry| (slot, entry))
        })
    }

    /// Revoke all grants for one object from one process, invalidating old handles.
    pub fn revoke_object(
        &mut self,
        owner_pid: u64,
        object_id: u32,
        object_type: ObjectType,
    ) -> usize {
        let mut removed = 0;
        for slot in 0..MAX_HANDLES {
            if self.entries[slot].is_some_and(|entry| {
                entry.owner_pid == owner_pid
                    && entry.object_id == object_id
                    && entry.object_type == object_type
            }) {
                self.entries[slot] = None;
                self.generations[slot] = self.generations[slot].wrapping_add(1).max(1);
                removed += 1;
            }
        }
        removed
    }

    /// Create a second owner-local handle for a transferable object.
    /// The duplicate may only retain rights already held by the source handle.
    pub fn duplicate(
        &mut self,
        owner_pid: u64,
        handle: u64,
        rights: Rights,
    ) -> Result<u64, HandleError> {
        if owner_pid == 0 || rights == 0 || rights & !RIGHTS_ALL != 0 {
            return Err(HandleError::Invalid);
        }
        let (object_id, object_type, source_rights) = {
            let (_, entry) = self.find(handle)?;
            if entry.owner_pid != owner_pid {
                return Err(HandleError::WrongOwner);
            }
            if entry.rights & RIGHT_TRANSFER == 0 {
                return Err(HandleError::NotTransferable);
            }
            if rights & !entry.rights != 0 {
                return Err(HandleError::Unauthorized);
            }
            (entry.object_id, entry.object_type, entry.rights)
        };
        let _ = source_rights;
        self.insert(owner_pid, object_id, object_type, rights)
    }

    pub fn transfer(
        &mut self,
        from: u64,
        to: u64,
        handle: u64,
        rights: Rights,
    ) -> Result<u64, HandleError> {
        if from == 0 || to == 0 || from == to || rights == 0 || rights & !RIGHTS_ALL != 0 {
            return Err(HandleError::Invalid);
        }
        let (slot, entry) = self.find(handle)?;
        if entry.owner_pid != from {
            return Err(HandleError::WrongOwner);
        }
        if entry.rights & RIGHT_TRANSFER == 0 {
            return Err(HandleError::NotTransferable);
        }
        if rights & !entry.rights != 0 {
            return Err(HandleError::Unauthorized);
        }
        let generation = self.generations[slot].wrapping_add(1).max(1);
        let new_handle = Self::encode(slot, generation);
        self.generations[slot] = generation;
        self.entries[slot] = Some(Entry {
            handle: new_handle,
            owner_pid: to,
            rights,
            ..entry
        });
        Ok(new_handle)
    }

    pub fn revoke(&mut self, owner_pid: u64, handle: u64) -> Result<Entry, HandleError> {
        let (slot, entry) = self.find(handle)?;
        if entry.owner_pid != owner_pid {
            return Err(HandleError::WrongOwner);
        }
        self.entries[slot] = None;
        self.generations[slot] = self.generations[slot].wrapping_add(1).max(1);
        Ok(entry)
    }

    pub fn revoke_all(&mut self, owner_pid: u64) -> usize {
        let mut removed = 0;
        for slot in 0..MAX_HANDLES {
            if self.entries[slot].is_some_and(|e| e.owner_pid == owner_pid) {
                self.entries[slot] = None;
                self.generations[slot] = self.generations[slot].wrapping_add(1).max(1);
                removed += 1;
            }
        }
        removed
    }

    pub fn count_owner(&self, owner_pid: u64) -> usize {
        self.entries
            .iter()
            .flatten()
            .filter(|e| e.owner_pid == owner_pid)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_preserves_parent_authority_and_attenuates_child_copy() {
        let mut table = HandleTable::new();
        let parent = 0x101;
        let child = 0x202;
        let original = table
            .insert(
                parent,
                7,
                ObjectType::Device,
                RIGHT_READ | RIGHT_WRITE | RIGHT_TRANSFER,
            )
            .unwrap();
        let duplicate = table
            .duplicate(parent, original, RIGHT_READ | RIGHT_WRITE | RIGHT_TRANSFER)
            .unwrap();
        let transferred = table
            .transfer(parent, child, duplicate, RIGHT_READ)
            .unwrap();

        assert!(table.authorize(parent, original, RIGHT_WRITE).is_ok());
        assert!(table.authorize(child, transferred, RIGHT_READ).is_ok());
        assert_eq!(
            table.authorize(child, transferred, RIGHT_WRITE),
            Err(HandleError::Unauthorized)
        );
        assert_eq!(
            table.authorize(parent, duplicate, RIGHT_READ),
            Err(HandleError::Stale)
        );
    }

    #[test]
    fn rights_owner_transfer_and_revocation_are_enforced() {
        let mut table = HandleTable::new();
        let h = table
            .insert(7, 99, ObjectType::Channel, RIGHT_READ | RIGHT_TRANSFER)
            .unwrap();
        assert_eq!(
            table.authorize(8, h, RIGHT_READ),
            Err(HandleError::WrongOwner)
        );
        assert_eq!(
            table.authorize(7, h, RIGHT_WRITE),
            Err(HandleError::Unauthorized)
        );
        let moved = table.transfer(7, 8, h, RIGHT_READ).unwrap();
        assert_eq!(table.authorize(7, h, RIGHT_READ), Err(HandleError::Stale));
        assert_eq!(table.authorize(8, moved, RIGHT_READ).unwrap().object_id, 99);
        assert_eq!(table.revoke_all(8), 1);
        assert_eq!(
            table.authorize(8, moved, RIGHT_READ),
            Err(HandleError::Stale)
        );
    }

    #[test]
    fn lookup_and_enumeration_are_owner_scoped_and_generation_safe() {
        let mut table = HandleTable::new();
        let first = table.insert(7, 11, ObjectType::Device, RIGHT_READ).unwrap();
        let second = table.insert(8, 12, ObjectType::File, RIGHT_WRITE).unwrap();
        assert_eq!(table.lookup(7, first).unwrap().object_id, 11);
        assert_eq!(table.lookup(8, first), Err(HandleError::WrongOwner));
        assert_eq!(
            table.owned_from(7, 0).unwrap(),
            (0, table.lookup(7, first).unwrap())
        );
        assert_eq!(table.owned_from(7, 1), None);
        assert_eq!(
            table.owned_from(8, 0).unwrap(),
            (1, table.lookup(8, second).unwrap())
        );
        assert_eq!(table.owned_from(0, 0), None);
        assert_eq!(table.owned_from(7, MAX_HANDLES), None);
        table.revoke(7, first).unwrap();
        assert_eq!(table.lookup(7, first), Err(HandleError::Stale));
    }

    #[test]
    fn object_authorization_enforces_owner_and_each_right() {
        let mut table = HandleTable::new();
        let handle = table
            .insert(0x101, 1, ObjectType::Device, RIGHT_READ | RIGHT_WRITE)
            .unwrap();
        assert_eq!(
            table.authorize_object(0x101, 1, ObjectType::Device, RIGHT_READ),
            Ok(table.authorize(0x101, handle, RIGHT_READ).unwrap())
        );
        assert_eq!(
            table.authorize_object(0x102, 1, ObjectType::Device, RIGHT_READ),
            Err(HandleError::Unauthorized)
        );
        assert_eq!(
            table.authorize_object(0x101, 1, ObjectType::Device, RIGHT_CONTROL),
            Err(HandleError::Unauthorized)
        );
        assert_eq!(
            table.authorize_object(0x101, 1, ObjectType::File, RIGHT_READ),
            Err(HandleError::Stale)
        );
    }

    #[test]
    fn grants_reject_invalid_rights_and_revoke_object_is_generation_safe() {
        let mut table = HandleTable::new();
        assert_eq!(
            table.insert(0, 1, ObjectType::Device, RIGHT_READ),
            Err(HandleError::Invalid)
        );
        assert_eq!(
            table.insert(1, 1, ObjectType::Device, 0),
            Err(HandleError::Invalid)
        );
        assert_eq!(
            table.insert(1, 1, ObjectType::Device, 1 << 12),
            Err(HandleError::Invalid)
        );
        let old = table.insert(1, 1, ObjectType::Device, RIGHT_READ).unwrap();
        assert_eq!(table.revoke_object(1, 1, ObjectType::Device), 1);
        assert_eq!(table.authorize(1, old, RIGHT_READ), Err(HandleError::Stale));
        let fresh = table.insert(1, 1, ObjectType::Device, RIGHT_READ).unwrap();
        assert_ne!(old, fresh);
    }

    #[test]
    fn ipc_channel_endpoints_are_directional_and_owner_bound() {
        let mut table = HandleTable::new();
        let receiver = table
            .insert(10, 0x8000_0002, ObjectType::Channel, RIGHT_READ)
            .unwrap();
        let sender = table
            .insert(11, 0x8000_0002, ObjectType::Channel, RIGHT_WRITE)
            .unwrap();
        assert_eq!(
            table
                .authorize(10, receiver, RIGHT_READ)
                .unwrap()
                .object_type,
            ObjectType::Channel
        );
        assert_eq!(
            table.authorize(10, receiver, RIGHT_WRITE),
            Err(HandleError::Unauthorized)
        );
        assert_eq!(
            table.authorize(11, sender, RIGHT_WRITE).unwrap().object_id,
            0x8000_0002
        );
        assert_eq!(
            table.authorize(11, sender, RIGHT_READ),
            Err(HandleError::Unauthorized)
        );
        assert_eq!(
            table.authorize(12, sender, RIGHT_WRITE),
            Err(HandleError::WrongOwner)
        );
        assert_eq!(
            table.transfer(11, 12, sender, RIGHT_WRITE),
            Err(HandleError::NotTransferable)
        );
        assert_eq!(table.revoke_object(11, 0x8000_0002, ObjectType::Channel), 1);
        assert_eq!(
            table.authorize(11, sender, RIGHT_WRITE),
            Err(HandleError::Stale)
        );
    }

    #[test]
    fn non_transferable_handles_cannot_change_owner() {
        let mut table = HandleTable::new();
        let h = table.insert(1, 1, ObjectType::File, RIGHT_READ).unwrap();
        assert_eq!(
            table.transfer(1, 2, h, RIGHT_READ),
            Err(HandleError::NotTransferable)
        );
    }
}
