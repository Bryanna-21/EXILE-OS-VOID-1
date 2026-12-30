//! Bounded flattened-device-tree reader. Every access is range-checked; malformed
//! input yields an error, never a panic or an out-of-range read.

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum FdtError {
    TooSmall,
    BadMagic,
    BadHeader,
    BadMemoryReg,
    BadGicReg(u32, u32, usize),
    BadPropertyName,
    Truncated,
    BadToken,
    NoMemory,
    BadVersion,
    OverlappingBlocks,
    BadNesting,
    TooManyRegions,
    AddressOverflow,
    TooManyCpus,
    UnmappedBusAddress,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum PsciConduit {
    Hvc,
    Smc,
    Absent,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum GicKind {
    None,
    V2 { dist: u64, cpu: u64 },
    V3Unsupported,
}

pub const MAX_VIRTIO_MMIO: usize = 8;
pub const MAX_MEMORY_BANKS: usize = 8;
pub const MAX_RESERVED_REGIONS: usize = 32;
pub const MAX_CPUS: usize = 8;
pub const MAX_MMIO_REGIONS: usize = 16;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct MemoryRegion {
    pub base: u64,
    pub size: u64,
}

impl MemoryRegion {
    pub fn end(self) -> Option<u64> {
        self.base.checked_add(self.size)
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct InterruptController {
    pub phandle: u32,
    pub interrupt_cells: u32,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct BusRange {
    child_base: u64,
    parent_base: u64,
    size: u64,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct VirtioMmio {
    pub base: u64,
    pub size: u64,
    pub irq: Option<u32>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct BootInfo {
    pub mem_base: u64,
    pub mem_size: u64,
    pub memory_banks: [Option<MemoryRegion>; MAX_MEMORY_BANKS],
    pub memory_count: usize,
    pub reserved_regions: [Option<MemoryRegion>; MAX_RESERVED_REGIONS],
    pub reserved_count: usize,
    pub mmio_regions: [Option<MemoryRegion>; MAX_MMIO_REGIONS],
    pub mmio_count: usize,
    pub cpus: u32,
    pub cpu_hardware_ids: [Option<u64>; MAX_CPUS],
    pub cpu_id_count: usize,
    pub psci: PsciConduit,
    pub gic: GicKind,
    pub interrupt_controller: Option<InterruptController>,
    pub uart_base: Option<u64>,
    pub virtio: [Option<VirtioMmio>; MAX_VIRTIO_MMIO],
    pub virtio_count: usize,
    pub total_size: u32,
}

const MAGIC: u32 = 0xd00d_feed;
const BEGIN_NODE: u32 = 1;
const END_NODE: u32 = 2;
const PROP: u32 = 3;
const NOP: u32 = 4;
const END: u32 = 9;

fn be32(b: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let s = b.get(off..end)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn cells(b: &[u8], n: u32) -> Option<(u64, usize)> {
    if n == 0 || n > 2 {
        return None;
    }
    let mut v = 0u64;
    for i in 0..n as usize {
        v = (v << 32) | be32(b, i * 4)? as u64;
    }
    Some((v, n as usize * 4))
}

fn translate_bus_path(
    mut address: u64,
    size: u64,
    parent_depth: usize,
    ranges: &[[Option<BusRange>; 8]; 64],
    counts: &[usize; 64],
    present: &[bool; 64],
    identity: &[bool; 64],
) -> Result<u64, FdtError> {
    for depth in (2..=parent_depth).rev() {
        let index = depth - 1;
        if !present[index] {
            return Err(FdtError::UnmappedBusAddress);
        }
        if !identity[index] {
            address = translate_bus_range(address, size, &ranges[index], counts[index])?;
        }
    }
    Ok(address)
}

fn translate_bus_range(
    address: u64,
    size: u64,
    ranges: &[Option<BusRange>; 8],
    count: usize,
) -> Result<u64, FdtError> {
    let end = address.checked_add(size).ok_or(FdtError::AddressOverflow)?;
    for range in ranges.iter().take(count).flatten() {
        let child_end = range
            .child_base
            .checked_add(range.size)
            .ok_or(FdtError::AddressOverflow)?;
        if address >= range.child_base && end <= child_end {
            return range
                .parent_base
                .checked_add(address - range.child_base)
                .ok_or(FdtError::AddressOverflow);
        }
    }
    Err(FdtError::UnmappedBusAddress)
}

pub fn validate_mmio_regions(
    regions: &[Option<MemoryRegion>; MAX_MMIO_REGIONS],
    count: usize,
    memory: &[Option<MemoryRegion>; MAX_MEMORY_BANKS],
    memory_count: usize,
    reserved: &[Option<MemoryRegion>; MAX_RESERVED_REGIONS],
    reserved_count: usize,
) -> Result<(), FdtError> {
    if count > MAX_MMIO_REGIONS
        || memory_count > MAX_MEMORY_BANKS
        || reserved_count > MAX_RESERVED_REGIONS
    {
        return Err(FdtError::TooManyRegions);
    }
    for (index, region) in regions.iter().take(count).flatten().enumerate() {
        let end = region.end().ok_or(FdtError::AddressOverflow)?;
        if region.size == 0 {
            return Err(FdtError::AddressOverflow);
        }
        for other in regions.iter().take(count).flatten().skip(index + 1) {
            let other_end = other.end().ok_or(FdtError::AddressOverflow)?;
            if region.base < other_end && other.base < end {
                return Err(FdtError::OverlappingBlocks);
            }
        }
        for ram in memory.iter().take(memory_count).flatten() {
            let ram_end = ram.end().ok_or(FdtError::AddressOverflow)?;
            if region.base < ram_end && ram.base < end {
                return Err(FdtError::OverlappingBlocks);
            }
        }
        for held in reserved.iter().take(reserved_count).flatten() {
            let held_end = held.end().ok_or(FdtError::AddressOverflow)?;
            if region.base < held_end && held.base < end {
                return Err(FdtError::OverlappingBlocks);
            }
        }
    }
    Ok(())
}

fn one_cell(data: &[u8]) -> Option<u32> {
    if data.len() == 4 { be32(data, 0) } else { None }
}

fn be64(b: &[u8], off: usize) -> Option<u64> {
    Some(((be32(b, off)? as u64) << 32) | be32(b, off.checked_add(4)?)? as u64)
}

fn cstr(b: &[u8], off: usize) -> Option<&[u8]> {
    let tail = b.get(off..)?;
    let n = tail.iter().position(|&c| c == 0)?;
    Some(&tail[..n])
}

fn valid_string_list(data: &[u8]) -> bool {
    !data.is_empty()
        && data.last() == Some(&0)
        && data[..data.len() - 1]
            .split(|&c| c == 0)
            .all(|s| !s.is_empty())
}

fn has_compat(data: &[u8], want: &[u8]) -> bool {
    valid_string_list(data) && data.split(|&c| c == 0).any(|s| s == want)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Top {
    Other,
    Memory,
    Psci,
    Cpus,
    Intc,
    Soc,
    Device,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeviceKind {
    Pl011,
    VirtioMmio,
}

#[derive(Clone, Copy)]
struct PendingDevice {
    kind: Option<DeviceKind>,
    reg: [u8; 128],
    reg_len: usize,
    irq: Option<u32>,
    interrupt_parent: Option<u32>,
    enabled: bool,
}

impl PendingDevice {
    const EMPTY: Self = Self {
        kind: None,
        reg: [0; 128],
        reg_len: 0,
        irq: None,
        interrupt_parent: None,
        enabled: true,
    };
}

/// Parse `blob` (the bytes at the DTB pointer, at least `totalsize` long).
pub fn parse(blob: &[u8]) -> Result<BootInfo, FdtError> {
    if blob.len() < 40 {
        return Err(FdtError::TooSmall);
    }
    if be32(blob, 0) != Some(MAGIC) {
        return Err(FdtError::BadMagic);
    }
    let total = be32(blob, 4).ok_or(FdtError::TooSmall)? as usize;
    if total < 40 || total > blob.len() {
        return Err(FdtError::BadHeader);
    }
    let off_struct = be32(blob, 8).ok_or(FdtError::BadHeader)? as usize;
    let off_strings = be32(blob, 12).ok_or(FdtError::BadHeader)? as usize;
    let sz_strings = be32(blob, 32).ok_or(FdtError::BadHeader)? as usize;
    let declared_sz_struct = be32(blob, 36).ok_or(FdtError::BadHeader)? as usize;
    let off_reserve = be32(blob, 16).ok_or(FdtError::BadHeader)? as usize;
    let version = be32(blob, 20).ok_or(FdtError::BadHeader)?;
    let last_compatible = be32(blob, 24).ok_or(FdtError::BadHeader)?;
    if !(16..=17).contains(&version) || last_compatible > version || last_compatible > 17 {
        return Err(FdtError::BadVersion);
    }
    let sz_struct = if version >= 17 {
        declared_sz_struct
    } else {
        off_strings
            .checked_sub(off_struct)
            .ok_or(FdtError::BadHeader)?
    };
    let st_end = off_struct
        .checked_add(sz_struct)
        .ok_or(FdtError::BadHeader)?;
    let sr_end = off_strings
        .checked_add(sz_strings)
        .ok_or(FdtError::BadHeader)?;
    if off_struct < 40
        || off_strings < 40
        || off_reserve < 40
        || st_end > total
        || sr_end > total
        || !off_struct.is_multiple_of(4)
        || !off_reserve.is_multiple_of(8)
    {
        return Err(FdtError::BadHeader);
    }
    let overlaps = |a: usize, ae: usize, b: usize, be: usize| a < be && b < ae;
    if overlaps(off_struct, st_end, off_strings, sr_end) {
        return Err(FdtError::OverlappingBlocks);
    }
    let mut reserved_regions = [None; MAX_RESERVED_REGIONS];
    let mut reserved_count = 0usize;
    let mut mmio_regions = [None; MAX_MMIO_REGIONS];
    let mut mmio_count = 0usize;
    let mut reserve_pos = off_reserve;
    let reserve_end;
    loop {
        let pair_end = reserve_pos.checked_add(16).ok_or(FdtError::BadHeader)?;
        if pair_end > total {
            return Err(FdtError::BadHeader);
        }
        let address = be64(blob, reserve_pos).ok_or(FdtError::BadHeader)?;
        let size = be64(blob, reserve_pos.checked_add(8).ok_or(FdtError::BadHeader)?)
            .ok_or(FdtError::BadHeader)?;
        reserve_pos = pair_end;
        if address == 0 && size == 0 {
            reserve_end = reserve_pos;
            break;
        }
        if size == 0 || address.checked_add(size).is_none() {
            return Err(FdtError::AddressOverflow);
        }
        if reserved_count == MAX_RESERVED_REGIONS {
            return Err(FdtError::TooManyRegions);
        }
        reserved_regions[reserved_count] = Some(MemoryRegion {
            base: address,
            size,
        });
        reserved_count += 1;
    }
    if reserve_end > total
        || overlaps(off_reserve, reserve_end, off_struct, st_end)
        || overlaps(off_reserve, reserve_end, off_strings, sr_end)
    {
        return Err(FdtError::OverlappingBlocks);
    }
    let st = &blob[off_struct..st_end];
    let strs = &blob[off_strings..sr_end];

    let (mut addr_cells, mut size_cells) = (2u32, 1u32);
    let (mut root_addr_cells, mut root_size_cells) = (2u32, 1u32);
    let mut depth = 0usize;
    let mut top = Top::Other;
    let mut soc_depth = false;
    let mut reserved_memory = false;
    let mut memory_banks = [None; MAX_MEMORY_BANKS];
    let mut memory_count = 0usize;
    let mut mem: Option<(u64, u64)> = None;
    let mut cpus = 0u32;
    let mut cpu_hardware_ids = [None; MAX_CPUS];
    let mut cpu_id_count = 0usize;
    let mut cpu_addr_cells = 1u32;
    let mut psci = PsciConduit::Absent;
    let mut gic = GicKind::None;
    let mut gic_phandle = None;
    let mut gic_interrupt_cells = None;
    let mut default_interrupt_parent = None;
    let mut soc_interrupt_parent = None;
    let mut uart_base = None;
    let mut virtio = [None; MAX_VIRTIO_MMIO];
    let mut virtio_count = 0usize;
    let mut device = PendingDevice::EMPTY;
    let mut node_addr_cells = [2u32; 64];
    let mut node_size_cells = [1u32; 64];
    let mut node_ranges_raw = [[0u8; 256]; 64];
    let mut node_ranges_len = [0usize; 64];
    let mut node_ranges_present = [false; 64];
    let mut bus_ranges = [[None; 8]; 64];
    let mut bus_ranges_count = [0usize; 64];
    let mut bus_ranges_present = [false; 64];
    let mut bus_ranges_identity = [false; 64];
    // A bus's ranges property translates its child address space into its parent.
    // The bounded raw buffer defers decoding until all bus cell properties are known.
    let mut soc_ranges_raw = [0u8; 256];
    let mut soc_ranges_len = 0usize;
    let mut soc_ranges_present = false;
    let mut soc_ranges_identity;
    let mut soc_ranges = [None; 8];
    let mut soc_ranges_count;
    let mut pos = 0usize;
    // Property values are only interpreted for the node they belong to.
    loop {
        let tok = be32(st, pos).ok_or(FdtError::Truncated)?;
        pos += 4;
        match tok {
            BEGIN_NODE => {
                let name = cstr(st, pos).ok_or(FdtError::Truncated)?;
                if (depth == 0 && !name.is_empty()) || (depth != 0 && name.is_empty()) {
                    return Err(FdtError::BadNesting);
                }
                let name_end = pos.checked_add(name.len() + 1).ok_or(FdtError::Truncated)?;
                pos = name_end.checked_add(3).ok_or(FdtError::Truncated)? & !3;
                if pos > st.len() {
                    return Err(FdtError::Truncated);
                }
                depth += 1;
                if depth > 64 {
                    return Err(FdtError::BadNesting);
                }
                if depth > 1 {
                    // Device Tree cell-count properties are node-local, not inherited.
                    node_addr_cells[depth - 1] = 2;
                    node_size_cells[depth - 1] = 1;
                }
                node_ranges_len[depth - 1] = 0;
                node_ranges_present[depth - 1] = false;
                bus_ranges_count[depth - 1] = 0;
                bus_ranges_present[depth - 1] = false;
                bus_ranges_identity[depth - 1] = false;
                if depth >= 4 && soc_depth {
                    let parent_index = depth - 2;
                    if node_ranges_present[parent_index] {
                        let child_cells = node_addr_cells[parent_index];
                        let parent_cells = node_addr_cells[parent_index - 1];
                        let range_size_cells = node_size_cells[parent_index];
                        let raw_len = node_ranges_len[parent_index];
                        if raw_len == 0 {
                            bus_ranges_identity[parent_index] = true;
                            bus_ranges_present[parent_index] = true;
                        } else {
                            let tuple_bytes = (child_cells as usize
                                + parent_cells as usize
                                + range_size_cells as usize)
                                .checked_mul(4)
                                .ok_or(FdtError::BadMemoryReg)?;
                            if tuple_bytes == 0 || !raw_len.is_multiple_of(tuple_bytes) {
                                return Err(FdtError::BadMemoryReg);
                            }
                            for tuple in
                                node_ranges_raw[parent_index][..raw_len].chunks_exact(tuple_bytes)
                            {
                                if bus_ranges_count[parent_index] == 8 {
                                    return Err(FdtError::TooManyRegions);
                                }
                                let (child_base, child_used) =
                                    cells(tuple, child_cells).ok_or(FdtError::BadMemoryReg)?;
                                let (parent_base, parent_used) =
                                    cells(&tuple[child_used..], parent_cells)
                                        .ok_or(FdtError::BadMemoryReg)?;
                                let (range_size, size_used) =
                                    cells(&tuple[child_used + parent_used..], range_size_cells)
                                        .ok_or(FdtError::BadMemoryReg)?;
                                if child_used + parent_used + size_used != tuple.len()
                                    || range_size == 0
                                    || child_base.checked_add(range_size).is_none()
                                    || parent_base.checked_add(range_size).is_none()
                                {
                                    return Err(FdtError::AddressOverflow);
                                }
                                let slot = bus_ranges_count[parent_index];
                                bus_ranges[parent_index][slot] = Some(BusRange {
                                    child_base,
                                    parent_base,
                                    size: range_size,
                                });
                                bus_ranges_count[parent_index] += 1;
                            }
                            bus_ranges_present[parent_index] = true;
                        }
                    }
                }
                if depth == 2 {
                    top = if name.starts_with(b"memory") {
                        Top::Memory
                    } else if name == b"psci" {
                        Top::Psci
                    } else if name == b"cpus" {
                        Top::Cpus
                    } else if name.starts_with(b"intc") || name.starts_with(b"interrupt-controller")
                    {
                        Top::Intc
                    } else if name == b"reserved-memory" {
                        reserved_memory = true;
                        Top::Other
                    } else if name == b"soc" || name.starts_with(b"soc@") {
                        soc_depth = true;
                        Top::Soc
                    } else {
                        device = PendingDevice::EMPTY;
                        device.interrupt_parent = default_interrupt_parent;
                        Top::Device
                    };
                } else if depth == 3 && reserved_memory {
                    device = PendingDevice::EMPTY;
                    top = Top::Other;
                } else if depth == 3 && soc_depth {
                    soc_ranges_count = 0;
                    soc_ranges_identity = false;
                    if soc_ranges_present {
                        if soc_ranges_len == 0 {
                            // Empty ranges is the Device Tree identity mapping.
                            soc_ranges_identity = true;
                        } else {
                            let tuple_bytes = (node_addr_cells[1] as usize
                                + node_addr_cells[0] as usize
                                + node_size_cells[1] as usize)
                                .checked_mul(4)
                                .ok_or(FdtError::BadMemoryReg)?;
                            if tuple_bytes == 0 || !soc_ranges_len.is_multiple_of(tuple_bytes) {
                                return Err(FdtError::BadMemoryReg);
                            }
                            for tuple in soc_ranges_raw[..soc_ranges_len].chunks_exact(tuple_bytes)
                            {
                                if soc_ranges_count == soc_ranges.len() {
                                    return Err(FdtError::TooManyRegions);
                                }
                                let (child_base, child_used) =
                                    cells(tuple, node_addr_cells[1])
                                        .ok_or(FdtError::BadMemoryReg)?;
                                let (parent_base, parent_used) =
                                    cells(&tuple[child_used..], node_addr_cells[0])
                                        .ok_or(FdtError::BadMemoryReg)?;
                                let (range_size, size_used) =
                                    cells(
                                        &tuple[child_used + parent_used..],
                                        node_size_cells[1],
                                    )
                                    .ok_or(FdtError::BadMemoryReg)?;
                                if child_used + parent_used + size_used != tuple.len()
                                    || range_size == 0
                                    || child_base.checked_add(range_size).is_none()
                                    || parent_base.checked_add(range_size).is_none()
                                {
                                    return Err(FdtError::AddressOverflow);
                                }
                                soc_ranges[soc_ranges_count] = Some(BusRange {
                                    child_base,
                                    parent_base,
                                    size: range_size,
                                });
                                soc_ranges_count += 1;
                            }
                            bus_ranges[1] = soc_ranges;
                            bus_ranges_count[1] = soc_ranges_count;
                            bus_ranges_present[1] = true;
                        }
                    }
                    if soc_ranges_identity {
                        bus_ranges_identity[1] = true;
                        bus_ranges_present[1] = true;
                    }
                    device = PendingDevice::EMPTY;
                    device.interrupt_parent = soc_interrupt_parent.or(default_interrupt_parent);
                    top = Top::Device;
                } else if depth > 3 && soc_depth {
                    device = PendingDevice::EMPTY;
                    device.interrupt_parent = soc_interrupt_parent.or(default_interrupt_parent);
                    top = Top::Device;
                } else if depth == 3 && top == Top::Cpus && name.starts_with(b"cpu@") {
                    cpus = cpus.saturating_add(1);
                }
            }
            END_NODE => {
                if depth == 0 {
                    return Err(FdtError::BadNesting);
                }
                if depth == 3 && reserved_memory && device.enabled && device.reg_len != 0 {
                    let reg = &device.reg[..device.reg_len];
                    let tuple = (addr_cells as usize + size_cells as usize) * 4;
                    if tuple == 0 || !reg.len().is_multiple_of(tuple) {
                        return Err(FdtError::BadMemoryReg);
                    }
                    for chunk in reg.chunks_exact(tuple) {
                        let (base, used) =
                            cells(chunk, addr_cells).ok_or(FdtError::BadMemoryReg)?;
                        let (size, _) =
                            cells(&chunk[used..], size_cells).ok_or(FdtError::BadMemoryReg)?;
                        if size == 0 || base.checked_add(size).is_none() {
                            return Err(FdtError::AddressOverflow);
                        }
                        if reserved_count == MAX_RESERVED_REGIONS {
                            return Err(FdtError::TooManyRegions);
                        }
                        reserved_regions[reserved_count] = Some(MemoryRegion { base, size });
                        reserved_count += 1;
                    }
                    device = PendingDevice::EMPTY;
                }
                if depth >= 2 && top == Top::Device && device.enabled {
                    if let Some(kind) = device.kind {
                        let reg = &device.reg[..device.reg_len];
                        let reg_addr_cells = node_addr_cells[depth - 2];
                        let reg_size_cells = node_size_cells[depth - 2];
                        let expected = (reg_addr_cells as usize + reg_size_cells as usize) * 4;
                        if expected == 0 || reg.len() != expected {
                            return Err(FdtError::BadMemoryReg);
                        }
                        let (raw_base, used) =
                            cells(reg, reg_addr_cells).ok_or(FdtError::BadMemoryReg)?;
                        let (size, _) =
                            cells(&reg[used..], reg_size_cells).ok_or(FdtError::BadMemoryReg)?;
                        if size == 0 || raw_base.checked_add(size).is_none() {
                            return Err(FdtError::AddressOverflow);
                        }
                        let base = if soc_depth {
                            translate_bus_path(
                                raw_base,
                                size,
                                depth - 1,
                                &bus_ranges,
                                &bus_ranges_count,
                                &bus_ranges_present,
                                &bus_ranges_identity,
                            )?
                        } else {
                            raw_base
                        };
                        if base.checked_add(size).is_none() {
                            return Err(FdtError::AddressOverflow);
                        }
                        match kind {
                            DeviceKind::Pl011 if uart_base.is_none() => {
                                uart_base = Some(base);
                                if mmio_count == MAX_MMIO_REGIONS {
                                    return Err(FdtError::TooManyRegions);
                                }
                                mmio_regions[mmio_count] = Some(MemoryRegion { base, size });
                                mmio_count += 1;
                            }
                            DeviceKind::VirtioMmio if virtio_count < MAX_VIRTIO_MMIO => {
                                virtio[virtio_count] = Some(VirtioMmio {
                                    base,
                                    size,
                                    irq: device.irq,
                                });
                                virtio_count += 1;
                                if mmio_count == MAX_MMIO_REGIONS {
                                    return Err(FdtError::TooManyRegions);
                                }
                                mmio_regions[mmio_count] = Some(MemoryRegion { base, size });
                                mmio_count += 1;
                            }
                            _ => {}
                        }
                    }
                    device = PendingDevice::EMPTY;
                }
                if depth == 3 && soc_depth {
                    top = Top::Soc;
                } else if depth == 2 {
                    if top == Top::Soc || reserved_memory {
                        addr_cells = root_addr_cells;
                        size_cells = root_size_cells;
                    }
                    top = Top::Other;
                    soc_depth = false;
                    reserved_memory = false;
                    soc_ranges_present = false;
                    soc_ranges_len = 0;
                }
                depth -= 1;
            }
            PROP => {
                if depth == 0 {
                    return Err(FdtError::BadToken);
                }
                let len = be32(st, pos).ok_or(FdtError::Truncated)? as usize;
                let nameoff = be32(st, pos.checked_add(4).ok_or(FdtError::Truncated)?)
                    .ok_or(FdtError::Truncated)? as usize;
                pos = pos.checked_add(8).ok_or(FdtError::Truncated)?;
                let dend = pos.checked_add(len).ok_or(FdtError::Truncated)?;
                let data = st.get(pos..dend).ok_or(FdtError::Truncated)?;
                pos = dend.checked_add(3).ok_or(FdtError::Truncated)? & !3;
                if pos > st.len() {
                    return Err(FdtError::Truncated);
                }
                let pname = cstr(strs, nameoff).ok_or(FdtError::BadPropertyName)?;
                if depth == 1 {
                    if pname == b"#address-cells" {
                        addr_cells = one_cell(data).ok_or(FdtError::Truncated)?;
                        root_addr_cells = addr_cells;
                        node_addr_cells[0] = addr_cells;
                    } else if pname == b"#size-cells" {
                        size_cells = be32(data, 0).ok_or(FdtError::Truncated)?;
                        root_size_cells = size_cells;
                        node_size_cells[0] = size_cells;
                    } else if pname == b"interrupt-parent" {
                        default_interrupt_parent = Some(be32(data, 0).ok_or(FdtError::Truncated)?);
                    }
                } else if depth == 2 && top == Top::Cpus {
                    if pname == b"#address-cells" {
                        cpu_addr_cells = be32(data, 0).ok_or(FdtError::Truncated)?;
                    }
                } else if depth == 2 && top == Top::Soc {
                    if pname == b"#address-cells" {
                        addr_cells = be32(data, 0).ok_or(FdtError::Truncated)?;
                        node_addr_cells[depth - 1] = addr_cells;
                    } else if pname == b"#size-cells" {
                        size_cells = be32(data, 0).ok_or(FdtError::Truncated)?;
                        node_size_cells[depth - 1] = size_cells;
                    } else if pname == b"ranges" {
                        node_ranges_present[depth - 1] = true;
                        if data.len() > node_ranges_raw[depth - 1].len() {
                            return Err(FdtError::TooManyRegions);
                        }
                        node_ranges_raw[depth - 1][..data.len()].copy_from_slice(data);
                        node_ranges_len[depth - 1] = data.len();
                        if data.len() > soc_ranges_raw.len() {
                            return Err(FdtError::TooManyRegions);
                        }
                        soc_ranges_raw[..data.len()].copy_from_slice(data);
                        soc_ranges_len = data.len();
                        soc_ranges_present = true;
                    } else if pname == b"interrupt-parent" {
                        soc_interrupt_parent = Some(be32(data, 0).ok_or(FdtError::Truncated)?);
                    }
                } else if depth == 2 && reserved_memory {
                    if pname == b"#address-cells" {
                        addr_cells = be32(data, 0).ok_or(FdtError::Truncated)?;
                    } else if pname == b"#size-cells" {
                        size_cells = be32(data, 0).ok_or(FdtError::Truncated)?;
                    }
                } else if depth == 3 && reserved_memory {
                    match pname {
                        b"reg" => {
                            if data.len() > device.reg.len() {
                                return Err(FdtError::BadMemoryReg);
                            }
                            device.reg[..data.len()].copy_from_slice(data);
                            device.reg_len = data.len();
                        }
                        b"status" => {
                            if !data.ends_with(&[0]) || data[..data.len() - 1].contains(&0) {
                                return Err(FdtError::BadHeader);
                            }
                            let status = &data[..data.len() - 1];
                            device.enabled = if status == b"okay" || status == b"ok" {
                                true
                            } else if status == b"disabled"
                                || status == b"reserved"
                                || status == b"fail"
                                || status.starts_with(b"fail-")
                            {
                                false
                            } else {
                                return Err(FdtError::BadHeader);
                            };
                        }
                        _ => {}
                    }
                } else if depth == 3 && top == Top::Cpus {
                    if pname == b"reg" {
                        let (hardware_id, used) =
                            cells(data, cpu_addr_cells).ok_or(FdtError::BadMemoryReg)?;
                        if used != data.len() {
                            return Err(FdtError::BadMemoryReg);
                        }
                        if cpu_id_count == MAX_CPUS {
                            return Err(FdtError::TooManyCpus);
                        }
                        if cpu_hardware_ids[..cpu_id_count].contains(&Some(hardware_id)) {
                            return Err(FdtError::BadMemoryReg);
                        }
                        cpu_hardware_ids[cpu_id_count] = Some(hardware_id);
                        cpu_id_count += 1;
                    }
                } else if depth == 2 || (depth >= 3 && top == Top::Device) {
                    if depth >= 3 && top == Top::Device {
                        match pname {
                            b"#address-cells" => {
                                node_addr_cells[depth - 1] =
                                    be32(data, 0).ok_or(FdtError::Truncated)?;
                            }
                            b"#size-cells" => {
                                node_size_cells[depth - 1] =
                                    be32(data, 0).ok_or(FdtError::Truncated)?;
                            }
                            b"ranges" => {
                                if data.len() > node_ranges_raw[depth - 1].len() {
                                    return Err(FdtError::TooManyRegions);
                                }
                                node_ranges_raw[depth - 1][..data.len()].copy_from_slice(data);
                                node_ranges_len[depth - 1] = data.len();
                                node_ranges_present[depth - 1] = true;
                            }
                            _ => {}
                        }
                    }
                    match (top, pname) {
                        (Top::Memory, b"reg") => {
                            let tuple = (addr_cells as usize + size_cells as usize) * 4;
                            if tuple == 0 || !data.len().is_multiple_of(tuple) {
                                return Err(FdtError::BadMemoryReg);
                            }
                            for chunk in data.chunks_exact(tuple) {
                                let (a, n) =
                                    cells(chunk, addr_cells).ok_or(FdtError::BadMemoryReg)?;
                                let (s, _) =
                                    cells(&chunk[n..], size_cells).ok_or(FdtError::BadMemoryReg)?;
                                if s == 0 || a.checked_add(s).is_none() {
                                    return Err(FdtError::AddressOverflow);
                                }
                                if memory_count == MAX_MEMORY_BANKS {
                                    return Err(FdtError::TooManyRegions);
                                }
                                memory_banks[memory_count] =
                                    Some(MemoryRegion { base: a, size: s });
                                memory_count += 1;
                                if mem.is_none() {
                                    mem = Some((a, s));
                                }
                            }
                        }
                        (Top::Psci, b"method") => {
                            psci = match cstr(data, 0) {
                                Some(b"hvc") => PsciConduit::Hvc,
                                Some(b"smc") => PsciConduit::Smc,
                                _ => PsciConduit::Absent,
                            };
                        }
                        (Top::Intc, b"phandle") | (Top::Intc, b"linux,phandle") => {
                            let phandle = be32(data, 0).ok_or(FdtError::Truncated)?;
                            if phandle == 0 {
                                return Err(FdtError::BadHeader);
                            }
                            gic_phandle = Some(phandle);
                        }
                        (Top::Intc, b"#interrupt-cells") => {
                            let cells = be32(data, 0).ok_or(FdtError::Truncated)?;
                            if !(1..=4).contains(&cells) {
                                return Err(FdtError::BadHeader);
                            }
                            gic_interrupt_cells = Some(cells);
                        }
                        (Top::Intc, b"compatible") => {
                            if !valid_string_list(data) {
                                return Err(FdtError::BadHeader);
                            }
                            if has_compat(data, b"arm,gic-v3") {
                                gic = GicKind::V3Unsupported;
                            } else if (has_compat(data, b"arm,cortex-a15-gic")
                                || has_compat(data, b"arm,gic-400"))
                                && gic == GicKind::None
                            {
                                gic = GicKind::V2 { dist: 0, cpu: 0 };
                            }
                        }
                        (Top::Device, b"compatible") => {
                            if !valid_string_list(data) {
                                return Err(FdtError::BadHeader);
                            }
                            if has_compat(data, b"arm,pl011") {
                                device.kind = Some(DeviceKind::Pl011);
                            } else if has_compat(data, b"virtio,mmio") {
                                device.kind = Some(DeviceKind::VirtioMmio);
                            }
                        }
                        (Top::Device, b"reg") => {
                            if data.len() > device.reg.len() {
                                return Err(FdtError::BadMemoryReg);
                            }
                            device.reg[..data.len()].copy_from_slice(data);
                            device.reg_len = data.len();
                        }
                        (Top::Device, b"status") => {
                            if !data.ends_with(&[0]) || data[..data.len() - 1].contains(&0) {
                                return Err(FdtError::BadHeader);
                            }
                            let status = &data[..data.len() - 1];
                            device.enabled = if status == b"okay" || status == b"ok" {
                                true
                            } else if status == b"disabled"
                                || status == b"reserved"
                                || status == b"fail"
                                || status.starts_with(b"fail-")
                            {
                                false
                            } else {
                                return Err(FdtError::BadHeader);
                            };
                        }
                        (Top::Device, b"interrupt-parent") => {
                            device.interrupt_parent =
                                Some(be32(data, 0).ok_or(FdtError::Truncated)?);
                        }
                        (Top::Device, b"interrupts")
                            if data.len() == 12
                                && gic_interrupt_cells == Some(3)
                                && device.interrupt_parent == gic_phandle =>
                        {
                            let kind = be32(data, 0).ok_or(FdtError::Truncated)?;
                            let number = be32(data, 4).ok_or(FdtError::Truncated)?;
                            device.irq = match kind {
                                0 => number.checked_add(32),
                                1 => number.checked_add(16),
                                _ => None,
                            };
                        }
                        (Top::Intc, b"reg") => {
                            if let GicKind::V2 { .. } | GicKind::None = gic {
                                let bad_reg =
                                    FdtError::BadGicReg(addr_cells, size_cells, data.len());
                                let tuple_cells = (addr_cells as usize)
                                    .checked_add(size_cells as usize)
                                    .ok_or(bad_reg)?;
                                let tuple_bytes = tuple_cells.checked_mul(4).ok_or(bad_reg)?;
                                // GICv2 virtualization exposes additional GICH/GICV
                                // register windows after GICD and GICC. Validate and
                                // retain every window, while using the first two for
                                // the GICv2 distributor/CPU-interface contract.
                                if tuple_bytes == 0
                                    || data.len() < tuple_bytes.saturating_mul(2)
                                    || !data.len().is_multiple_of(tuple_bytes)
                                {
                                    return Err(bad_reg);
                                }
                                let mut regions = data.chunks_exact(tuple_bytes);
                                let mut first = [0u64; 2];
                                for (index, tuple) in regions.by_ref().enumerate() {
                                    let (base, address_used) =
                                        cells(tuple, addr_cells).ok_or(bad_reg)?;
                                    let (size, size_used) = cells(
                                        tuple.get(address_used..).ok_or(bad_reg)?,
                                        size_cells,
                                    )
                                    .ok_or(bad_reg)?;
                                    if address_used + size_used != tuple.len()
                                        || size == 0
                                        || base.checked_add(size).is_none()
                                    {
                                        return Err(bad_reg);
                                    }
                                    if mmio_count == MAX_MMIO_REGIONS {
                                        return Err(FdtError::TooManyRegions);
                                    }
                                    mmio_regions[mmio_count] = Some(MemoryRegion { base, size });
                                    mmio_count += 1;
                                    if index < first.len() {
                                        first[index] = base;
                                    }
                                }
                                gic = GicKind::V2 {
                                    dist: first[0],
                                    cpu: first[1],
                                };
                            }
                        }
                        _ => {}
                    }
                }
            }
            NOP => {}
            END => {
                if depth != 0 {
                    return Err(FdtError::BadNesting);
                }
                break;
            }
            _ => return Err(FdtError::BadToken),
        }
    }
    if cpu_id_count != cpus as usize {
        return Err(FdtError::BadMemoryReg);
    }
    validate_mmio_regions(
        &mmio_regions,
        mmio_count,
        &memory_banks,
        memory_count,
        &reserved_regions,
        reserved_count,
    )?;
    let (mem_base, mem_size) = mem.ok_or(FdtError::NoMemory)?;
    if mem_size == 0 {
        return Err(FdtError::NoMemory);
    }
    Ok(BootInfo {
        mem_base,
        mem_size,
        memory_banks,
        memory_count,
        reserved_regions,
        reserved_count,
        mmio_regions,
        mmio_count,
        cpus,
        cpu_hardware_ids,
        cpu_id_count,
        psci,
        gic,
        interrupt_controller: gic_phandle.zip(gic_interrupt_cells).map(
            |(phandle, interrupt_cells)| InterruptController {
                phandle,
                interrupt_cells,
            },
        ),
        uart_base,
        virtio,
        virtio_count,
        total_size: total as u32,
    })
}

#[cfg(test)]
mod bus_translation_tests {
    use super::*;

    #[test]
    fn translates_address_inside_soc_window_with_offset() {
        let ranges = [
            Some(BusRange {
                child_base: 0x1000,
                parent_base: 0x8000_0000,
                size: 0x4000,
            }),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ];
        assert_eq!(
            translate_bus_range(0x1800, 0x100, &ranges, 1),
            Ok(0x8000_0800)
        );
    }

    #[test]
    fn rejects_range_crossing_and_unmapped_addresses() {
        let ranges = [
            Some(BusRange {
                child_base: 0x1000,
                parent_base: 0x8000_0000,
                size: 0x1000,
            }),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ];
        assert_eq!(
            translate_bus_range(0x1f00, 0x200, &ranges, 1),
            Err(FdtError::UnmappedBusAddress)
        );
        assert_eq!(
            translate_bus_range(0x3000, 0x100, &ranges, 1),
            Err(FdtError::UnmappedBusAddress)
        );
    }

    #[test]
    fn translates_through_nested_bus_windows_in_parent_order() {
        let mut ranges = [[None; 8]; 64];
        let mut counts = [0usize; 64];
        let mut present = [false; 64];
        let identity = [false; 64];
        ranges[1][0] = Some(BusRange {
            child_base: 0x1000,
            parent_base: 0x8000,
            size: 0x4000,
        });
        counts[1] = 1;
        present[1] = true;
        ranges[2][0] = Some(BusRange {
            child_base: 0x200,
            parent_base: 0x1100,
            size: 0x1000,
        });
        counts[2] = 1;
        present[2] = true;
        assert_eq!(
            translate_bus_path(0x300, 0x100, 3, &ranges, &counts, &present, &identity),
            Ok(0x8200)
        );
    }

    #[test]
    fn nested_translation_rejects_a_missing_parent_mapping() {
        let mut ranges = [[None; 8]; 64];
        let mut counts = [0usize; 64];
        let mut present = [false; 64];
        let identity = [false; 64];
        ranges[2][0] = Some(BusRange {
            child_base: 0x200,
            parent_base: 0x1100,
            size: 0x1000,
        });
        counts[2] = 1;
        present[2] = true;
        assert_eq!(
            translate_bus_path(0x300, 0x100, 3, &ranges, &counts, &present, &identity),
            Err(FdtError::UnmappedBusAddress)
        );
    }

    #[test]
    fn validates_mmio_ranges_against_ram_and_each_other() {
        let mut mmio = [None; MAX_MMIO_REGIONS];
        mmio[0] = Some(MemoryRegion {
            base: 0x1000,
            size: 0x1000,
        });
        let mut ram = [None; MAX_MEMORY_BANKS];
        ram[0] = Some(MemoryRegion {
            base: 0x4000,
            size: 0x2000,
        });
        let reserved = [None; MAX_RESERVED_REGIONS];
        assert_eq!(
            validate_mmio_regions(&mmio, 1, &ram, 1, &reserved, 0),
            Ok(())
        );
        mmio[0] = Some(MemoryRegion {
            base: 0x4800,
            size: 0x1000,
        });
        assert_eq!(
            validate_mmio_regions(&mmio, 1, &ram, 1, &reserved, 0),
            Err(FdtError::OverlappingBlocks)
        );
    }

    #[test]
    fn rejects_overlapping_mmio_windows() {
        let mut mmio = [None; MAX_MMIO_REGIONS];
        mmio[0] = Some(MemoryRegion {
            base: 0x1000,
            size: 0x1000,
        });
        mmio[1] = Some(MemoryRegion {
            base: 0x1800,
            size: 0x1000,
        });
        let ram = [None; MAX_MEMORY_BANKS];
        let reserved = [None; MAX_RESERVED_REGIONS];
        assert_eq!(
            validate_mmio_regions(&mmio, 2, &ram, 0, &reserved, 0),
            Err(FdtError::OverlappingBlocks)
        );
    }
}
