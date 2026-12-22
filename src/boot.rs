//! Explicit boot handoff, physical-memory classification and per-CPU groundwork.
//! This module is deliberately allocation-free and does not enable secondary CPUs.

pub const PAGE_SIZE: u64 = 4096;
pub const MAX_BOOT_REGIONS: usize = 64;
pub const MAX_CPUS: usize = 8;
pub const MAX_DTB_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Architecture {
    Aarch64,
    Armv7A,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionLevel {
    El1,
    El2,
    Svc,
    Hyp,
    User,
    Other(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootError {
    MisalignedDtb,
    DtbOutsideRam,
    DtbTooLarge,
    DtbOverlapsImage,
    AddressOverflow,
    EmptyRegion,
    TooManyRegions,
    RegionOverlap,
    InvalidCpuId,
    TooManyCpus,
    UnsupportedExceptionLevel,
    InvalidCpuFeatures,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootHandoff {
    pub architecture: Architecture,
    pub entry_level: ExceptionLevel,
    pub dtb_address: u64,
    pub dtb_size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddressRange {
    pub start: u64,
    pub end: u64,
}

impl AddressRange {
    pub fn from_base_size(base: u64, size: u64) -> Result<Self, BootError> {
        if size == 0 {
            return Err(BootError::EmptyRegion);
        }
        let end = base.checked_add(size).ok_or(BootError::AddressOverflow)?;
        Ok(Self { start: base, end })
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }

    pub fn contains(self, other: Self) -> bool {
        self.start <= other.start && other.end <= self.end
    }
}

impl BootHandoff {
    /// Validate the DTB before the caller creates a raw slice from its address.
    pub fn validate_dtb(
        self,
        ram: AddressRange,
        image: AddressRange,
    ) -> Result<AddressRange, BootError> {
        if !self.dtb_address.is_multiple_of(8) {
            return Err(BootError::MisalignedDtb);
        }
        if self.dtb_size < 40 || self.dtb_size > MAX_DTB_BYTES {
            return Err(BootError::DtbTooLarge);
        }
        let dtb = AddressRange::from_base_size(self.dtb_address, self.dtb_size)?;
        if !ram.contains(dtb) {
            return Err(BootError::DtbOutsideRam);
        }
        if dtb.overlaps(image) {
            return Err(BootError::DtbOverlapsImage);
        }
        Ok(dtb)
    }

    pub fn validate_level(self) -> Result<(), BootError> {
        let supported = matches!(
            (self.architecture, self.entry_level),
            (
                Architecture::Aarch64,
                ExceptionLevel::El1 | ExceptionLevel::El2
            ) | (
                Architecture::Armv7A,
                ExceptionLevel::Svc | ExceptionLevel::Hyp
            )
        );
        if supported {
            Ok(())
        } else {
            Err(BootError::UnsupportedExceptionLevel)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionKind {
    UsableRam,
    ReservedRam,
    KernelImage,
    DeviceTree,
    Mmio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryRegion {
    pub range: AddressRange,
    pub kind: RegionKind,
}

pub struct MemoryHandoff {
    regions: [Option<MemoryRegion>; MAX_BOOT_REGIONS],
    len: usize,
}

impl MemoryHandoff {
    pub const fn new() -> Self {
        Self {
            regions: [None; MAX_BOOT_REGIONS],
            len: 0,
        }
    }

    pub fn push(&mut self, base: u64, size: u64, kind: RegionKind) -> Result<(), BootError> {
        let range = AddressRange::from_base_size(base, size)?;
        if self.len == MAX_BOOT_REGIONS {
            return Err(BootError::TooManyRegions);
        }
        if self.regions[..self.len].iter().flatten().any(|r| {
            r.range.overlaps(range)
                && !(kind != RegionKind::UsableRam
                    && r.kind == RegionKind::UsableRam
                    && r.range.contains(range))
        }) {
            return Err(BootError::RegionOverlap);
        }
        self.regions[self.len] = Some(MemoryRegion { range, kind });
        self.len += 1;
        Ok(())
    }

    pub fn iter(&self) -> impl Iterator<Item = &MemoryRegion> {
        self.regions[..self.len].iter().filter_map(Option::as_ref)
    }

    pub fn is_in_ram(&self, candidate: AddressRange) -> bool {
        self.iter()
            .any(|r| r.kind == RegionKind::UsableRam && r.range.contains(candidate))
    }

    /// True only if a candidate is in RAM and does not intersect any reserved overlay.
    pub fn is_usable(&self, candidate: AddressRange) -> bool {
        self.is_in_ram(candidate)
            && !self
                .iter()
                .any(|r| r.kind != RegionKind::UsableRam && r.range.overlaps(candidate))
    }
}

impl Default for MemoryHandoff {
    fn default() -> Self {
        Self::new()
    }
}

/// Cache-line-aligned per-CPU state. CPU0 is the only active CPU in K1.
#[repr(C, align(64))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerCpu {
    pub logical_id: u32,
    pub hardware_id: u64,
    pub online: bool,
    pub boot_cpu: bool,
    pub current_thread: usize,
    pub irq_depth: u32,
}

impl PerCpu {
    pub const fn boot(hardware_id: u64) -> Self {
        Self {
            logical_id: 0,
            hardware_id,
            online: true,
            boot_cpu: true,
            current_thread: 0,
            irq_depth: 0,
        }
    }

    pub const fn secondary(logical_id: u32, hardware_id: u64) -> Self {
        Self {
            logical_id,
            hardware_id,
            online: false,
            boot_cpu: false,
            current_thread: 0,
            irq_depth: 0,
        }
    }
}

/// Architectural feature facts are supplied by early CPU discovery; no feature is assumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuFeatures {
    pub el1_or_svc: bool,
    pub generic_timer: bool,
    pub mmu: bool,
    pub required_barriers: bool,
}

impl CpuFeatures {
    pub const fn kernel_minimum(self) -> bool {
        self.el1_or_svc && self.generic_timer && self.mmu && self.required_barriers
    }
}

/// K1 records the boot CPU and topology but deliberately never starts secondary CPUs.
pub const SMP_ENABLED: bool = false;

pub struct CpuTopology {
    cpus: [Option<PerCpu>; MAX_CPUS],
    len: usize,
}

impl CpuTopology {
    pub const fn new(boot_hardware_id: u64) -> Self {
        let mut cpus = [None; MAX_CPUS];
        cpus[0] = Some(PerCpu::boot(boot_hardware_id));
        Self { cpus, len: 1 }
    }

    pub fn add_secondary(&mut self, hardware_id: u64) -> Result<u32, BootError> {
        if self.cpus[..self.len]
            .iter()
            .flatten()
            .any(|cpu| cpu.hardware_id == hardware_id)
        {
            return Err(BootError::InvalidCpuId);
        }
        if self.len == MAX_CPUS {
            return Err(BootError::TooManyCpus);
        }
        let logical_id = self.len as u32;
        self.cpus[self.len] = Some(PerCpu::secondary(logical_id, hardware_id));
        self.len += 1;
        Ok(logical_id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &PerCpu> {
        self.cpus[..self.len].iter().filter_map(Option::as_ref)
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discontiguous_banks_preserve_the_hole() {
        let mut map = MemoryHandoff::new();
        map.push(0x4000_0000, 0x0200_0000, RegionKind::UsableRam)
            .unwrap();
        map.push(0x4400_0000, 0x0100_0000, RegionKind::UsableRam)
            .unwrap();

        let first = AddressRange::from_base_size(0x4000_1000, PAGE_SIZE).unwrap();
        let gap = AddressRange::from_base_size(0x4300_0000, PAGE_SIZE).unwrap();
        let second = AddressRange::from_base_size(0x4400_1000, PAGE_SIZE).unwrap();

        assert!(map.is_usable(first));
        assert!(!map.is_in_ram(gap));
        assert!(!map.is_usable(gap));
        assert!(map.is_usable(second));
    }

    #[test]
    fn reserved_overlay_is_not_allocatable_ram() {
        let mut map = MemoryHandoff::new();
        map.push(0x4000_0000, 0x0400_0000, RegionKind::UsableRam)
            .unwrap();
        map.push(0x4100_0000, 0x0020_0000, RegionKind::ReservedRam)
            .unwrap();

        let before = AddressRange::from_base_size(0x40ff_f000, PAGE_SIZE).unwrap();
        let reserved = AddressRange::from_base_size(0x4100_0000, PAGE_SIZE).unwrap();
        let after = AddressRange::from_base_size(0x4120_0000, PAGE_SIZE).unwrap();

        assert!(map.is_usable(before));
        assert!(map.is_in_ram(reserved));
        assert!(!map.is_usable(reserved));
        assert!(map.is_usable(after));
    }

    #[test]
    fn duplicate_and_overlapping_banks_are_rejected() {
        let mut map = MemoryHandoff::new();
        map.push(0x4000_0000, 0x0100_0000, RegionKind::UsableRam)
            .unwrap();
        assert_eq!(
            map.push(0x4000_0000, 0x0100_0000, RegionKind::UsableRam),
            Err(BootError::RegionOverlap)
        );
        assert_eq!(
            map.push(0x40f0_0000, 0x0020_0000, RegionKind::UsableRam),
            Err(BootError::RegionOverlap)
        );
    }

    #[test]
    fn region_end_overflow_is_rejected() {
        let mut map = MemoryHandoff::new();
        assert_eq!(
            map.push(u64::MAX - 0xfff, 0x2000, RegionKind::UsableRam),
            Err(BootError::AddressOverflow)
        );
    }
}
