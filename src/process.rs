//! Bounded process registry and lifecycle state machine.
//!
//! This is the kernel-owned process identity layer. Scheduler slots remain execution
//! contexts; process IDs are generation-tagged handles and are never raw slot indices.

pub const MAX_PROCESSES: usize = 32;
pub const PID_SLOT_BITS: u32 = 8;
const PID_SLOT_MASK: u64 = (1 << PID_SLOT_BITS) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessState {
    Vacant,
    Constructing,
    Runnable,
    Running,
    Blocked,
    Exited(i32),
    Reaped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessError {
    Capacity,
    InvalidPid,
    StalePid,
    InvalidTransition,
    ParentUnavailable,
    NotChild,
    NotExited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u64,
    pub parent: u64,
    pub state: ProcessState,
    pub scheduler_slot: u16,
    pub user_pages: u16,
    pub owned_handles: u16,
    pub user_ticks: u64,
}

impl Process {
    const EMPTY: Self = Self {
        pid: 0,
        parent: 0,
        state: ProcessState::Vacant,
        scheduler_slot: 0,
        user_pages: 0,
        owned_handles: 0,
        user_ticks: 0,
    };
}

pub struct ProcessTable {
    entries: [Process; MAX_PROCESSES],
    generations: [u32; MAX_PROCESSES],
    next_slot: usize,
}

impl Default for ProcessTable {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessTable {
    pub const fn new() -> Self {
        Self {
            entries: [Process::EMPTY; MAX_PROCESSES],
            generations: [1; MAX_PROCESSES],
            next_slot: 0,
        }
    }

    fn encode(slot: usize, generation: u32) -> u64 {
        ((generation as u64) << PID_SLOT_BITS) | slot as u64
    }

    fn decode(pid: u64) -> Result<(usize, u32), ProcessError> {
        let slot = (pid & PID_SLOT_MASK) as usize;
        let generation = (pid >> PID_SLOT_BITS) as u32;
        if slot >= MAX_PROCESSES || generation == 0 {
            return Err(ProcessError::InvalidPid);
        }
        Ok((slot, generation))
    }

    fn locate(&self, pid: u64) -> Result<usize, ProcessError> {
        let (slot, generation) = Self::decode(pid)?;
        if self.generations[slot] != generation
            || self.entries[slot].pid != pid
            || self.entries[slot].state == ProcessState::Vacant
            || self.entries[slot].state == ProcessState::Reaped
        {
            return Err(ProcessError::StalePid);
        }
        Ok(slot)
    }

    /// Reserve a process identity before allocating its address space or execution context.
    pub fn reserve(&mut self, parent: u64, scheduler_slot: u16) -> Result<u64, ProcessError> {
        if parent != 0 {
            self.locate(parent)
                .map_err(|_| ProcessError::ParentUnavailable)?;
        }
        for offset in 0..MAX_PROCESSES {
            let slot = (self.next_slot + offset) % MAX_PROCESSES;
            if matches!(
                self.entries[slot].state,
                ProcessState::Vacant | ProcessState::Reaped
            ) {
                let generation = self.generations[slot].max(1);
                let pid = Self::encode(slot, generation);
                self.entries[slot] = Process {
                    pid,
                    parent,
                    state: ProcessState::Constructing,
                    scheduler_slot,
                    ..Process::EMPTY
                };
                self.next_slot = (slot + 1) % MAX_PROCESSES;
                return Ok(pid);
            }
        }
        Err(ProcessError::Capacity)
    }

    pub fn transition(&mut self, pid: u64, next: ProcessState) -> Result<(), ProcessError> {
        let slot = self.locate(pid)?;
        let current = self.entries[slot].state;
        let allowed = matches!(
            (current, next),
            (ProcessState::Constructing, ProcessState::Runnable)
                | (ProcessState::Constructing, ProcessState::Exited(_))
                | (ProcessState::Runnable, ProcessState::Running)
                | (ProcessState::Running, ProcessState::Runnable)
                | (ProcessState::Running, ProcessState::Blocked)
                | (ProcessState::Blocked, ProcessState::Runnable)
                | (ProcessState::Blocked, ProcessState::Running)
                | (ProcessState::Running, ProcessState::Exited(_))
                | (ProcessState::Runnable, ProcessState::Exited(_))
                | (ProcessState::Blocked, ProcessState::Exited(_))
        );
        if !allowed {
            return Err(ProcessError::InvalidTransition);
        }
        self.entries[slot].state = next;
        Ok(())
    }

    pub fn account(
        &mut self,
        pid: u64,
        pages: u16,
        handles: u16,
        ticks: u64,
    ) -> Result<(), ProcessError> {
        let slot = self.locate(pid)?;
        let p = &mut self.entries[slot];
        p.user_pages = pages;
        p.owned_handles = handles;
        p.user_ticks = p.user_ticks.saturating_add(ticks);
        Ok(())
    }

    pub fn wait_child(&self, parent: u64, child: u64) -> Result<Option<i32>, ProcessError> {
        let slot = self.locate(child)?;
        let p = self.entries[slot];
        if p.parent != parent {
            return Err(ProcessError::NotChild);
        }
        match p.state {
            ProcessState::Exited(code) => Ok(Some(code)),
            _ => Ok(None),
        }
    }

    /// Reap only an exited direct child. The caller must release its resources first.
    pub fn reap(&mut self, parent: u64, child: u64) -> Result<i32, ProcessError> {
        let slot = self.locate(child)?;
        if self.entries[slot].parent != parent {
            return Err(ProcessError::NotChild);
        }
        let ProcessState::Exited(code) = self.entries[slot].state else {
            return Err(ProcessError::NotExited);
        };
        self.entries[slot] = Process::EMPTY;
        self.generations[slot] = self.generations[slot].wrapping_add(1).max(1);
        Ok(code)
    }

    pub fn get(&self, pid: u64) -> Result<Process, ProcessError> {
        Ok(self.entries[self.locate(pid)?])
    }

    pub fn active(&self) -> usize {
        self.entries
            .iter()
            .filter(|p| !matches!(p.state, ProcessState::Vacant | ProcessState::Reaped))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_parent_wait_and_reap_rejects_stale_pid() {
        let mut table = ProcessTable::new();
        let parent = table.reserve(0, 1).unwrap();
        table.transition(parent, ProcessState::Runnable).unwrap();
        table.transition(parent, ProcessState::Running).unwrap();
        let child = table.reserve(parent, 2).unwrap();
        table.transition(child, ProcessState::Runnable).unwrap();
        assert_eq!(table.wait_child(parent, child), Ok(None));
        table.transition(child, ProcessState::Running).unwrap();
        table.transition(child, ProcessState::Blocked).unwrap();
        table.transition(child, ProcessState::Running).unwrap();
        table.transition(child, ProcessState::Exited(23)).unwrap();
        assert_eq!(table.wait_child(parent, child), Ok(Some(23)));
        assert_eq!(table.reap(parent, child), Ok(23));
        assert_eq!(table.get(child), Err(ProcessError::StalePid));
        let reused = table.reserve(parent, 3).unwrap();
        assert_ne!(child, reused);
    }

    #[test]
    fn repeated_child_lifecycle_recycles_generation_tagged_slots() {
        let mut table = ProcessTable::new();
        let parent = table.reserve(0, 0).unwrap();
        table.transition(parent, ProcessState::Runnable).unwrap();
        table.transition(parent, ProcessState::Running).unwrap();

        let mut previous_pid = 0;
        for cycle in 0..1024usize {
            let child = table.reserve(parent, (cycle % 7 + 1) as u16).unwrap();
            assert_ne!(child, previous_pid);
            table.transition(child, ProcessState::Runnable).unwrap();
            table.transition(child, ProcessState::Running).unwrap();
            let exit_code = cycle as i32;
            table
                .transition(child, ProcessState::Exited(exit_code))
                .unwrap();
            assert_eq!(table.wait_child(parent, child), Ok(Some(exit_code)));
            assert_eq!(table.reap(parent, child), Ok(exit_code));
            assert_eq!(table.get(child), Err(ProcessError::StalePid));
            assert_eq!(table.active(), 1);
            previous_pid = child;
        }
    }

    #[test]
    fn rejects_foreign_parent_and_invalid_state_edges() {
        let mut table = ProcessTable::new();
        let parent = table.reserve(0, 1).unwrap();
        let child = table.reserve(parent, 2).unwrap();
        assert_eq!(table.reap(parent, child), Err(ProcessError::NotExited));
        assert_eq!(table.wait_child(child, parent), Err(ProcessError::NotChild));
        assert_eq!(
            table.transition(child, ProcessState::Running),
            Err(ProcessError::InvalidTransition)
        );
    }

    #[test]
    fn bounded_capacity_and_accounting() {
        let mut table = ProcessTable::new();
        let mut ids = [0u64; MAX_PROCESSES];
        for id in &mut ids {
            *id = table.reserve(0, 1).unwrap();
        }
        assert_eq!(table.reserve(0, 1), Err(ProcessError::Capacity));
        table.account(ids[0], 4, 2, 10).unwrap();
        let p = table.get(ids[0]).unwrap();
        assert_eq!((p.user_pages, p.owned_handles, p.user_ticks), (4, 2, 10));
    }
}
