//! Bounded, allocation-free synchronization primitives for the single-CPU kernel.
//!
//! These primitives are state machines: callers serialize mutation with the kernel's
//! IRQ-masked critical section. They are deliberately not SMP locks. Waiter identities
//! include scheduler generations so a recycled thread slot cannot inherit an old wakeup.

pub const MAX_THREAD_SLOTS: usize = 8;
pub const MAX_WAITERS: usize = MAX_THREAD_SLOTS - 1;
pub const MAX_LOCK_DEPTH: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadKey {
    pub slot: u16,
    pub generation: u32,
}

impl ThreadKey {
    pub const fn new(slot: usize, generation: u32) -> Option<Self> {
        if slot == 0 || slot >= MAX_THREAD_SLOTS || generation == 0 {
            None
        } else {
            Some(Self {
                slot: slot as u16,
                generation,
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitError {
    InvalidThread,
    Duplicate,
    Full,
    NotFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitQueue {
    entries: [Option<ThreadKey>; MAX_WAITERS],
    len: usize,
}

impl Default for WaitQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl WaitQueue {
    pub const fn new() -> Self {
        Self {
            entries: [None; MAX_WAITERS],
            len: 0,
        }
    }

    pub const fn len(&self) -> usize {
        self.len
    }
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub const fn is_full(&self) -> bool {
        self.len == MAX_WAITERS
    }

    pub fn enqueue(&mut self, key: ThreadKey) -> Result<(), WaitError> {
        if key.slot == 0 || key.slot as usize >= MAX_THREAD_SLOTS || key.generation == 0 {
            return Err(WaitError::InvalidThread);
        }
        if self.entries[..self.len].contains(&Some(key)) {
            return Err(WaitError::Duplicate);
        }
        if self.len == MAX_WAITERS {
            return Err(WaitError::Full);
        }
        self.entries[self.len] = Some(key);
        self.len += 1;
        Ok(())
    }

    /// Remove and return the oldest waiter (FIFO).
    pub fn wake_one(&mut self) -> Option<ThreadKey> {
        if self.len == 0 {
            return None;
        }
        let first = self.entries[0].take();
        for index in 1..self.len {
            self.entries[index - 1] = self.entries[index].take();
        }
        self.len -= 1;
        first
    }

    /// Remove an exact generation-tagged waiter, e.g. during cancellation or exit.
    pub fn remove(&mut self, key: ThreadKey) -> Result<(), WaitError> {
        let Some(index) = self.entries[..self.len]
            .iter()
            .position(|entry| *entry == Some(key))
        else {
            return Err(WaitError::NotFound);
        };
        for current in index + 1..self.len {
            self.entries[current - 1] = self.entries[current].take();
        }
        self.len -= 1;
        self.entries[self.len] = None;
        Ok(())
    }

    /// Drain waiters in FIFO order into a fixed-size result without allocating.
    pub fn wake_all(&mut self) -> [Option<ThreadKey>; MAX_WAITERS] {
        let mut ready = [None; MAX_WAITERS];
        for (index, entry) in ready.iter_mut().enumerate().take(self.len) {
            *entry = self.entries[index].take();
        }
        self.len = 0;
        ready
    }

    /// Discard every waiter, e.g. when the owning process slot is being torn down.
    pub fn clear(&mut self) {
        self.entries = [None; MAX_WAITERS];
        self.len = 0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutexError {
    InvalidThread,
    AlreadyOwner,
    NotOwner,
    AlreadyWaiting,
    QueueFull,
    NotWaiting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockAttempt {
    Acquired,
    Queued,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelMutex {
    owner: Option<ThreadKey>,
    waiters: WaitQueue,
}

impl Default for KernelMutex {
    fn default() -> Self {
        Self::new()
    }
}

impl KernelMutex {
    pub const fn new() -> Self {
        Self {
            owner: None,
            waiters: WaitQueue::new(),
        }
    }

    pub const fn owner(&self) -> Option<ThreadKey> {
        self.owner
    }
    pub const fn waiter_count(&self) -> usize {
        self.waiters.len()
    }

    /// Acquire immediately or enqueue the caller for FIFO handoff.
    pub fn lock_or_wait(&mut self, caller: ThreadKey) -> Result<LockAttempt, MutexError> {
        if caller.slot == 0 || caller.slot as usize >= MAX_WAITERS || caller.generation == 0 {
            return Err(MutexError::InvalidThread);
        }
        if self.owner == Some(caller) {
            return Err(MutexError::AlreadyOwner);
        }
        if self.owner.is_none() {
            self.owner = Some(caller);
            return Ok(LockAttempt::Acquired);
        }
        match self.waiters.enqueue(caller) {
            Ok(()) => Ok(LockAttempt::Queued),
            Err(WaitError::Duplicate) => Err(MutexError::AlreadyWaiting),
            Err(WaitError::Full) => Err(MutexError::QueueFull),
            Err(_) => Err(MutexError::InvalidThread),
        }
    }

    /// Release only for the current owner; ownership transfers before the waiter wakes.
    pub fn unlock(&mut self, caller: ThreadKey) -> Result<Option<ThreadKey>, MutexError> {
        if self.owner != Some(caller) {
            return Err(MutexError::NotOwner);
        }
        let next = self.waiters.wake_one();
        self.owner = next;
        Ok(next)
    }

    /// Remove a waiter that exits or is cancelled before ownership is handed off.
    pub fn cancel_waiter(&mut self, waiter: ThreadKey) -> Result<(), MutexError> {
        self.waiters.remove(waiter).map_err(|error| match error {
            WaitError::NotFound => MutexError::NotWaiting,
            WaitError::Full => MutexError::QueueFull,
            WaitError::Duplicate => MutexError::AlreadyWaiting,
            WaitError::InvalidThread => MutexError::InvalidThread,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockOrderError {
    Inversion,
    Recursive,
    Overflow,
    NotHeld,
}

/// Per-execution-context lock-order checker. Lower ranks must be acquired first.
/// It diagnoses ordering only; serialization remains the caller's responsibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockOrderTracker {
    held: [Option<u16>; MAX_LOCK_DEPTH],
    depth: usize,
}

impl Default for LockOrderTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl LockOrderTracker {
    pub const fn new() -> Self {
        Self {
            held: [None; MAX_LOCK_DEPTH],
            depth: 0,
        }
    }

    pub const fn depth(&self) -> usize {
        self.depth
    }

    pub fn acquire(&mut self, rank: u16) -> Result<(), LockOrderError> {
        if self.held[..self.depth].contains(&Some(rank)) {
            return Err(LockOrderError::Recursive);
        }
        if self.depth == MAX_LOCK_DEPTH {
            return Err(LockOrderError::Overflow);
        }
        if self.depth > 0 && rank < self.held[self.depth - 1].unwrap_or(0) {
            return Err(LockOrderError::Inversion);
        }
        self.held[self.depth] = Some(rank);
        self.depth += 1;
        Ok(())
    }

    pub fn release(&mut self, rank: u16) -> Result<(), LockOrderError> {
        if self.depth == 0 {
            return Err(LockOrderError::NotHeld);
        }
        if self.held[self.depth - 1] != Some(rank) {
            return Err(LockOrderError::Inversion);
        }
        self.depth -= 1;
        self.held[self.depth] = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(slot: usize, generation: u32) -> ThreadKey {
        ThreadKey::new(slot, generation).unwrap()
    }

    #[test]
    fn wait_queue_is_fifo_and_generation_aware() {
        let mut queue = WaitQueue::new();
        let a = key(1, 4);
        let b = key(2, 8);
        queue.enqueue(a).unwrap();
        queue.enqueue(b).unwrap();
        assert_eq!(queue.wake_one(), Some(a));
        assert_eq!(queue.wake_one(), Some(b));
        assert_eq!(queue.wake_one(), None);
        queue.enqueue(key(1, 5)).unwrap();
        assert_eq!(queue.remove(a), Err(WaitError::NotFound));
        assert_eq!(queue.wake_one(), Some(key(1, 5)));
    }

    #[test]
    fn wait_queue_rejects_duplicates_and_capacity_overflow() {
        let mut queue = WaitQueue::new();
        let first = key(1, 1);
        queue.enqueue(first).unwrap();
        assert_eq!(queue.enqueue(first), Err(WaitError::Duplicate));
        for slot in 2..=MAX_WAITERS {
            queue.enqueue(key(slot, 1)).unwrap();
        }
        assert_eq!(queue.enqueue(key(1, 2)), Err(WaitError::Full));
        assert_eq!(queue.len(), MAX_WAITERS);
        assert_eq!(queue.wake_all()[MAX_WAITERS - 1], Some(key(MAX_WAITERS, 1)));
        assert!(queue.is_empty());
    }

    #[test]
    fn mutex_hands_off_ownership_before_wakeup() {
        let mut mutex = KernelMutex::new();
        let owner = key(1, 1);
        let waiter = key(2, 1);
        assert_eq!(mutex.lock_or_wait(owner), Ok(LockAttempt::Acquired));
        assert_eq!(mutex.lock_or_wait(waiter), Ok(LockAttempt::Queued));
        assert_eq!(mutex.unlock(owner), Ok(Some(waiter)));
        assert_eq!(mutex.owner(), Some(waiter));
        assert_eq!(mutex.unlock(owner), Err(MutexError::NotOwner));
        assert_eq!(mutex.unlock(waiter), Ok(None));
        assert_eq!(mutex.owner(), None);
    }

    #[test]
    fn mutex_rejects_recursive_and_duplicate_waiting() {
        let mut mutex = KernelMutex::new();
        let owner = key(1, 1);
        let waiter = key(2, 1);
        mutex.lock_or_wait(owner).unwrap();
        assert_eq!(mutex.lock_or_wait(owner), Err(MutexError::AlreadyOwner));
        mutex.lock_or_wait(waiter).unwrap();
        assert_eq!(mutex.lock_or_wait(waiter), Err(MutexError::AlreadyWaiting));
        mutex.cancel_waiter(waiter).unwrap();
        assert_eq!(mutex.waiter_count(), 0);
    }

    #[test]
    fn lock_order_tracker_detects_inversion_recursion_and_bad_release() {
        let mut order = LockOrderTracker::new();
        order.acquire(10).unwrap();
        order.acquire(20).unwrap();
        assert_eq!(order.acquire(5), Err(LockOrderError::Inversion));
        assert_eq!(order.acquire(20), Err(LockOrderError::Recursive));
        assert_eq!(order.release(10), Err(LockOrderError::Inversion));
        order.release(20).unwrap();
        order.release(10).unwrap();
        assert_eq!(order.depth(), 0);
    }
}
