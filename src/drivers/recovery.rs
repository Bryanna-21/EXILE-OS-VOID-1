//! Bounded generation-safe device recovery policy.
//!
//! This module coordinates recovery state only. A concrete driver must still
//! provide transport reset, queue teardown/rebuild, and hardware validation.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceKey {
    pub slot: u16,
    pub generation: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultClass {
    Transient,
    Timeout,
    Fatal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryState {
    Active,
    Quiescing,
    ResetPending,
    Reinitializing,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryError {
    InvalidSlot,
    Occupied,
    UnknownDevice,
    StaleGeneration,
    InvalidState,
    RetryNotReady,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    key: Option<DeviceKey>,
    state: RecoveryState,
    attempts: u8,
    max_attempts: u8,
    retry_at: u64,
    last_fault: Option<FaultClass>,
}

impl Slot {
    const EMPTY: Self = Self {
        key: None,
        state: RecoveryState::Failed,
        attempts: 0,
        max_attempts: 0,
        retry_at: 0,
        last_fault: None,
    };
}

/// Fixed-capacity recovery coordinator. Generation checks prevent an old
/// timeout or completion from changing the state of a replacement device.
pub struct RecoveryController<const N: usize> {
    slots: [Slot; N],
}

impl<const N: usize> RecoveryController<N> {
    pub const fn new() -> Self {
        Self {
            slots: [Slot::EMPTY; N],
        }
    }

    pub fn register(&mut self, key: DeviceKey, max_attempts: u8) -> Result<(), RecoveryError> {
        let slot = self
            .slots
            .get_mut(key.slot as usize)
            .ok_or(RecoveryError::InvalidSlot)?;
        if slot.key.is_some() {
            return Err(RecoveryError::Occupied);
        }
        *slot = Slot {
            key: Some(key),
            state: RecoveryState::Active,
            attempts: 0,
            max_attempts,
            retry_at: 0,
            last_fault: None,
        };
        Ok(())
    }

    pub fn unregister(&mut self, key: DeviceKey) -> Result<(), RecoveryError> {
        let slot = self.find_mut(key)?;
        *slot = Slot::EMPTY;
        Ok(())
    }

    pub fn begin_fault(
        &mut self,
        key: DeviceKey,
        class: FaultClass,
        now: u64,
        backoff: u64,
    ) -> Result<RecoveryState, RecoveryError> {
        let slot = self.find_mut(key)?;
        if slot.state != RecoveryState::Active {
            return Err(RecoveryError::InvalidState);
        }
        slot.last_fault = Some(class);
        if class == FaultClass::Fatal || slot.max_attempts == 0 {
            slot.state = RecoveryState::Failed;
            return Ok(slot.state);
        }
        slot.retry_at = now.saturating_add(backoff);
        slot.state = RecoveryState::Quiescing;
        Ok(slot.state)
    }

    pub fn mark_quiesced(&mut self, key: DeviceKey) -> Result<(), RecoveryError> {
        let slot = self.find_mut(key)?;
        if slot.state != RecoveryState::Quiescing {
            return Err(RecoveryError::InvalidState);
        }
        slot.state = RecoveryState::ResetPending;
        Ok(())
    }

    pub fn begin_reset(&mut self, key: DeviceKey, now: u64) -> Result<(), RecoveryError> {
        let slot = self.find_mut(key)?;
        if slot.state != RecoveryState::ResetPending {
            return Err(RecoveryError::InvalidState);
        }
        if now < slot.retry_at {
            return Err(RecoveryError::RetryNotReady);
        }
        if slot.attempts >= slot.max_attempts {
            slot.state = RecoveryState::Failed;
            return Err(RecoveryError::InvalidState);
        }
        slot.attempts = slot.attempts.saturating_add(1);
        slot.state = RecoveryState::Reinitializing;
        Ok(())
    }

    pub fn finish_reset(
        &mut self,
        key: DeviceKey,
        success: bool,
        now: u64,
        backoff: u64,
    ) -> Result<RecoveryState, RecoveryError> {
        let slot = self.find_mut(key)?;
        if slot.state != RecoveryState::Reinitializing {
            return Err(RecoveryError::InvalidState);
        }
        if success {
            slot.state = RecoveryState::Active;
            slot.attempts = 0;
            slot.retry_at = 0;
            slot.last_fault = None;
        } else if slot.attempts >= slot.max_attempts {
            slot.state = RecoveryState::Failed;
        } else {
            slot.retry_at = now.saturating_add(backoff);
            slot.state = RecoveryState::ResetPending;
        }
        Ok(slot.state)
    }

    /// Permanently quarantine a device after quiesce or reinitialization fails.
    pub fn fail(&mut self, key: DeviceKey) -> Result<RecoveryState, RecoveryError> {
        let slot = self.find_mut(key)?;
        if slot.state == RecoveryState::Active || slot.state == RecoveryState::Failed {
            return Err(RecoveryError::InvalidState);
        }
        slot.state = RecoveryState::Failed;
        Ok(slot.state)
    }

    pub fn state(&self, key: DeviceKey) -> Result<RecoveryState, RecoveryError> {
        let slot = self.find(key)?;
        Ok(slot.state)
    }

    pub fn attempts(&self, key: DeviceKey) -> Result<u8, RecoveryError> {
        let slot = self.find(key)?;
        Ok(slot.attempts)
    }

    pub fn last_fault(&self, key: DeviceKey) -> Result<Option<FaultClass>, RecoveryError> {
        let slot = self.find(key)?;
        Ok(slot.last_fault)
    }

    fn find(&self, key: DeviceKey) -> Result<&Slot, RecoveryError> {
        let slot = self
            .slots
            .get(key.slot as usize)
            .ok_or(RecoveryError::InvalidSlot)?;
        match slot.key {
            Some(current) if current == key => Ok(slot),
            Some(_) => Err(RecoveryError::StaleGeneration),
            None => Err(RecoveryError::UnknownDevice),
        }
    }

    fn find_mut(&mut self, key: DeviceKey) -> Result<&mut Slot, RecoveryError> {
        let slot = self
            .slots
            .get_mut(key.slot as usize)
            .ok_or(RecoveryError::InvalidSlot)?;
        match slot.key {
            Some(current) if current == key => Ok(slot),
            Some(_) => Err(RecoveryError::StaleGeneration),
            None => Err(RecoveryError::UnknownDevice),
        }
    }
}

impl<const N: usize> Default for RecoveryController<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICE: DeviceKey = DeviceKey {
        slot: 0,
        generation: 7,
    };

    #[test]
    fn recovery_requires_quiesce_and_respects_backoff() {
        let mut recovery = RecoveryController::<2>::new();
        recovery.register(DEVICE, 2).unwrap();
        assert_eq!(
            recovery.begin_fault(DEVICE, FaultClass::Timeout, 100, 5),
            Ok(RecoveryState::Quiescing)
        );
        recovery.mark_quiesced(DEVICE).unwrap();
        assert_eq!(
            recovery.begin_reset(DEVICE, 104),
            Err(RecoveryError::RetryNotReady)
        );
        recovery.begin_reset(DEVICE, 105).unwrap();
        assert_eq!(
            recovery.finish_reset(DEVICE, true, 106, 5),
            Ok(RecoveryState::Active)
        );
        assert_eq!(recovery.attempts(DEVICE), Ok(0));
        assert_eq!(recovery.last_fault(DEVICE), Ok(None));
    }

    #[test]
    fn repeated_reset_failures_exhaust_the_retry_budget() {
        let mut recovery = RecoveryController::<1>::new();
        recovery.register(DEVICE, 1).unwrap();
        recovery
            .begin_fault(DEVICE, FaultClass::Transient, 0, 0)
            .unwrap();
        recovery.mark_quiesced(DEVICE).unwrap();
        recovery.begin_reset(DEVICE, 0).unwrap();
        assert_eq!(
            recovery.finish_reset(DEVICE, false, 1, 0),
            Ok(RecoveryState::Failed)
        );
        assert_eq!(
            recovery.begin_fault(DEVICE, FaultClass::Timeout, 2, 0),
            Err(RecoveryError::InvalidState)
        );
    }

    #[test]
    fn reset_retry_budget_counts_each_failed_reinitialization() {
        let mut recovery = RecoveryController::<1>::new();
        recovery.register(DEVICE, 2).unwrap();
        recovery
            .begin_fault(DEVICE, FaultClass::Timeout, 0, 0)
            .unwrap();
        recovery.mark_quiesced(DEVICE).unwrap();

        recovery.begin_reset(DEVICE, 0).unwrap();
        assert_eq!(
            recovery.finish_reset(DEVICE, false, 1, 0),
            Ok(RecoveryState::ResetPending)
        );
        assert_eq!(recovery.attempts(DEVICE), Ok(1));

        recovery.begin_reset(DEVICE, 1).unwrap();
        assert_eq!(
            recovery.finish_reset(DEVICE, false, 2, 0),
            Ok(RecoveryState::Failed)
        );
        assert_eq!(recovery.attempts(DEVICE), Ok(2));
    }

    #[test]
    fn stale_generation_cannot_mutate_replacement_device() {
        let mut recovery = RecoveryController::<1>::new();
        recovery.register(DEVICE, 2).unwrap();
        recovery.unregister(DEVICE).unwrap();
        let replacement = DeviceKey {
            slot: 0,
            generation: 8,
        };
        recovery.register(replacement, 2).unwrap();
        assert_eq!(
            recovery.begin_fault(DEVICE, FaultClass::Timeout, 0, 0),
            Err(RecoveryError::StaleGeneration)
        );
        assert_eq!(recovery.state(replacement), Ok(RecoveryState::Active));
    }

    #[test]
    fn failed_quiesce_quarantines_device_and_rejects_new_faults() {
        let mut recovery = RecoveryController::<1>::new();
        recovery.register(DEVICE, 2).unwrap();
        recovery
            .begin_fault(DEVICE, FaultClass::Timeout, 0, 0)
            .unwrap();
        assert_eq!(recovery.fail(DEVICE), Ok(RecoveryState::Failed));
        assert_eq!(
            recovery.begin_fault(DEVICE, FaultClass::Timeout, 1, 0),
            Err(RecoveryError::InvalidState)
        );
    }

    #[test]
    fn fatal_fault_fails_without_retry() {
        let mut recovery = RecoveryController::<1>::new();
        recovery.register(DEVICE, 3).unwrap();
        assert_eq!(
            recovery.begin_fault(DEVICE, FaultClass::Fatal, 0, 10),
            Ok(RecoveryState::Failed)
        );
        assert_eq!(recovery.attempts(DEVICE), Ok(0));
    }

    #[test]
    fn failure_of_one_device_does_not_change_another_device_slot() {
        let mut recovery = RecoveryController::<2>::new();
        let keyboard = DeviceKey {
            slot: 0,
            generation: 1,
        };
        let pointer = DeviceKey {
            slot: 1,
            generation: 1,
        };
        recovery.register(keyboard, 2).unwrap();
        recovery.register(pointer, 2).unwrap();

        recovery
            .begin_fault(keyboard, FaultClass::Transient, 0, 0)
            .unwrap();
        assert_eq!(recovery.fail(keyboard), Ok(RecoveryState::Failed));
        assert_eq!(recovery.state(pointer), Ok(RecoveryState::Active));

        recovery
            .begin_fault(pointer, FaultClass::Timeout, 1, 0)
            .unwrap();
        recovery.mark_quiesced(pointer).unwrap();
        recovery.begin_reset(pointer, 1).unwrap();
        assert_eq!(
            recovery.finish_reset(pointer, true, 2, 0),
            Ok(RecoveryState::Active)
        );
        assert_eq!(recovery.state(keyboard), Ok(RecoveryState::Failed));
    }
}
