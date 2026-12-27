//! Process-bound software driver sandbox policy.
//!
//! This layer binds a user process to one active device's registered MMIO/IRQ
//! claims and a direction-checked DMA descriptor domain. It is a mediation
//! primitive, not an IOMMU: hardware bus mastering is not constrained by it.
use crate::dma::{DmaAccess, DmaDirection, DmaDomain, DmaError, DmaMapping};
use crate::drivers::framework::{DeviceHandle, DeviceState, DriverError, DriverRegistry};

pub const MAX_SANDBOXED_DRIVERS: usize = 8;
const SLOT_BITS: u32 = 8;
const SLOT_MASK: u32 = (1 << SLOT_BITS) - 1;
const MAX_GENERATION: u32 = u32::MAX >> SLOT_BITS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxError {
    Invalid,
    Full,
    Stale,
    Unauthorized,
    InvalidState,
    Driver(DriverError),
    Dma(DmaError),
}

impl From<DriverError> for SandboxError {
    fn from(value: DriverError) -> Self {
        Self::Driver(value)
    }
}

impl From<DmaError> for SandboxError {
    fn from(value: DmaError) -> Self {
        Self::Dma(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SandboxHandle(u32);

impl SandboxHandle {
    fn new(slot: usize, generation: u32) -> Self {
        Self((generation << SLOT_BITS) | slot as u32)
    }

    fn parts(self) -> (usize, u32) {
        ((self.0 & SLOT_MASK) as usize, self.0 >> SLOT_BITS)
    }
}

#[derive(Clone, Copy)]
struct Assignment {
    process_id: u64,
    device: DeviceHandle,
    handle: SandboxHandle,
}

pub struct DriverSandbox {
    assignments: [Option<Assignment>; MAX_SANDBOXED_DRIVERS],
    generations: [u32; MAX_SANDBOXED_DRIVERS],
    dma: DmaDomain,
}

impl Default for DriverSandbox {
    fn default() -> Self {
        Self::new()
    }
}

impl DriverSandbox {
    pub const fn new() -> Self {
        Self {
            assignments: [None; MAX_SANDBOXED_DRIVERS],
            generations: [1; MAX_SANDBOXED_DRIVERS],
            dma: DmaDomain::new(),
        }
    }

    pub fn attach(
        &mut self,
        registry: &DriverRegistry,
        device: DeviceHandle,
        process_id: u64,
    ) -> Result<SandboxHandle, SandboxError> {
        if process_id == 0 {
            return Err(SandboxError::Invalid);
        }
        let snapshot = registry.snapshot(device)?;
        if snapshot.state != DeviceState::Active {
            return Err(SandboxError::InvalidState);
        }
        if self
            .assignments
            .iter()
            .flatten()
            .any(|entry| entry.process_id == process_id || entry.device == device)
        {
            return Err(SandboxError::Unauthorized);
        }
        let slot = self
            .assignments
            .iter()
            .position(Option::is_none)
            .ok_or(SandboxError::Full)?;
        let handle = SandboxHandle::new(slot, self.generations[slot].max(1));
        self.assignments[slot] = Some(Assignment {
            process_id,
            device,
            handle,
        });
        Ok(handle)
    }

    fn assignment(&self, handle: SandboxHandle) -> Result<(usize, Assignment), SandboxError> {
        let (slot, generation) = handle.parts();
        if slot >= MAX_SANDBOXED_DRIVERS || generation == 0 || self.generations[slot] != generation
        {
            return Err(SandboxError::Stale);
        }
        self.assignments[slot]
            .map(|assignment| (slot, assignment))
            .ok_or(SandboxError::Stale)
    }

    fn for_process(&self, process_id: u64) -> Result<Assignment, SandboxError> {
        if process_id == 0 {
            return Err(SandboxError::Invalid);
        }
        self.assignments
            .iter()
            .flatten()
            .find(|entry| entry.process_id == process_id)
            .copied()
            .ok_or(SandboxError::Unauthorized)
    }

    pub fn authorize_mmio(
        &self,
        registry: &DriverRegistry,
        process_id: u64,
        base: u64,
        length: u64,
    ) -> Result<(), SandboxError> {
        let assignment = self.for_process(process_id)?;
        registry.authorize_mmio(assignment.device, base, length)?;
        Ok(())
    }

    pub fn authorize_irq(
        &self,
        registry: &DriverRegistry,
        process_id: u64,
        irq: u32,
    ) -> Result<(), SandboxError> {
        let assignment = self.for_process(process_id)?;
        registry.authorize_irq(assignment.device, irq)?;
        Ok(())
    }

    /// Register a bounded DMA range for this process's assigned device.
    ///
    /// The returned mapping authorizes descriptor construction only. A platform
    /// IOMMU is still required to prevent a bus-mastering device from ignoring it.
    pub fn map_dma(
        &mut self,
        process_id: u64,
        base: u64,
        length: u64,
        direction: DmaDirection,
    ) -> Result<DmaMapping, SandboxError> {
        let assignment = self.for_process(process_id)?;
        self.dma
            .map(assignment.handle.0, base, length, direction)
            .map_err(Into::into)
    }

    pub fn authorize_dma(
        &self,
        process_id: u64,
        mapping: DmaMapping,
        address: u64,
        length: u64,
        access: DmaAccess,
    ) -> Result<(), SandboxError> {
        let assignment = self.for_process(process_id)?;
        self.dma
            .authorize(assignment.handle.0, mapping, address, length, access)
            .map_err(Into::into)
    }

    pub fn unmap_dma(&mut self, process_id: u64, mapping: DmaMapping) -> Result<(), SandboxError> {
        let assignment = self.for_process(process_id)?;
        self.dma
            .unmap(assignment.handle.0, mapping)
            .map_err(Into::into)
    }

    /// Revoke all DMA mappings and the device assignment for one process.
    pub fn detach(&mut self, process_id: u64) -> Result<usize, SandboxError> {
        if process_id == 0 {
            return Err(SandboxError::Invalid);
        }
        let (slot, assignment) = self
            .assignments
            .iter()
            .enumerate()
            .find_map(|(slot, entry)| {
                (*entry)
                    .filter(|assignment| assignment.process_id == process_id)
                    .map(|assignment| (slot, assignment))
            })
            .ok_or(SandboxError::Unauthorized)?;
        let revoked = self.dma.revoke_device(assignment.handle.0);
        self.assignments[slot] = None;
        self.generations[slot] = (self.generations[slot] % MAX_GENERATION) + 1;
        Ok(revoked)
    }

    pub fn assignment_count(&self) -> usize {
        self.assignments.iter().flatten().count()
    }

    pub fn validate_handle(&self, handle: SandboxHandle) -> Result<u64, SandboxError> {
        let (_, assignment) = self.assignment(handle)?;
        Ok(assignment.process_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::framework::{DeviceResources, DriverDescriptor};

    fn active_block(registry: &mut DriverRegistry) -> DeviceHandle {
        registry
            .register_driver(DriverDescriptor::new("test-block", None, 2))
            .unwrap();
        let device = registry
            .discover(
                1,
                2,
                DeviceResources {
                    mmio_base: 0x1000,
                    mmio_size: 0x200,
                    irq: Some(40),
                    irq_shared: false,
                },
            )
            .unwrap();
        registry.bind(device).unwrap();
        registry.begin_probe(device).unwrap();
        registry.activate(device).unwrap();
        device
    }

    #[test]
    fn sandbox_binds_process_to_only_its_claimed_resources() {
        let mut registry = DriverRegistry::new();
        let device = active_block(&mut registry);
        let mut sandbox = DriverSandbox::new();
        let handle = sandbox.attach(&registry, device, 0x101).unwrap();
        assert_eq!(sandbox.validate_handle(handle), Ok(0x101));
        assert_eq!(
            sandbox.authorize_mmio(&registry, 0x101, 0x1000, 0x100),
            Ok(())
        );
        assert_eq!(sandbox.authorize_irq(&registry, 0x101, 40), Ok(()));
        assert_eq!(
            sandbox.authorize_mmio(&registry, 0x101, 0x11ff, 2),
            Err(SandboxError::Driver(DriverError::UnauthorizedResource))
        );
        assert_eq!(
            sandbox.authorize_irq(&registry, 0x101, 41),
            Err(SandboxError::Driver(DriverError::UnauthorizedResource))
        );
        assert_eq!(
            sandbox.authorize_mmio(&registry, 0x102, 0x1000, 4),
            Err(SandboxError::Unauthorized)
        );
    }

    #[test]
    fn dma_direction_bounds_and_process_ownership_are_enforced() {
        let mut registry = DriverRegistry::new();
        let device = active_block(&mut registry);
        let mut sandbox = DriverSandbox::new();
        sandbox.attach(&registry, device, 0x101).unwrap();
        let mapping = sandbox
            .map_dma(0x101, 0x8000, 512, DmaDirection::ToDevice)
            .unwrap();
        assert_eq!(
            sandbox.authorize_dma(0x101, mapping, 0x8000, 512, DmaAccess::DeviceRead),
            Ok(())
        );
        assert_eq!(
            sandbox.authorize_dma(0x101, mapping, 0x8000, 1, DmaAccess::DeviceWrite),
            Err(SandboxError::Dma(DmaError::DirectionDenied))
        );
        assert_eq!(
            sandbox.authorize_dma(0x101, mapping, 0x81ff, 2, DmaAccess::DeviceRead),
            Err(SandboxError::Dma(DmaError::OutOfBounds))
        );
        assert_eq!(
            sandbox.authorize_dma(0x102, mapping, 0x8000, 1, DmaAccess::DeviceRead),
            Err(SandboxError::Unauthorized)
        );
    }

    #[test]
    fn detach_revokes_dma_and_stale_assignment_handles() {
        let mut registry = DriverRegistry::new();
        let device = active_block(&mut registry);
        let mut sandbox = DriverSandbox::new();
        let old = sandbox.attach(&registry, device, 0x101).unwrap();
        let mapping = sandbox
            .map_dma(0x101, 0x9000, 512, DmaDirection::FromDevice)
            .unwrap();
        assert_eq!(sandbox.detach(0x101), Ok(1));
        assert_eq!(sandbox.validate_handle(old), Err(SandboxError::Stale));
        let new = sandbox.attach(&registry, device, 0x101).unwrap();
        assert_ne!(old, new);
        assert_eq!(
            sandbox.authorize_dma(0x101, mapping, 0x9000, 1, DmaAccess::DeviceWrite),
            Err(SandboxError::Dma(DmaError::Stale))
        );
    }

    #[test]
    fn assignment_requires_active_device_and_unique_process() {
        let mut registry = DriverRegistry::new();
        registry
            .register_driver(DriverDescriptor::new("test-block", None, 2))
            .unwrap();
        let device = registry
            .discover(
                1,
                2,
                DeviceResources {
                    mmio_base: 0x1000,
                    mmio_size: 0x200,
                    irq: Some(40),
                    irq_shared: false,
                },
            )
            .unwrap();
        let mut sandbox = DriverSandbox::new();
        assert_eq!(
            sandbox.attach(&registry, device, 0x101),
            Err(SandboxError::InvalidState)
        );
        registry.bind(device).unwrap();
        registry.begin_probe(device).unwrap();
        registry.activate(device).unwrap();
        sandbox.attach(&registry, device, 0x101).unwrap();
        assert_eq!(
            sandbox.attach(&registry, device, 0x102),
            Err(SandboxError::Unauthorized)
        );
    }
}
