//! Bounded device registry and generic driver lifecycle for the single-CPU kernel.
//!
//! This layer owns discovery metadata and resource claims. Device-specific drivers retain
//! responsibility for MMIO access, DMA safety and hardware-specific recovery.
use crate::error::KernelError;

pub const MAX_DRIVERS: usize = 8;
pub const MAX_DEVICES: usize = 16;
const SLOT_BITS: u32 = 8;
const SLOT_MASK: u32 = (1 << SLOT_BITS) - 1;
const MAX_GENERATION: u32 = u32::MAX >> SLOT_BITS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverError {
    Full,
    InvalidResources,
    ResourceConflict,
    DuplicateDevice,
    DuplicateDriver,
    NoDriver,
    InvalidState,
    StaleHandle,
    UnauthorizedResource,
}

impl From<DriverError> for KernelError {
    fn from(value: DriverError) -> Self {
        match value {
            DriverError::Full => Self::NoSpace,
            DriverError::InvalidResources => Self::InvalidArgument,
            DriverError::ResourceConflict => Self::Busy,
            DriverError::DuplicateDevice | DriverError::DuplicateDriver => Self::AlreadyExists,
            DriverError::NoDriver => Self::NotFound,
            DriverError::InvalidState => Self::InvalidArgument,
            DriverError::StaleHandle => Self::BadDescriptor,
            DriverError::UnauthorizedResource => Self::PermissionDenied,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceResources {
    pub mmio_base: u64,
    pub mmio_size: u64,
    pub irq: Option<u32>,
    /// True only when the platform explicitly declares this IRQ shareable.
    pub irq_shared: bool,
}

impl DeviceResources {
    fn validate(self) -> Result<(), DriverError> {
        if self.mmio_base & 3 != 0
            || self.mmio_size < 0x100
            || self.mmio_base.checked_add(self.mmio_size).is_none()
            || self.irq.is_some_and(|irq| !(16..1020).contains(&irq))
            || (self.irq.is_none() && self.irq_shared)
        {
            return Err(DriverError::InvalidResources);
        }
        Ok(())
    }

    fn overlaps(self, other: Self) -> bool {
        let Some(end) = self.mmio_base.checked_add(self.mmio_size) else {
            return true;
        };
        let Some(other_end) = other.mmio_base.checked_add(other.mmio_size) else {
            return true;
        };
        self.mmio_base < other_end && other.mmio_base < end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverDescriptor {
    pub name: &'static str,
    pub vendor_id: Option<u32>,
    pub device_id: u32,
}

impl DriverDescriptor {
    pub const fn new(name: &'static str, vendor_id: Option<u32>, device_id: u32) -> Self {
        Self {
            name,
            vendor_id,
            device_id,
        }
    }

    fn matches(self, vendor_id: u32, device_id: u32) -> bool {
        self.device_id == device_id && self.vendor_id.is_none_or(|vendor| vendor == vendor_id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    Discovered,
    Bound,
    Probing,
    Active,
    Failed,
    Removing,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceHandle(u32);

impl DeviceHandle {
    fn new(slot: usize, generation: u32) -> Self {
        Self((generation << SLOT_BITS) | slot as u32)
    }

    fn parts(self) -> (usize, u32) {
        ((self.0 & SLOT_MASK) as usize, self.0 >> SLOT_BITS)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceSnapshot {
    pub handle: DeviceHandle,
    pub vendor_id: u32,
    pub device_id: u32,
    pub resources: DeviceResources,
    pub state: DeviceState,
    pub driver_name: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct DeviceRecord {
    vendor_id: u32,
    device_id: u32,
    resources: DeviceResources,
    state: DeviceState,
    driver_slot: Option<usize>,
}

pub struct DriverRegistry {
    drivers: [Option<DriverDescriptor>; MAX_DRIVERS],
    devices: [Option<DeviceRecord>; MAX_DEVICES],
    generations: [u32; MAX_DEVICES],
}

impl Default for DriverRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl DriverRegistry {
    pub const fn new() -> Self {
        Self {
            drivers: [None; MAX_DRIVERS],
            devices: [None; MAX_DEVICES],
            generations: [1; MAX_DEVICES],
        }
    }

    pub fn register_driver(&mut self, descriptor: DriverDescriptor) -> Result<usize, DriverError> {
        if descriptor.name.is_empty() || descriptor.device_id == 0 {
            return Err(DriverError::InvalidResources);
        }
        if self
            .drivers
            .iter()
            .flatten()
            .any(|driver| driver.name == descriptor.name)
        {
            return Err(DriverError::DuplicateDriver);
        }
        let slot = self
            .drivers
            .iter()
            .position(Option::is_none)
            .ok_or(DriverError::Full)?;
        self.drivers[slot] = Some(descriptor);
        Ok(slot)
    }

    pub fn discover(
        &mut self,
        vendor_id: u32,
        device_id: u32,
        resources: DeviceResources,
    ) -> Result<DeviceHandle, DriverError> {
        resources.validate()?;
        for record in self.devices.iter().flatten() {
            if record.state == DeviceState::Removed {
                continue;
            }
            if record.resources.mmio_base == resources.mmio_base {
                return Err(DriverError::DuplicateDevice);
            }
            if record.resources.overlaps(resources) {
                return Err(DriverError::ResourceConflict);
            }
            if let (Some(left), Some(right)) = (record.resources.irq, resources.irq) {
                if left == right && !(record.resources.irq_shared && resources.irq_shared) {
                    return Err(DriverError::ResourceConflict);
                }
            }
        }
        let slot = self
            .devices
            .iter()
            .position(|record| record.is_none_or(|r| r.state == DeviceState::Removed))
            .ok_or(DriverError::Full)?;
        if self.devices[slot].is_some() {
            self.generations[slot] = (self.generations[slot] % MAX_GENERATION) + 1;
        }
        let handle = DeviceHandle::new(slot, self.generations[slot]);
        self.devices[slot] = Some(DeviceRecord {
            vendor_id,
            device_id,
            resources,
            state: DeviceState::Discovered,
            driver_slot: None,
        });
        Ok(handle)
    }

    fn record(&self, handle: DeviceHandle) -> Result<(usize, DeviceRecord), DriverError> {
        let (slot, generation) = handle.parts();
        if slot >= MAX_DEVICES || generation == 0 || self.generations[slot] != generation {
            return Err(DriverError::StaleHandle);
        }
        self.devices[slot]
            .map(|record| (slot, record))
            .ok_or(DriverError::StaleHandle)
    }

    fn record_mut(&mut self, handle: DeviceHandle) -> Result<&mut DeviceRecord, DriverError> {
        let (slot, generation) = handle.parts();
        if slot >= MAX_DEVICES || generation == 0 || self.generations[slot] != generation {
            return Err(DriverError::StaleHandle);
        }
        self.devices[slot].as_mut().ok_or(DriverError::StaleHandle)
    }

    pub fn bind(&mut self, handle: DeviceHandle) -> Result<&'static str, DriverError> {
        let (slot, record) = self.record(handle)?;
        if record.state != DeviceState::Discovered {
            return Err(DriverError::InvalidState);
        }
        let driver_slot = self
            .drivers
            .iter()
            .position(|candidate| {
                candidate.is_some_and(|driver| driver.matches(record.vendor_id, record.device_id))
            })
            .ok_or(DriverError::NoDriver)?;
        let driver = self.drivers[driver_slot].ok_or(DriverError::NoDriver)?;
        let target = self.devices[slot]
            .as_mut()
            .ok_or(DriverError::StaleHandle)?;
        target.driver_slot = Some(driver_slot);
        target.state = DeviceState::Bound;
        Ok(driver.name)
    }

    pub fn begin_probe(&mut self, handle: DeviceHandle) -> Result<(), DriverError> {
        let record = self.record_mut(handle)?;
        if record.state != DeviceState::Bound || record.driver_slot.is_none() {
            return Err(DriverError::InvalidState);
        }
        record.state = DeviceState::Probing;
        Ok(())
    }

    pub fn activate(&mut self, handle: DeviceHandle) -> Result<(), DriverError> {
        let record = self.record_mut(handle)?;
        if record.state != DeviceState::Probing {
            return Err(DriverError::InvalidState);
        }
        record.state = DeviceState::Active;
        Ok(())
    }

    pub fn fail_probe(&mut self, handle: DeviceHandle) -> Result<(), DriverError> {
        let record = self.record_mut(handle)?;
        if record.state != DeviceState::Probing {
            return Err(DriverError::InvalidState);
        }
        record.state = DeviceState::Failed;
        Ok(())
    }

    pub fn begin_remove(&mut self, handle: DeviceHandle) -> Result<(), DriverError> {
        let record = self.record_mut(handle)?;
        if !matches!(
            record.state,
            DeviceState::Bound | DeviceState::Active | DeviceState::Failed
        ) {
            return Err(DriverError::InvalidState);
        }
        record.state = DeviceState::Removing;
        Ok(())
    }

    pub fn finish_remove(&mut self, handle: DeviceHandle) -> Result<(), DriverError> {
        let record = self.record_mut(handle)?;
        if record.state != DeviceState::Removing {
            return Err(DriverError::InvalidState);
        }
        record.state = DeviceState::Removed;
        record.driver_slot = None;
        Ok(())
    }

    /// Authorize an MMIO subrange only while this device is probing or active.
    pub fn authorize_mmio(
        &self,
        handle: DeviceHandle,
        base: u64,
        length: u64,
    ) -> Result<(), DriverError> {
        let (_, record) = self.record(handle)?;
        if !matches!(record.state, DeviceState::Probing | DeviceState::Active) {
            return Err(DriverError::InvalidState);
        }
        let requested_end = base
            .checked_add(length)
            .ok_or(DriverError::UnauthorizedResource)?;
        let owned_end = record
            .resources
            .mmio_base
            .checked_add(record.resources.mmio_size)
            .ok_or(DriverError::InvalidResources)?;
        if length == 0 || base < record.resources.mmio_base || requested_end > owned_end {
            return Err(DriverError::UnauthorizedResource);
        }
        Ok(())
    }

    /// Authorize an interrupt only when it is part of this device's exclusive resource claim.
    pub fn authorize_irq(&self, handle: DeviceHandle, irq: u32) -> Result<(), DriverError> {
        let (_, record) = self.record(handle)?;
        if !matches!(record.state, DeviceState::Probing | DeviceState::Active) {
            return Err(DriverError::InvalidState);
        }
        if record.resources.irq != Some(irq) {
            return Err(DriverError::UnauthorizedResource);
        }
        Ok(())
    }

    pub fn snapshot(&self, handle: DeviceHandle) -> Result<DeviceSnapshot, DriverError> {
        let (_, record) = self.record(handle)?;
        let driver_name = record
            .driver_slot
            .and_then(|slot| self.drivers.get(slot).copied().flatten())
            .map(|driver| driver.name);
        Ok(DeviceSnapshot {
            handle,
            vendor_id: record.vendor_id,
            device_id: record.device_id,
            resources: record.resources,
            state: record.state,
            driver_name,
        })
    }

    pub fn active_count(&self) -> usize {
        self.devices
            .iter()
            .flatten()
            .filter(|record| record.state == DeviceState::Active)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resources(base: u64, irq: u32) -> DeviceResources {
        DeviceResources {
            mmio_base: base,
            mmio_size: 0x200,
            irq: Some(irq),
            irq_shared: false,
        }
    }

    #[test]
    fn matches_binds_and_tracks_driver_lifecycle() {
        let mut registry = DriverRegistry::new();
        registry
            .register_driver(DriverDescriptor::new("virtio-block", None, 2))
            .unwrap();
        let handle = registry
            .discover(0x554d_4551, 2, resources(0x0a00_0000, 32))
            .unwrap();
        assert_eq!(registry.bind(handle), Ok("virtio-block"));
        assert_eq!(registry.snapshot(handle).unwrap().state, DeviceState::Bound);
        registry.begin_probe(handle).unwrap();
        assert_eq!(
            registry.snapshot(handle).unwrap().state,
            DeviceState::Probing
        );
        registry.activate(handle).unwrap();
        assert_eq!(registry.active_count(), 1);
        registry.begin_remove(handle).unwrap();
        registry.finish_remove(handle).unwrap();
        assert_eq!(
            registry.snapshot(handle).unwrap().state,
            DeviceState::Removed
        );
        assert_eq!(registry.active_count(), 0);
    }

    #[test]
    fn resource_claims_reject_overlap_duplicate_irq_and_invalid_ranges() {
        let mut registry = DriverRegistry::new();
        registry.discover(1, 2, resources(0x1000, 40)).unwrap();
        assert_eq!(
            registry.discover(1, 3, resources(0x1100, 41)),
            Err(DriverError::ResourceConflict)
        );
        assert_eq!(
            registry.discover(1, 3, resources(0x2000, 40)),
            Err(DriverError::ResourceConflict)
        );
        assert_eq!(
            registry.discover(
                1,
                3,
                DeviceResources {
                    mmio_base: 0x3001,
                    mmio_size: 0x200,
                    irq: None,
                    irq_shared: false,
                }
            ),
            Err(DriverError::InvalidResources)
        );
    }

    #[test]
    fn stale_handles_and_failed_probe_cleanup_are_generation_safe() {
        let mut registry = DriverRegistry::new();
        registry
            .register_driver(DriverDescriptor::new("virtio-block", None, 2))
            .unwrap();
        let old = registry.discover(1, 2, resources(0x1000, 40)).unwrap();
        registry.bind(old).unwrap();
        registry.begin_probe(old).unwrap();
        registry.fail_probe(old).unwrap();
        registry.begin_remove(old).unwrap();
        registry.finish_remove(old).unwrap();
        let fresh = registry.discover(1, 2, resources(0x1000, 40)).unwrap();
        assert_ne!(old, fresh);
        assert_eq!(registry.snapshot(old), Err(DriverError::StaleHandle));
        assert_eq!(registry.bind(fresh), Ok("virtio-block"));
    }

    #[test]
    fn unmatched_devices_remain_discovered_and_driver_slots_are_bounded() {
        let mut registry = DriverRegistry::new();
        let handle = registry.discover(1, 1, resources(0x1000, 40)).unwrap();
        assert_eq!(registry.bind(handle), Err(DriverError::NoDriver));
        assert_eq!(
            registry.snapshot(handle).unwrap().state,
            DeviceState::Discovered
        );
        let mut full = DriverRegistry::new();
        let names = ["d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7"];
        for (slot, name) in names.iter().enumerate() {
            full.register_driver(DriverDescriptor::new(name, None, slot as u32 + 1))
                .unwrap();
        }
        assert_eq!(
            full.register_driver(DriverDescriptor::new("overflow", None, 99)),
            Err(DriverError::Full)
        );
    }
    #[test]
    fn shared_interrupt_claims_require_both_devices_to_opt_in() {
        let mut registry = DriverRegistry::new();
        let shared = DeviceResources {
            mmio_base: 0x1000,
            mmio_size: 0x200,
            irq: Some(44),
            irq_shared: true,
        };
        registry.discover(1, 2, shared).unwrap();
        assert_eq!(
            registry
                .discover(
                    1,
                    3,
                    DeviceResources {
                        mmio_base: 0x2000,
                        irq_shared: false,
                        ..shared
                    }
                )
                .unwrap_err(),
            DriverError::ResourceConflict
        );
        let second = DeviceResources {
            mmio_base: 0x2000,
            ..shared
        };
        assert!(registry.discover(1, 3, second).is_ok());
        assert_eq!(
            registry.discover(
                1,
                4,
                DeviceResources {
                    mmio_base: 0x3000,
                    mmio_size: 0x200,
                    irq: Some(44),
                    irq_shared: false,
                }
            ),
            Err(DriverError::ResourceConflict)
        );
    }

    #[test]
    fn mmio_and_irq_authorization_are_bound_to_the_probing_device() {
        let mut registry = DriverRegistry::new();
        registry
            .register_driver(DriverDescriptor::new("virtio-block", None, 2))
            .unwrap();
        let first = registry.discover(1, 2, resources(0x1000, 40)).unwrap();
        let second = registry.discover(1, 3, resources(0x3000, 41)).unwrap();
        assert_eq!(
            registry.authorize_mmio(first, 0x1000, 4),
            Err(DriverError::InvalidState)
        );
        registry.bind(first).unwrap();
        registry.begin_probe(first).unwrap();
        assert_eq!(registry.authorize_mmio(first, 0x1000, 0x200), Ok(()));
        assert_eq!(
            registry.authorize_mmio(first, 0x1100, 0x200),
            Err(DriverError::UnauthorizedResource)
        );
        assert_eq!(
            registry.authorize_mmio(first, 0x0fff, 4),
            Err(DriverError::UnauthorizedResource)
        );
        assert_eq!(
            registry.authorize_mmio(first, u64::MAX - 1, 8),
            Err(DriverError::UnauthorizedResource)
        );
        assert_eq!(registry.authorize_irq(first, 40), Ok(()));
        assert_eq!(
            registry.authorize_irq(first, 41),
            Err(DriverError::UnauthorizedResource)
        );
        assert_eq!(
            registry.authorize_mmio(second, 0x1000, 4),
            Err(DriverError::InvalidState)
        );
    }

    #[test]
    fn device_registry_capacity_is_bounded() {
        let mut registry = DriverRegistry::new();
        for slot in 0..MAX_DEVICES {
            registry
                .discover(
                    1,
                    slot as u32 + 1,
                    resources(0x1000 + slot as u64 * 0x1000, 32 + slot as u32),
                )
                .unwrap();
        }
        assert_eq!(
            registry.discover(1, 99, resources(0x20_000, 99)),
            Err(DriverError::Full)
        );
    }
}
