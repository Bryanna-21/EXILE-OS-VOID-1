//! Bounded software DMA authorization for kernel-owned device buffers.
//!
//! This domain validates every DMA address range placed in a device descriptor.
//! It is not an IOMMU: hardware bus mastering is still trusted to obey descriptors.

pub const MAX_DMA_REGIONS: usize = 8;
const SLOT_BITS: u32 = 8;
const SLOT_MASK: u32 = (1 << SLOT_BITS) - 1;
const MAX_GENERATION: u32 = u32::MAX >> SLOT_BITS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaDirection {
    ToDevice,
    FromDevice,
    Bidirectional,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaAccess {
    DeviceRead,
    DeviceWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaError {
    Invalid,
    Full,
    Stale,
    WrongDevice,
    OutOfBounds,
    DirectionDenied,
    ResourceConflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaMapping(u32);

impl DmaMapping {
    fn new(slot: usize, generation: u32) -> Self {
        Self((generation << SLOT_BITS) | slot as u32)
    }

    fn parts(self) -> (usize, u32) {
        ((self.0 & SLOT_MASK) as usize, self.0 >> SLOT_BITS)
    }
}

#[derive(Clone, Copy)]
struct Region {
    device: u32,
    base: u64,
    length: u64,
    direction: DmaDirection,
}

pub struct DmaDomain {
    regions: [Option<Region>; MAX_DMA_REGIONS],
    generations: [u32; MAX_DMA_REGIONS],
}

impl Default for DmaDomain {
    fn default() -> Self {
        Self::new()
    }
}

impl DmaDomain {
    pub const fn new() -> Self {
        Self {
            regions: [None; MAX_DMA_REGIONS],
            generations: [1; MAX_DMA_REGIONS],
        }
    }

    pub fn map(
        &mut self,
        device: u32,
        base: u64,
        length: u64,
        direction: DmaDirection,
    ) -> Result<DmaMapping, DmaError> {
        let end = base.checked_add(length).ok_or(DmaError::Invalid)?;
        if device == 0 || base == 0 || length == 0 || end <= base {
            return Err(DmaError::Invalid);
        }
        for region in self.regions.iter().flatten() {
            let other_end = region
                .base
                .checked_add(region.length)
                .ok_or(DmaError::Invalid)?;
            if base < other_end && region.base < end {
                return Err(DmaError::ResourceConflict);
            }
        }
        let slot = self
            .regions
            .iter()
            .position(Option::is_none)
            .ok_or(DmaError::Full)?;
        let generation = self.generations[slot].max(1);
        self.regions[slot] = Some(Region {
            device,
            base,
            length,
            direction,
        });
        Ok(DmaMapping::new(slot, generation))
    }

    fn region(&self, mapping: DmaMapping) -> Result<(usize, Region), DmaError> {
        let (slot, generation) = mapping.parts();
        if slot >= MAX_DMA_REGIONS || generation == 0 || self.generations[slot] != generation {
            return Err(DmaError::Stale);
        }
        self.regions[slot]
            .map(|region| (slot, region))
            .ok_or(DmaError::Stale)
    }

    pub fn authorize(
        &self,
        device: u32,
        mapping: DmaMapping,
        address: u64,
        length: u64,
        access: DmaAccess,
    ) -> Result<(), DmaError> {
        let (_, region) = self.region(mapping)?;
        if device == 0 || region.device != device {
            return Err(DmaError::WrongDevice);
        }
        let end = address.checked_add(length).ok_or(DmaError::OutOfBounds)?;
        let region_end = region
            .base
            .checked_add(region.length)
            .ok_or(DmaError::Invalid)?;
        if length == 0 || address < region.base || end > region_end {
            return Err(DmaError::OutOfBounds);
        }
        let allowed = matches!(
            (region.direction, access),
            (DmaDirection::ToDevice, DmaAccess::DeviceRead)
                | (DmaDirection::FromDevice, DmaAccess::DeviceWrite)
                | (DmaDirection::Bidirectional, _)
        );
        if !allowed {
            return Err(DmaError::DirectionDenied);
        }
        Ok(())
    }

    pub fn unmap(&mut self, device: u32, mapping: DmaMapping) -> Result<(), DmaError> {
        let (slot, region) = self.region(mapping)?;
        if region.device != device || device == 0 {
            return Err(DmaError::WrongDevice);
        }
        self.regions[slot] = None;
        self.generations[slot] = (self.generations[slot] % MAX_GENERATION) + 1;
        Ok(())
    }

    pub fn revoke_device(&mut self, device: u32) -> usize {
        if device == 0 {
            return 0;
        }
        let mut removed = 0;
        for slot in 0..MAX_DMA_REGIONS {
            if self.regions[slot].is_some_and(|region| region.device == device) {
                self.regions[slot] = None;
                self.generations[slot] = (self.generations[slot] % MAX_GENERATION) + 1;
                removed += 1;
            }
        }
        removed
    }

    pub fn region_count(&self) -> usize {
        self.regions.iter().flatten().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_access_is_bounded_by_mapping_and_direction() {
        let mut domain = DmaDomain::new();
        let to_device = domain.map(7, 0x1000, 512, DmaDirection::ToDevice).unwrap();
        assert_eq!(
            domain.authorize(7, to_device, 0x1000, 512, DmaAccess::DeviceRead),
            Ok(())
        );
        assert_eq!(
            domain.authorize(7, to_device, 0x1000, 1, DmaAccess::DeviceWrite),
            Err(DmaError::DirectionDenied)
        );
        assert_eq!(
            domain.authorize(7, to_device, 0x11ff, 2, DmaAccess::DeviceRead),
            Err(DmaError::OutOfBounds)
        );
        assert_eq!(
            domain.authorize(7, to_device, 0x0fff, 1, DmaAccess::DeviceRead),
            Err(DmaError::OutOfBounds)
        );
    }

    #[test]
    fn mappings_are_device_owned_and_generation_safe() {
        let mut domain = DmaDomain::new();
        let mapping = domain
            .map(7, 0x2000, 4096, DmaDirection::Bidirectional)
            .unwrap();
        assert_eq!(
            domain.authorize(8, mapping, 0x2000, 4, DmaAccess::DeviceRead),
            Err(DmaError::WrongDevice)
        );
        assert_eq!(domain.unmap(8, mapping), Err(DmaError::WrongDevice));
        domain.unmap(7, mapping).unwrap();
        assert_eq!(
            domain.authorize(7, mapping, 0x2000, 4, DmaAccess::DeviceRead),
            Err(DmaError::Stale)
        );
        let replacement = domain
            .map(7, 0x2000, 4096, DmaDirection::FromDevice)
            .unwrap();
        assert_ne!(mapping, replacement);
    }

    #[test]
    fn overlapping_and_overflowing_dma_ranges_are_rejected() {
        let mut domain = DmaDomain::new();
        domain
            .map(1, 0x4000, 0x1000, DmaDirection::Bidirectional)
            .unwrap();
        assert_eq!(
            domain.map(2, 0x4800, 0x1000, DmaDirection::ToDevice),
            Err(DmaError::ResourceConflict)
        );
        assert_eq!(
            domain.map(2, u64::MAX - 3, 8, DmaDirection::ToDevice),
            Err(DmaError::Invalid)
        );
    }

    #[test]
    fn device_revocation_invalidates_every_mapping() {
        let mut domain = DmaDomain::new();
        let first = domain.map(3, 0x8000, 128, DmaDirection::ToDevice).unwrap();
        let second = domain
            .map(3, 0x9000, 128, DmaDirection::FromDevice)
            .unwrap();
        assert_eq!(domain.revoke_device(3), 2);
        assert_eq!(domain.region_count(), 0);
        assert_eq!(
            domain.authorize(3, first, 0x8000, 1, DmaAccess::DeviceRead),
            Err(DmaError::Stale)
        );
        assert_eq!(
            domain.authorize(3, second, 0x9000, 1, DmaAccess::DeviceWrite),
            Err(DmaError::Stale)
        );
    }
}
