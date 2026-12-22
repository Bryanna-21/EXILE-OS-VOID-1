//! Preemptive priority round-robin scheduler core. Pure state machine: the arch layer
//! hands it the saved stack pointer of the thread being stopped and gets back the saved
//! stack pointer of the thread to resume. Thread 0 is the idle thread.

pub const MAX_THREADS: usize = 8;
pub const IDLE: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Free,
    Ready,
    Running,
    Sleeping(u64),
    Dead,
    Zombie,
}

#[derive(Clone, Copy, Debug)]
pub struct Thread {
    pub state: State,
    pub prio: u8,
    pub sp: usize,
    pub ran_ticks: u64,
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
        self.threads[id] = Thread {
            state: State::Ready,
            prio: prio.max(1),
            sp,
            ran_ticks: 0,
        };
        Some(id)
    }

    pub fn sleep_current(&mut self, ticks: u64) {
        if self.current != IDLE {
            self.threads[self.current].state =
                State::Sleeping(self.now.saturating_add(ticks.max(1)));
        }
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
        self.now += 1;
        self.threads[self.current].ran_ticks += 1;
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
