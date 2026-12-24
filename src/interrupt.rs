//! Bounded interrupt registration and deferred-work primitives.
//!
//! Handlers run in interrupt context and must be short, nonblocking and allocation-free.
//! Longer work is queued for execution by the kernel's deferred-work runner.

pub const MAX_IRQS: usize = 256;
pub const SPURIOUS_IRQ_BASE: u32 = 1020;
pub const DEFERRED_CAPACITY: usize = 32;

pub type IrqHandler = fn(u32);
pub type DeferredHandler = fn(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IrqError {
    InvalidId,
    AlreadyRegistered,
    NotRegistered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkQueueError {
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchResult {
    Handled,
    Unhandled,
    Spurious,
}

pub struct InterruptTable {
    handlers: [Option<IrqHandler>; MAX_IRQS],
    enabled: [bool; MAX_IRQS],
}

impl Default for InterruptTable {
    fn default() -> Self {
        Self::new()
    }
}

impl InterruptTable {
    pub const fn new() -> Self {
        Self {
            handlers: [None; MAX_IRQS],
            enabled: [false; MAX_IRQS],
        }
    }

    pub fn register(&mut self, id: u32, handler: IrqHandler) -> Result<(), IrqError> {
        let slot = id as usize;
        if id >= SPURIOUS_IRQ_BASE || slot >= MAX_IRQS {
            return Err(IrqError::InvalidId);
        }
        if self.handlers[slot].is_some() {
            return Err(IrqError::AlreadyRegistered);
        }
        self.handlers[slot] = Some(handler);
        Ok(())
    }

    pub fn unregister(&mut self, id: u32) -> Result<(), IrqError> {
        let slot = id as usize;
        if id >= SPURIOUS_IRQ_BASE || slot >= MAX_IRQS {
            return Err(IrqError::InvalidId);
        }
        if self.handlers[slot].is_none() {
            return Err(IrqError::NotRegistered);
        }
        self.enabled[slot] = false;
        self.handlers[slot] = None;
        Ok(())
    }

    pub fn set_enabled(&mut self, id: u32, enabled: bool) -> Result<(), IrqError> {
        let slot = id as usize;
        if id >= SPURIOUS_IRQ_BASE || slot >= MAX_IRQS {
            return Err(IrqError::InvalidId);
        }
        if self.handlers[slot].is_none() {
            return Err(IrqError::NotRegistered);
        }
        self.enabled[slot] = enabled;
        Ok(())
    }

    pub fn dispatch(&self, id: u32) -> DispatchResult {
        if id >= SPURIOUS_IRQ_BASE {
            return DispatchResult::Spurious;
        }
        let slot = id as usize;
        if slot >= MAX_IRQS || !self.enabled[slot] {
            return DispatchResult::Unhandled;
        }
        match self.handlers[slot] {
            Some(handler) => {
                handler(id);
                DispatchResult::Handled
            }
            None => DispatchResult::Unhandled,
        }
    }
}

#[derive(Clone, Copy)]
struct WorkItem {
    handler: DeferredHandler,
    argument: u64,
}

pub struct DeferredWorkQueue {
    entries: [Option<WorkItem>; DEFERRED_CAPACITY],
    head: usize,
    len: usize,
}

impl Default for DeferredWorkQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl DeferredWorkQueue {
    pub const fn new() -> Self {
        Self {
            entries: [None; DEFERRED_CAPACITY],
            head: 0,
            len: 0,
        }
    }

    pub fn enqueue(
        &mut self,
        handler: DeferredHandler,
        argument: u64,
    ) -> Result<(), WorkQueueError> {
        if self.len == DEFERRED_CAPACITY {
            return Err(WorkQueueError::Full);
        }
        let tail = (self.head + self.len) % DEFERRED_CAPACITY;
        self.entries[tail] = Some(WorkItem { handler, argument });
        self.len += 1;
        Ok(())
    }

    pub fn pop(&mut self) -> Option<(DeferredHandler, u64)> {
        if self.len == 0 {
            return None;
        }
        let item = self.entries[self.head].take()?;
        self.head = (self.head + 1) % DEFERRED_CAPACITY;
        self.len -= 1;
        Some((item.handler, item.argument))
    }

    pub fn run_budget(&mut self, budget: usize) -> usize {
        let mut completed = 0;
        while completed < budget {
            let Some((handler, argument)) = self.pop() else {
                break;
            };
            handler(argument);
            completed += 1;
        }
        completed
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub const fn remaining_capacity(&self) -> usize {
        DEFERRED_CAPACITY - self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicU32, Ordering};

    static SEEN: AtomicU32 = AtomicU32::new(0);

    fn irq_handler(id: u32) {
        SEEN.store(id, Ordering::SeqCst);
    }

    fn deferred_handler(value: u64) {
        SEEN.store(value as u32, Ordering::SeqCst);
    }

    #[test]
    fn registration_enable_dispatch_and_unregister() {
        let mut table = InterruptTable::new();
        SEEN.store(0, Ordering::SeqCst);
        assert_eq!(table.register(42, irq_handler), Ok(()));
        assert_eq!(
            table.register(42, irq_handler),
            Err(IrqError::AlreadyRegistered)
        );
        assert_eq!(table.dispatch(42), DispatchResult::Unhandled);
        table.set_enabled(42, true).unwrap();
        assert_eq!(table.dispatch(42), DispatchResult::Handled);
        assert_eq!(SEEN.load(Ordering::SeqCst), 42);
        table.unregister(42).unwrap();
        assert_eq!(table.dispatch(42), DispatchResult::Unhandled);
    }

    #[test]
    fn deferred_capacity_tracks_wraparound_and_rejects_overflow() {
        let mut queue = DeferredWorkQueue::new();
        assert_eq!(queue.remaining_capacity(), DEFERRED_CAPACITY);
        for value in 0..DEFERRED_CAPACITY as u64 {
            queue.enqueue(deferred_handler, value).unwrap();
        }
        assert_eq!(queue.remaining_capacity(), 0);
        assert_eq!(
            queue.enqueue(deferred_handler, 99),
            Err(WorkQueueError::Full)
        );
        assert_eq!(queue.pop().map(|item| item.1), Some(0));
        assert_eq!(queue.remaining_capacity(), 1);
        queue.enqueue(deferred_handler, 99).unwrap();
        for value in 1..DEFERRED_CAPACITY as u64 {
            assert_eq!(queue.pop().map(|item| item.1), Some(value));
        }
        assert_eq!(queue.pop().map(|item| item.1), Some(99));
        assert!(queue.is_empty());
        assert_eq!(queue.remaining_capacity(), DEFERRED_CAPACITY);
    }

    #[test]
    fn malformed_and_spurious_identifiers_are_rejected() {
        let mut table = InterruptTable::new();
        assert_eq!(table.register(1020, irq_handler), Err(IrqError::InvalidId));
        assert_eq!(
            table.register(u32::MAX, irq_handler),
            Err(IrqError::InvalidId)
        );
        assert_eq!(table.dispatch(1023), DispatchResult::Spurious);
        assert_eq!(table.dispatch(300), DispatchResult::Unhandled);
    }

    #[test]
    fn deferred_queue_is_bounded_and_runs_only_requested_budget() {
        let mut queue = DeferredWorkQueue::new();
        SEEN.store(0, Ordering::SeqCst);
        queue.enqueue(deferred_handler, 7).unwrap();
        queue.enqueue(deferred_handler, 9).unwrap();
        assert_eq!(queue.run_budget(1), 1);
        assert_eq!(SEEN.load(Ordering::SeqCst), 7);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.run_budget(8), 1);
        assert_eq!(SEEN.load(Ordering::SeqCst), 9);
    }
}
