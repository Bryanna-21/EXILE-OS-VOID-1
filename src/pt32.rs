//! ARMv7-A short-descriptor encoding (SCTLR.TRE=0, AFE=0). Pure; no hardware access.
use crate::pt::Kind;

const B: u32 = 1 << 2;
const C: u32 = 1 << 3;

/// (ap[2:0], execute-never, device)
pub fn policy(kind: Kind) -> (u32, bool, bool) {
    match kind {
        Kind::Text => (0b101, false, false),
        Kind::Rodata => (0b101, true, false),
        Kind::Data => (0b001, true, false),
        Kind::Device => (0b001, true, true),
        Kind::UserText => (0b111, false, false),
        Kind::UserRodata => (0b111, true, false),
        Kind::UserData => (0b011, true, false),
    }
}

/// 4 KiB small-page descriptor (second level).
pub fn small_page(pa: u32, kind: Kind) -> u32 {
    let (ap, xn, dev) = policy(kind);
    let mem = if dev { B } else { (1 << 6) | C | B | (1 << 10) };
    (pa & 0xffff_f000) | 0b10 | xn as u32 | mem | ((ap & 3) << 4) | ((ap >> 2) << 9)
}

/// 1 MiB section descriptor (first level), domain 0. Non-executable sections also set PXN.
pub fn section(pa: u32, kind: Kind) -> u32 {
    let (ap, xn, dev) = policy(kind);
    let mem = if dev {
        B
    } else {
        (1 << 12) | C | B | (1 << 16)
    };
    let nx = if xn { (1 << 4) | 1 } else { 0 };
    (pa & 0xfff0_0000) | 0b10 | nx | mem | ((ap & 3) << 10) | ((ap >> 2) << 15)
}

pub fn table(l2: u32) -> u32 {
    (l2 & 0xffff_fc00) | 0b01
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    IndexOutOfRange,
    Unaligned,
    AddressOutOfRange,
    AlreadyMapped,
    NotMapped,
}

/// Install a 4 KiB small-page mapping in an already allocated second-level table.
pub fn map_page(entries: &mut [u32], index: usize, pa: u64, kind: Kind) -> Result<(), MapError> {
    let entry = entries.get_mut(index).ok_or(MapError::IndexOutOfRange)?;
    if !pa.is_multiple_of(4096) {
        return Err(MapError::Unaligned);
    }
    if pa > u32::MAX as u64 {
        return Err(MapError::AddressOutOfRange);
    }
    if *entry & 0b10 != 0 {
        return Err(MapError::AlreadyMapped);
    }
    *entry = small_page(pa as u32, kind);
    Ok(())
}

/// Remove a small-page mapping and return its physical base.
pub fn unmap_page(entries: &mut [u32], index: usize) -> Result<u32, MapError> {
    let entry = entries.get_mut(index).ok_or(MapError::IndexOutOfRange)?;
    if *entry & 0b10 == 0 {
        return Err(MapError::NotMapped);
    }
    let pa = *entry & 0xffff_f000;
    *entry = 0;
    Ok(pa)
}

/// Change permissions while retaining the physical frame.
pub fn protect_page(entries: &mut [u32], index: usize, kind: Kind) -> Result<(), MapError> {
    let entry = entries.get_mut(index).ok_or(MapError::IndexOutOfRange)?;
    if *entry & 0b10 == 0 {
        return Err(MapError::NotMapped);
    }
    *entry = small_page(*entry & 0xffff_f000, kind);
    Ok(())
}

/// Translate a byte address through a small-page table slice.
pub fn walk_page(entries: &[u32], index: usize, offset: u64) -> Result<u64, MapError> {
    if offset >= 4096 {
        return Err(MapError::Unaligned);
    }
    let entry = *entries.get(index).ok_or(MapError::IndexOutOfRange)?;
    if entry & 0b10 == 0 {
        return Err(MapError::NotMapped);
    }
    Ok(((entry & 0xffff_f000) as u64) | offset)
}

#[cfg(test)]
mod dynamic_table_tests {
    use super::*;

    #[test]
    fn map_walk_protect_and_unmap_preserve_frame_identity() {
        let mut entries = [0u32; 4];
        map_page(&mut entries, 2, 0x1234_5000, Kind::UserData).unwrap();
        assert_eq!(walk_page(&entries, 2, 0x321), Ok(0x1234_5321));
        protect_page(&mut entries, 2, Kind::UserRodata).unwrap();
        assert_eq!(entries[2] & (1 << 4), 1 << 4);
        assert_eq!(walk_page(&entries, 2, 0xfff), Ok(0x1234_5fff));
        assert_eq!(unmap_page(&mut entries, 2), Ok(0x1234_5000));
        assert_eq!(walk_page(&entries, 2, 0), Err(MapError::NotMapped));
    }

    #[test]
    fn rejects_conflicts_alignment_and_address_width() {
        let mut entries = [0u32; 1];
        assert_eq!(
            map_page(&mut entries, 0, 0x1001, Kind::UserData),
            Err(MapError::Unaligned)
        );
        assert_eq!(
            map_page(&mut entries, 0, 0x1_0000_0000, Kind::UserData),
            Err(MapError::AddressOutOfRange)
        );
        map_page(&mut entries, 0, 0x2000, Kind::UserData).unwrap();
        assert_eq!(
            map_page(&mut entries, 0, 0x3000, Kind::UserData),
            Err(MapError::AlreadyMapped)
        );
    }
}


/// Check PL0 access permissions for a valid 4 KiB small-page descriptor.
pub fn permits(desc: u32, write: bool) -> bool {
    if desc & 0b10 == 0 {
        return false;
    }
    let ap = ((desc >> 4) & 0b11) | (((desc >> 9) & 1) << 2);
    ap & 0b11 == 0b11 && (!write || ap & 0b100 == 0)
}

#[cfg(test)]
mod permission_tests {
    use super::*;

    #[test]
    fn user_permissions_enforce_read_only_text_and_kernel_separation() {
        assert!(permits(small_page(0x1000, Kind::UserData), true));
        assert!(permits(small_page(0x2000, Kind::UserText), false));
        assert!(!permits(small_page(0x2000, Kind::UserText), true));
        assert!(!permits(small_page(0x3000, Kind::Data), false));
    }
}
