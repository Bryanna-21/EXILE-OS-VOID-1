//! Strict, allocation-free ELF executable validation for Nebula userspace.
//!
//! This module produces a checked load plan. It does not map pages or start a process;
//! those operations remain kernel responsibilities and are deliberately separate.

pub const MAX_SEGMENTS: usize = 16;
pub const USER_MIN: u64 = 0x6000_0000;
pub const USER_MAX: u64 = 0x6010_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElfError {
    Truncated,
    BadMagic,
    UnsupportedClass,
    UnsupportedEndian,
    UnsupportedVersion,
    WrongType,
    WrongMachine,
    BadHeader,
    TooManySegments,
    BadProgramHeader,
    BadAlignment,
    SegmentOutOfRange,
    SegmentOverlap,
    WritableExecutable,
    EntryNotExecutable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    Aarch64,
    Arm,
}

impl Machine {
    const fn elf_value(self) -> u16 {
        match self {
            Self::Aarch64 => 183,
            Self::Arm => 40,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub file: RangeU64,
    pub memory: RangeU64,
    pub flags: u32,
    pub alignment: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RangeU64 {
    pub start: u64,
    pub end: u64,
}

impl RangeU64 {
    pub fn len(self) -> u64 {
        self.end - self.start
    }

    pub fn is_empty(self) -> bool {
        self.start >= self.end
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadPlan {
    pub machine: Machine,
    pub entry: u64,
    pub segments: [Option<Segment>; MAX_SEGMENTS],
    pub segment_count: usize,
}

impl LoadPlan {
    pub fn iter(&self) -> impl Iterator<Item = Segment> + '_ {
        self.segments[..self.segment_count]
            .iter()
            .flatten()
            .copied()
    }
}

fn u16le(b: &[u8], o: usize) -> Result<u16, ElfError> {
    let s = b
        .get(o..o.checked_add(2).ok_or(ElfError::Truncated)?)
        .ok_or(ElfError::Truncated)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn u32le(b: &[u8], o: usize) -> Result<u32, ElfError> {
    let s = b
        .get(o..o.checked_add(4).ok_or(ElfError::Truncated)?)
        .ok_or(ElfError::Truncated)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn u64le(b: &[u8], o: usize) -> Result<u64, ElfError> {
    let s = b
        .get(o..o.checked_add(8).ok_or(ElfError::Truncated)?)
        .ok_or(ElfError::Truncated)?;
    Ok(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn checked_range(start: u64, size: u64) -> Result<RangeU64, ElfError> {
    let end = start.checked_add(size).ok_or(ElfError::SegmentOutOfRange)?;
    Ok(RangeU64 { start, end })
}

/// Validate a little-endian, statically linked ET_EXEC image for the selected CPU.
/// Dynamic relocations, interpreters, TLS and executable stacks are not supported.
pub fn validate(bytes: &[u8], expected: Machine) -> Result<LoadPlan, ElfError> {
    if bytes.len() < 16 {
        return Err(ElfError::Truncated);
    }
    if &bytes[..4] != b"\x7fELF" {
        return Err(ElfError::BadMagic);
    }
    let class = bytes[4];
    if bytes[5] != 1 {
        return Err(ElfError::UnsupportedEndian);
    }
    if bytes[6] != 1 {
        return Err(ElfError::UnsupportedVersion);
    }

    let (header_size, phdr_size, entry, phoff, phnum, machine) = match class {
        2 => {
            if bytes.len() < 64 {
                return Err(ElfError::Truncated);
            }
            (
                64usize,
                56usize,
                u64le(bytes, 24)?,
                u64le(bytes, 32)?,
                u16le(bytes, 56)?,
                u16le(bytes, 18)?,
            )
        }
        1 => {
            if bytes.len() < 52 {
                return Err(ElfError::Truncated);
            }
            (
                52usize,
                32usize,
                u32le(bytes, 24)? as u64,
                u32le(bytes, 28)? as u64,
                u16le(bytes, 44)?,
                u16le(bytes, 18)?,
            )
        }
        _ => return Err(ElfError::UnsupportedClass),
    };

    if (class == 2 && expected != Machine::Aarch64)
        || (class == 1 && expected != Machine::Arm)
        || machine != expected.elf_value()
    {
        return Err(ElfError::WrongMachine);
    }
    if u16le(bytes, 16)? != 2 {
        return Err(ElfError::WrongType);
    }
    if u32le(bytes, 20)? != 1 {
        return Err(ElfError::UnsupportedVersion);
    }

    let ehsize = u16le(bytes, if class == 2 { 52 } else { 40 })? as usize;
    let phentsize = u16le(bytes, if class == 2 { 54 } else { 42 })? as usize;
    if ehsize != header_size || phentsize != phdr_size || phnum == 0 {
        return Err(ElfError::BadHeader);
    }
    if phnum as usize > MAX_SEGMENTS {
        return Err(ElfError::TooManySegments);
    }

    let table_bytes = (phnum as u64)
        .checked_mul(phdr_size as u64)
        .ok_or(ElfError::BadHeader)?;
    let table = checked_range(phoff, table_bytes)?;
    if table.end > bytes.len() as u64 {
        return Err(ElfError::Truncated);
    }

    let mut plan = LoadPlan {
        machine: expected,
        entry,
        segments: [None; MAX_SEGMENTS],
        segment_count: 0,
    };

    for i in 0..phnum as usize {
        let p = (phoff as usize)
            .checked_add(i * phdr_size)
            .ok_or(ElfError::BadProgramHeader)?;
        let (kind, flags, offset, vaddr, filesz, memsz, align) = if class == 2 {
            (
                u32le(bytes, p)?,
                u32le(bytes, p + 4)?,
                u64le(bytes, p + 8)?,
                u64le(bytes, p + 16)?,
                u64le(bytes, p + 32)?,
                u64le(bytes, p + 40)?,
                u64le(bytes, p + 48)?,
            )
        } else {
            (
                u32le(bytes, p)?,
                u32le(bytes, p + 24)?,
                u32le(bytes, p + 4)? as u64,
                u32le(bytes, p + 8)? as u64,
                u32le(bytes, p + 16)? as u64,
                u32le(bytes, p + 20)? as u64,
                u32le(bytes, p + 28)? as u64,
            )
        };

        if kind == 2 || kind == 3 || kind == 7 {
            return Err(ElfError::BadProgramHeader);
        }
        if kind == 0x6474_e551 && flags & 1 != 0 {
            return Err(ElfError::WritableExecutable);
        }
        if kind != 1 {
            continue;
        }
        if filesz > memsz || memsz == 0 {
            return Err(ElfError::BadProgramHeader);
        }
        if flags & !7 != 0 || flags & 4 == 0 {
            return Err(ElfError::BadProgramHeader);
        }
        if flags & 3 == 3 {
            return Err(ElfError::WritableExecutable);
        }
        if align > 1 && (!align.is_power_of_two() || offset % align != vaddr % align) {
            return Err(ElfError::BadAlignment);
        }

        let file = checked_range(offset, filesz)?;
        let memory = checked_range(vaddr, memsz)?;
        if file.end > bytes.len() as u64
            || memory.start < USER_MIN
            || memory.end > USER_MAX
            || memory.start >= memory.end
        {
            return Err(ElfError::SegmentOutOfRange);
        }
        let page_memory = RangeU64 {
            start: memory.start & !0xfff,
            end: memory
                .end
                .checked_add(0xfff)
                .ok_or(ElfError::SegmentOutOfRange)?
                & !0xfff,
        };
        for prior in plan.iter() {
            let prior_pages = RangeU64 {
                start: prior.memory.start & !0xfff,
                end: prior
                    .memory
                    .end
                    .checked_add(0xfff)
                    .ok_or(ElfError::SegmentOutOfRange)?
                    & !0xfff,
            };
            if prior.memory.overlaps(memory) || prior_pages.overlaps(page_memory) {
                return Err(ElfError::SegmentOverlap);
            }
        }
        plan.segments[plan.segment_count] = Some(Segment {
            file,
            memory,
            flags,
            alignment: align,
        });
        plan.segment_count += 1;
    }

    if plan.segment_count == 0
        || !plan
            .iter()
            .any(|s| s.flags & 1 != 0 && entry >= s.memory.start && entry < s.memory.end)
    {
        return Err(ElfError::EntryNotExecutable);
    }
    Ok(plan)
}

/// Copy a previously validated load plan into a caller-owned contiguous image window.
/// File-backed bytes are copied and the remainder of each PT_LOAD memory range is zeroed.
/// The caller remains responsible for mapping the destination with the segment permissions.
pub fn load_into(
    bytes: &[u8],
    plan: &LoadPlan,
    destination_base: u64,
    destination: &mut [u8],
) -> Result<(), ElfError> {
    let destination_end = destination_base
        .checked_add(destination.len() as u64)
        .ok_or(ElfError::SegmentOutOfRange)?;
    for segment in plan.iter() {
        if segment.file.end > bytes.len() as u64
            || segment.file.start > segment.file.end
            || segment.memory.start < destination_base
            || segment.memory.end > destination_end
            || segment.memory.start >= segment.memory.end
        {
            return Err(ElfError::SegmentOutOfRange);
        }
        let file_start =
            usize::try_from(segment.file.start).map_err(|_| ElfError::SegmentOutOfRange)?;
        let file_end =
            usize::try_from(segment.file.end).map_err(|_| ElfError::SegmentOutOfRange)?;
        let memory_start = usize::try_from(segment.memory.start - destination_base)
            .map_err(|_| ElfError::SegmentOutOfRange)?;
        let memory_end = usize::try_from(segment.memory.end - destination_base)
            .map_err(|_| ElfError::SegmentOutOfRange)?;
        let file_len = file_end - file_start;
        let memory_len = memory_end - memory_start;
        if file_len > memory_len {
            return Err(ElfError::BadProgramHeader);
        }
        destination[memory_start..memory_start + file_len]
            .copy_from_slice(&bytes[file_start..file_end]);
        destination[memory_start + file_len..memory_end].fill(0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a64_fixture() -> [u8; 124] {
        let mut b = [0u8; 124];
        b[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        b[16..18].copy_from_slice(&2u16.to_le_bytes());
        b[18..20].copy_from_slice(&183u16.to_le_bytes());
        b[20..24].copy_from_slice(&1u32.to_le_bytes());
        b[24..32].copy_from_slice(&0x6001_0000u64.to_le_bytes());
        b[32..40].copy_from_slice(&64u64.to_le_bytes());
        b[52..54].copy_from_slice(&64u16.to_le_bytes());
        b[54..56].copy_from_slice(&56u16.to_le_bytes());
        b[56..58].copy_from_slice(&1u16.to_le_bytes());
        b[64..68].copy_from_slice(&1u32.to_le_bytes());
        b[68..72].copy_from_slice(&5u32.to_le_bytes());
        b[72..80].copy_from_slice(&0x78u64.to_le_bytes());
        b[80..88].copy_from_slice(&0x6001_0000u64.to_le_bytes());
        b[96..104].copy_from_slice(&4u64.to_le_bytes());
        b[104..112].copy_from_slice(&8u64.to_le_bytes());
        b[112..120].copy_from_slice(&1u64.to_le_bytes());
        b[0x78..0x7c].copy_from_slice(&[0, 0, 0, 0]);
        b
    }

    fn arm_fixture() -> [u8; 88] {
        let mut b = [0u8; 88];
        b[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        b[16..18].copy_from_slice(&2u16.to_le_bytes());
        b[18..20].copy_from_slice(&40u16.to_le_bytes());
        b[20..24].copy_from_slice(&1u32.to_le_bytes());
        b[24..28].copy_from_slice(&0x6001_0000u32.to_le_bytes());
        b[28..32].copy_from_slice(&52u32.to_le_bytes());
        b[40..42].copy_from_slice(&52u16.to_le_bytes());
        b[42..44].copy_from_slice(&32u16.to_le_bytes());
        b[44..46].copy_from_slice(&1u16.to_le_bytes());
        b[52..56].copy_from_slice(&1u32.to_le_bytes());
        b[56..60].copy_from_slice(&84u32.to_le_bytes());
        b[60..64].copy_from_slice(&0x6001_0000u32.to_le_bytes());
        b[68..72].copy_from_slice(&4u32.to_le_bytes());
        b[72..76].copy_from_slice(&8u32.to_le_bytes());
        b[76..80].copy_from_slice(&5u32.to_le_bytes());
        b[80..84].copy_from_slice(&1u32.to_le_bytes());
        b[84..88].copy_from_slice(&[0, 0, 0, 0]);
        b
    }

    #[test]
    fn accepts_static_arm32_load_image() {
        let plan = validate(&arm_fixture(), Machine::Arm).unwrap();
        assert_eq!(plan.entry, 0x6001_0000);
        assert_eq!(plan.segment_count, 1);
        assert_eq!(plan.iter().next().unwrap().memory.len(), 8);
    }

    #[test]
    fn accepts_static_aarch64_load_image() {
        let plan = validate(&a64_fixture(), Machine::Aarch64).unwrap();
        assert_eq!(plan.entry, 0x6001_0000);
        assert_eq!(plan.segment_count, 1);
        assert_eq!(plan.iter().next().unwrap().memory.len(), 8);
    }

    #[test]
    fn rejects_wrong_machine_and_non_executable_entry() {
        let b = a64_fixture();
        assert_eq!(validate(&b, Machine::Arm), Err(ElfError::WrongMachine));
        let mut bad = b;
        bad[24..32].copy_from_slice(&0x6002_0000u64.to_le_bytes());
        assert_eq!(
            validate(&bad, Machine::Aarch64),
            Err(ElfError::EntryNotExecutable)
        );
    }

    #[test]
    fn rejects_writable_executable_segment() {
        let mut b = a64_fixture();
        b[68..72].copy_from_slice(&7u32.to_le_bytes());
        assert_eq!(
            validate(&b, Machine::Aarch64),
            Err(ElfError::WritableExecutable)
        );
    }

    #[test]
    fn rejects_out_of_file_and_out_of_user_ranges() {
        let mut b = a64_fixture();
        b[72..80].copy_from_slice(&0xffffu64.to_le_bytes());
        assert_eq!(
            validate(&b, Machine::Aarch64),
            Err(ElfError::SegmentOutOfRange)
        );
        let mut b = a64_fixture();
        b[80..88].copy_from_slice(&0x7fff_fffcu64.to_le_bytes());
        assert_eq!(
            validate(&b, Machine::Aarch64),
            Err(ElfError::SegmentOutOfRange)
        );
    }

    #[test]
    fn copies_load_segments_and_zeroes_bss() {
        let mut image = a64_fixture();
        image[0x78..0x7c].copy_from_slice(&[1, 2, 3, 4]);
        let plan = validate(&image, Machine::Aarch64).unwrap();
        let mut memory = [0xa5u8; 8];
        load_into(&image, &plan, 0x6001_0000, &mut memory).unwrap();
        assert_eq!(&memory[..4], &[1, 2, 3, 4]);
        assert_eq!(&memory[4..], &[0, 0, 0, 0]);
    }

    #[test]
    fn rejects_load_destination_that_does_not_cover_segments() {
        let image = a64_fixture();
        let plan = validate(&image, Machine::Aarch64).unwrap();
        let mut memory = [0u8; 4];
        assert_eq!(
            load_into(&image, &plan, 0x6001_0000, &mut memory),
            Err(ElfError::SegmentOutOfRange)
        );
    }

    #[test]
    fn rejects_load_segments_that_share_a_page() {
        let mut image = [0u8; 184];
        let base = a64_fixture();
        image[..64].copy_from_slice(&base[..64]);
        image[24..32].copy_from_slice(&0x6000_1000u64.to_le_bytes());
        image[56..58].copy_from_slice(&2u16.to_le_bytes());

        image[64..120].copy_from_slice(&base[64..120]);
        image[72..80].copy_from_slice(&176u64.to_le_bytes());
        image[80..88].copy_from_slice(&0x6000_1000u64.to_le_bytes());

        image[120..176].copy_from_slice(&base[64..120]);
        image[124..128].copy_from_slice(&4u32.to_le_bytes());
        image[128..136].copy_from_slice(&180u64.to_le_bytes());
        image[136..144].copy_from_slice(&0x6000_1800u64.to_le_bytes());
        image[152..160].copy_from_slice(&4u64.to_le_bytes());
        image[160..168].copy_from_slice(&8u64.to_le_bytes());
        image[168..176].copy_from_slice(&1u64.to_le_bytes());
        image[176..184].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);

        assert_eq!(
            validate(&image, Machine::Aarch64),
            Err(ElfError::SegmentOverlap)
        );
    }

    #[test]
    fn rejects_truncated_program_header() {
        assert_eq!(
            validate(&a64_fixture()[..100], Machine::Aarch64),
            Err(ElfError::Truncated)
        );
    }
}
