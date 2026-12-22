//! Bounded generational resource handles with explicit rights and ownership.
//! Object storage remains owned by the kernel subsystem; this table grants revocable access.

pub const MAX_HANDLES: usize = 32;
pub type Rights = u16;
pub const RIGHT_READ: Rights = 1 << 0;
pub const RIGHT_WRITE: Rights = 1 << 1;
pub const RIGHT_TRANSFER: Rights = 1 << 2;
pub const RIGHT_CONTROL: Rights = 1 << 3;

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

    pub fn transfer(
        &mut self,
        from: u64,
        to: u64,
        handle: u64,
        rights: Rights,
    ) -> Result<u64, HandleError> {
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
    fn non_transferable_handles_cannot_change_owner() {
        let mut table = HandleTable::new();
        let h = table.insert(1, 1, ObjectType::File, RIGHT_READ).unwrap();
        assert_eq!(
            table.transfer(1, 2, h, RIGHT_READ),
            Err(HandleError::NotTransferable)
        );
    }
}
