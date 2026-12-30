//! Preemptive priority round-robin scheduler core. Pure state machine: the arch layer
//! hands it the saved stack pointer of the thread being stopped and gets back the saved
//! stack pointer of the thread to resume. Thread 0 is the idle thread.

pub const MAX_THREADS: usize = 16;
pub const IDLE: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Free,
    Ready,
    Running,
    Sleeping(u64),
    Blocked,
    Dead,
    Zombie,
}

#[derive(Clone, Copy, Debug)]
pub struct Thread {
    pub state: State,
    pub prio: u8,
    pub sp: usize,
    pub ran_ticks: u64,
    pub generation: u32,
}

pub struct Scheduler {
    pub threads: [Thread; MAX_THREADS],
    pub current: usize,
    pub now: u64,
}

const EMPTY: Thread = Thread {
    state: State::Free,
    prio: 0,
    sp: 0,
    ran_ticks: 0,
    generation: 0,
};

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler {
    pub const fn new() -> Self {
        let mut t = [EMPTY; MAX_THREADS];
        t[IDLE].state = State::Running;
        Scheduler {
            threads: t,
            current: IDLE,
            now: 0,
        }
    }

    /// Register a ready thread whose initial trap frame is at `sp`. Returns its id.
    pub fn spawn(&mut self, sp: usize, prio: u8) -> Option<usize> {
        let id = (1..MAX_THREADS)
            .find(|&i| matches!(self.threads[i].state, State::Free | State::Dead))?;
        let generation = self.threads[id].generation.wrapping_add(1).max(1);
        self.threads[id] = Thread {
            state: State::Ready,
            prio: prio.max(1),
            sp,
            ran_ticks: 0,
            generation,
        };
        Some(id)
    }

    pub fn sleep_current(&mut self, ticks: u64) {
        if self.current != IDLE {
            self.threads[self.current].state =
                State::Sleeping(self.now.saturating_add(ticks.max(1)));
        }
    }

    pub fn block_current(&mut self) {
        if self.current != IDLE {
            self.threads[self.current].state = State::Blocked;
        }
    }

    /// Current generation for a live scheduler slot.
    pub fn generation(&self, id: usize) -> Option<u32> {
        if id >= MAX_THREADS || matches!(self.threads[id].state, State::Free | State::Dead) {
            None
        } else {
            Some(self.threads[id].generation)
        }
    }

    /// Wake only the exact occupant captured when a deadline was scheduled.
    pub fn wake_if_generation(&mut self, id: usize, generation: u32) -> bool {
        if self.generation(id) != Some(generation) {
            return false;
        }
        self.wake(id)
    }

    /// Stable identity for synchronization queues; slot reuse changes the generation.
    pub fn thread_key(&self, id: usize) -> Option<crate::sync::ThreadKey> {
        let generation = self.generation(id)?;
        crate::sync::ThreadKey::new(id, generation)
    }

    /// Wake a synchronization waiter only if its original slot occupant still exists.
    pub fn wake_key(&mut self, key: crate::sync::ThreadKey) -> bool {
        self.wake_if_generation(key.slot as usize, key.generation)
    }

    /// Wake a blocked or sleeping thread. Returns false for stale/non-waiting slots.
    pub fn wake(&mut self, id: usize) -> bool {
        if id == IDLE || id >= MAX_THREADS {
            return false;
        }
        if matches!(self.threads[id].state, State::Blocked | State::Sleeping(_)) {
            self.threads[id].state = State::Ready;
            true
        } else {
            false
        }
    }

    pub fn set_priority(&mut self, id: usize, priority: u8) -> bool {
        if id >= MAX_THREADS || matches!(self.threads[id].state, State::Free | State::Dead) {
            return false;
        }
        self.threads[id].prio = priority.max(1);
        true
    }

    pub fn ready_count(&self) -> usize {
        self.threads[1..]
            .iter()
            .filter(|thread| thread.state == State::Ready)
            .count()
    }

    pub fn exit_current(&mut self) {
        if self.current != IDLE {
            self.threads[self.current].state = State::Dead;
        }
    }

    /// Mark a user process as a zombie until its parent collects the exit status.
    pub fn exit_current_zombie(&mut self) {
        if self.current != IDLE {
            self.threads[self.current].state = State::Zombie;
        }
    }

    pub fn advance_time(&mut self) {
        self.advance_time_by(1);
    }

    /// Account for elapsed scheduler ticks without replaying one operation per missed tick.
    pub fn advance_time_by(&mut self, ticks: u64) {
        self.now = self.now.saturating_add(ticks);
        self.threads[self.current].ran_ticks =
            self.threads[self.current].ran_ticks.saturating_add(ticks);
    }

    /// Save `sp` for the outgoing thread, choose the next, return its saved sp.
    pub fn switch(&mut self, sp: usize) -> usize {
        let cur = self.current;
        self.threads[cur].sp = sp;
        if self.threads[cur].state == State::Running {
            self.threads[cur].state = State::Ready;
        }
        for t in self.threads.iter_mut() {
            if let State::Sleeping(d) = t.state
                && d <= self.now
            {
                t.state = State::Ready;
            }
        }
        let best = self.threads[1..]
            .iter()
            .filter(|t| t.state == State::Ready)
            .map(|t| t.prio)
            .max();
        let next = match best {
            None => IDLE,
            Some(p) => {
                let mut found = IDLE;
                for off in 1..=MAX_THREADS {
                    let i = (cur + off) % MAX_THREADS;
                    if i != IDLE
                        && self.threads[i].state == State::Ready
                        && self.threads[i].prio == p
                    {
                        found = i;
                        break;
                    }
                }
                found
            }
        };
        self.threads[next].state = State::Running;
        self.current = next;
        self.threads[next].sp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_threads_wake_and_priority_updates_are_checked() {
        let mut scheduler = Scheduler::new();
        let first = scheduler.spawn(0x1000, 2).unwrap();
        let second = scheduler.spawn(0x2000, 1).unwrap();
        assert!(scheduler.set_priority(second, 3));
        assert!(!scheduler.set_priority(MAX_THREADS, 1));
        scheduler.switch(0);
        assert_eq!(scheduler.current, second);
        scheduler.block_current();
        assert_eq!(scheduler.threads[second].state, State::Blocked);
        assert!(scheduler.wake(second));
        assert_eq!(scheduler.threads[second].state, State::Ready);
        assert!(!scheduler.wake(second));
        assert_eq!(scheduler.ready_count(), 2);
        assert!(!scheduler.wake(first));
    }

    #[test]
    fn elapsed_tick_catch_up_preserves_accounting_and_wakes_sleepers_on_switch() {
        let mut scheduler = Scheduler::new();
        let thread = scheduler.spawn(0x1000, 2).unwrap();
        scheduler.switch(0);
        scheduler.sleep_current(7);
        scheduler.switch(0x2000);
        scheduler.advance_time_by(7);
        assert_eq!(scheduler.now, 7);
        assert_eq!(scheduler.threads[thread].state, State::Sleeping(7));
        scheduler.switch(0x3000);
        assert_eq!(scheduler.threads[thread].state, State::Running);
        assert_eq!(scheduler.threads[thread].ran_ticks, 0);
    }

    #[test]
    fn stale_deadline_cannot_wake_a_reused_thread_slot() {
        let mut scheduler = Scheduler::new();
        let first = scheduler.spawn(0x1000, 2).unwrap();
        scheduler.switch(0);
        let old_generation = scheduler.generation(first).unwrap();
        scheduler.exit_current();
        scheduler.switch(0);
        let replacement = scheduler.spawn(0x2000, 2).unwrap();
        assert_eq!(replacement, first);
        let new_generation = scheduler.generation(replacement).unwrap();
        assert_ne!(old_generation, new_generation);
        scheduler.switch(0);
        scheduler.block_current();
        assert!(!scheduler.wake_if_generation(replacement, old_generation));
        assert_eq!(scheduler.threads[replacement].state, State::Blocked);
        assert!(scheduler.wake_if_generation(replacement, new_generation));
        assert_eq!(scheduler.threads[replacement].state, State::Ready);
    }

    #[test]
    fn synchronization_keys_reject_stale_slot_reuse() {
        let mut scheduler = Scheduler::new();
        let slot = scheduler.spawn(0x1000, 2).unwrap();
        let old_key = scheduler.thread_key(slot).unwrap();
        scheduler.switch(0);
        scheduler.exit_current();
        scheduler.switch(0);
        let replacement = scheduler.spawn(0x2000, 2).unwrap();
        assert_eq!(replacement, slot);
        let new_key = scheduler.thread_key(replacement).unwrap();
        assert_ne!(old_key, new_key);
        scheduler.switch(0);
        scheduler.block_current();
        assert!(!scheduler.wake_key(old_key));
        assert_eq!(scheduler.threads[replacement].state, State::Blocked);
        assert!(scheduler.wake_key(new_key));
        assert_eq!(scheduler.threads[replacement].state, State::Ready);
    }

    #[test]
    fn time_and_accounting_saturate_instead_of_wrapping() {
        let mut scheduler = Scheduler::new();
        scheduler.now = u64::MAX;
        scheduler.threads[IDLE].ran_ticks = u64::MAX;
        scheduler.advance_time();
        assert_eq!(scheduler.now, u64::MAX);
        assert_eq!(scheduler.threads[IDLE].ran_ticks, u64::MAX);
    }
}
