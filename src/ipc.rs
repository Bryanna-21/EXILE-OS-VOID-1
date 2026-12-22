//! Fixed-capacity, allocation-free process message queues.
//!
//! Queue ownership and sender authorization are enforced by the kernel. This module only
//! provides the bounded ring-buffer primitive used by that policy layer.

pub const QUEUE_CAPACITY: usize = 4;
pub const MESSAGE_CAPACITY: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
    pub sender: u64,
    pub len: u8,
    pub bytes: [u8; MESSAGE_CAPACITY],
}

impl Message {
    pub const EMPTY: Self = Self {
        sender: 0,
        len: 0,
        bytes: [0; MESSAGE_CAPACITY],
    };

    pub fn new(sender: u64, payload: &[u8]) -> Option<Self> {
        if payload.is_empty() || payload.len() > MESSAGE_CAPACITY {
            return None;
        }
        let mut message = Self::EMPTY;
        message.sender = sender;
        message.len = payload.len() as u8;
        message.bytes[..payload.len()].copy_from_slice(payload);
        Some(message)
    }

    pub fn payload(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueError {
    Full,
}

pub struct Queue {
    slots: [Option<Message>; QUEUE_CAPACITY],
    head: usize,
    len: usize,
}

impl Queue {
    pub const fn new() -> Self {
        Self {
            slots: [None; QUEUE_CAPACITY],
            head: 0,
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn is_full(&self) -> bool {
        self.len == QUEUE_CAPACITY
    }

    pub fn enqueue(&mut self, message: Message) -> Result<(), QueueError> {
        if self.is_full() {
            return Err(QueueError::Full);
        }
        let tail = (self.head + self.len) % QUEUE_CAPACITY;
        self.slots[tail] = Some(message);
        self.len += 1;
        Ok(())
    }

    pub fn dequeue(&mut self) -> Option<Message> {
        if self.is_empty() {
            return None;
        }
        let message = self.slots[self.head].take();
        self.head = (self.head + 1) % QUEUE_CAPACITY;
        self.len -= 1;
        message
    }

    pub fn clear(&mut self) {
        self.slots = [None; QUEUE_CAPACITY];
        self.head = 0;
        self.len = 0;
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_and_wraparound() {
        let mut q = Queue::new();
        for value in 0..QUEUE_CAPACITY {
            q.enqueue(Message::new(7, &[value as u8 + 1]).unwrap())
                .unwrap();
        }
        assert!(q.is_full());
        assert_eq!(q.dequeue().unwrap().payload(), &[1]);
        q.enqueue(Message::new(8, &[9]).unwrap()).unwrap();
        assert_eq!(q.dequeue().unwrap().payload(), &[2]);
        assert_eq!(q.dequeue().unwrap().payload(), &[3]);
        assert_eq!(q.dequeue().unwrap().payload(), &[4]);
        assert_eq!(q.dequeue().unwrap().payload(), &[9]);
        assert!(q.is_empty());
    }

    #[test]
    fn rejects_overflow_and_invalid_message_lengths() {
        let mut q = Queue::new();
        for _ in 0..QUEUE_CAPACITY {
            q.enqueue(Message::new(1, &[1]).unwrap()).unwrap();
        }
        assert_eq!(
            q.enqueue(Message::new(1, &[2]).unwrap()),
            Err(QueueError::Full)
        );
        assert!(Message::new(1, &[]).is_none());
        assert!(Message::new(1, &[0; MESSAGE_CAPACITY + 1]).is_none());
    }

    #[test]
    fn clear_discards_all_pending_messages() {
        let mut q = Queue::new();
        q.enqueue(Message::new(1, &[1, 2, 3]).unwrap()).unwrap();
        q.clear();
        assert!(q.is_empty());
        assert_eq!(q.dequeue(), None);
    }
}
