//! Monotonic time conversion and bounded deadline scheduling.
//!
//! Counter samples must be taken from one architectural counter with a stable frequency.
//! Wrapping subtraction supports one counter wrap between samples.

pub const NANOS_PER_SECOND: u64 = 1_000_000_000;
pub const MAX_DEADLINES: usize = 32;

pub type DeadlineHandler = fn(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeError {
    ZeroFrequency,
    DeadlineCapacity,
    InvalidTimer,
    StaleTimer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerId {
    slot: u8,
    generation: u32,
}

#[derive(Clone, Copy)]
struct Deadline {
    id: TimerId,
    at_ns: u64,
    tag: u64,
    handler: Option<DeadlineHandler>,
}

pub struct Timekeeper {
    frequency: u64,
    last_counter: u64,
    nanoseconds: u64,
    remainder: u64,
}

impl Timekeeper {
    pub fn new(frequency: u64, initial_counter: u64) -> Result<Self, TimeError> {
        if frequency == 0 {
            return Err(TimeError::ZeroFrequency);
        }
        Ok(Self {
            frequency,
            last_counter: initial_counter,
            nanoseconds: 0,
            remainder: 0,
        })
    }

    pub fn update(&mut self, counter: u64) -> u64 {
        let delta = counter.wrapping_sub(self.last_counter);
        self.last_counter = counter;
        let scaled = (delta as u128) * (NANOS_PER_SECOND as u128) + self.remainder as u128;
        let elapsed = scaled / self.frequency as u128;
        self.remainder = (scaled % self.frequency as u128) as u64;
        self.nanoseconds = self
            .nanoseconds
            .saturating_add(elapsed.min(u64::MAX as u128) as u64);
        self.nanoseconds
    }

    pub const fn now_ns(&self) -> u64 {
        self.nanoseconds
    }

    pub const fn frequency(&self) -> u64 {
        self.frequency
    }
}

pub struct DeadlineQueue {
    entries: [Option<Deadline>; MAX_DEADLINES],
    generations: [u32; MAX_DEADLINES],
}

impl Default for DeadlineQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl DeadlineQueue {
    pub const fn new() -> Self {
        Self {
            entries: [None; MAX_DEADLINES],
            generations: [1; MAX_DEADLINES],
        }
    }

    pub fn schedule_at(&mut self, at_ns: u64, tag: u64) -> Result<TimerId, TimeError> {
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(TimeError::DeadlineCapacity)?;
        let id = TimerId {
            slot: slot as u8,
            generation: self.generations[slot].max(1),
        };
        self.entries[slot] = Some(Deadline {
            id,
            at_ns,
            tag,
            handler: None,
        });
        Ok(id)
    }

    /// Schedule a bounded callback to be queued by the timer interrupt and run later
    /// outside interrupt context. The callback itself must still be bounded.
    pub fn schedule_callback_at(
        &mut self,
        at_ns: u64,
        handler: DeadlineHandler,
        argument: u64,
    ) -> Result<TimerId, TimeError> {
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(TimeError::DeadlineCapacity)?;
        let id = TimerId {
            slot: slot as u8,
            generation: self.generations[slot].max(1),
        };
        self.entries[slot] = Some(Deadline {
            id,
            at_ns,
            tag: argument,
            handler: Some(handler),
        });
        Ok(id)
    }

    /// Remove the earliest expired callback, preserving plain tagged deadlines for polling.
    pub fn pop_expired_callback(&mut self, now_ns: u64) -> Option<(TimerId, DeadlineHandler, u64)> {
        let (slot, deadline) = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(slot, entry)| entry.map(|d| (slot, d)))
            .filter(|(_, d)| d.at_ns <= now_ns && d.handler.is_some())
            .min_by_key(|(_, d)| d.at_ns)?;
        self.entries[slot] = None;
        self.generations[slot] = self.generations[slot].wrapping_add(1).max(1);
        Some((deadline.id, deadline.handler?, deadline.tag))
    }

    pub fn cancel(&mut self, id: TimerId) -> Result<u64, TimeError> {
        let slot = id.slot as usize;
        if slot >= MAX_DEADLINES {
            return Err(TimeError::InvalidTimer);
        }
        let deadline = self.entries[slot].ok_or(TimeError::StaleTimer)?;
        if deadline.id != id {
            return Err(TimeError::StaleTimer);
        }
        self.entries[slot] = None;
        self.generations[slot] = self.generations[slot].wrapping_add(1).max(1);
        Ok(deadline.tag)
    }

    pub fn next_deadline(&self) -> Option<u64> {
        self.entries.iter().flatten().map(|d| d.at_ns).min()
    }

    pub fn next_callback_deadline(&self) -> Option<u64> {
        self.entries
            .iter()
            .flatten()
            .filter(|deadline| deadline.handler.is_some())
            .map(|deadline| deadline.at_ns)
            .min()
    }

    /// Earliest still-future deadline, regardless of whether it is polled or callback based.
    pub fn next_deadline_after(&self, now_ns: u64) -> Option<u64> {
        self.entries
            .iter()
            .flatten()
            .filter(|deadline| deadline.at_ns > now_ns)
            .map(|deadline| deadline.at_ns)
            .min()
    }

    pub fn pop_expired(&mut self, now_ns: u64) -> Option<(TimerId, u64)> {
        let (slot, deadline) = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(slot, entry)| entry.map(|d| (slot, d)))
            .filter(|(_, d)| d.at_ns <= now_ns && d.handler.is_none())
            .min_by_key(|(_, d)| d.at_ns)?;
        self.entries[slot] = None;
        self.generations[slot] = self.generations[slot].wrapping_add(1).max(1);
        Some((deadline.id, deadline.tag))
    }

    pub fn len(&self) -> usize {
        self.entries.iter().filter(|entry| entry.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timekeeper_converts_counter_and_preserves_fractional_ticks() {
        let mut clock = Timekeeper::new(3, 10).unwrap();
        assert_eq!(clock.update(11), 333_333_333);
        assert_eq!(clock.update(12), 666_666_666);
        assert_eq!(clock.update(13), 1_000_000_000);
    }

    #[test]
    fn timekeeper_handles_counter_wrap() {
        let mut clock = Timekeeper::new(1_000_000_000, u64::MAX - 1).unwrap();
        assert_eq!(clock.update(1), 3);
    }

    #[test]
    fn deadlines_expire_in_order_and_cancel_invalidates_ids() {
        let mut queue = DeadlineQueue::new();
        let later = queue.schedule_at(30, 3).unwrap();
        let earlier = queue.schedule_at(10, 1).unwrap();
        assert_eq!(queue.next_deadline(), Some(10));
        assert_eq!(queue.pop_expired(9), None);
        assert_eq!(queue.pop_expired(10), Some((earlier, 1)));
        assert_eq!(queue.cancel(later), Ok(3));
        assert_eq!(queue.cancel(later), Err(TimeError::StaleTimer));
        assert!(queue.is_empty());
    }

    static CALLBACK_VALUE: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

    fn record_deadline(value: u64) {
        CALLBACK_VALUE.store(value, core::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn callback_deadlines_are_expired_once_and_cancelled_generations_stay_stale() {
        CALLBACK_VALUE.store(0, core::sync::atomic::Ordering::SeqCst);
        let mut queue = DeadlineQueue::new();
        let id = queue
            .schedule_callback_at(25, record_deadline, 0xabc)
            .unwrap();
        assert_eq!(queue.pop_expired_callback(24), None);
        let (expired, handler, argument) = queue.pop_expired_callback(25).unwrap();
        assert_eq!(expired, id);
        handler(argument);
        assert_eq!(
            CALLBACK_VALUE.load(core::sync::atomic::Ordering::SeqCst),
            0xabc
        );
        assert_eq!(queue.pop_expired_callback(100), None);
        assert_eq!(queue.cancel(id), Err(TimeError::StaleTimer));
    }

    #[test]
    fn future_deadline_query_ignores_already_expired_entries() {
        let mut queue = DeadlineQueue::new();
        queue.schedule_at(10, 1).unwrap();
        queue.schedule_at(30, 2).unwrap();
        assert_eq!(queue.next_deadline_after(10), Some(30));
        assert_eq!(queue.pop_expired(10).map(|item| item.1), Some(1));
        assert_eq!(queue.next_deadline_after(10), Some(30));
        assert_eq!(queue.pop_expired(30).map(|item| item.1), Some(2));
        assert_eq!(queue.next_deadline_after(30), None);
    }

    #[test]
    fn deadline_capacity_is_bounded() {
        let mut queue = DeadlineQueue::new();
        for tag in 0..MAX_DEADLINES {
            queue.schedule_at(tag as u64, tag as u64).unwrap();
        }
        assert_eq!(queue.schedule_at(99, 99), Err(TimeError::DeadlineCapacity));
    }
}
