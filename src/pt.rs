//! AArch64 stage-1 descriptor encoding (4 KiB granule). Pure; no hardware access.

pub const VALID: u64 = 1;
pub const TABLE: u64 = 0b11;
pub const PAGE_DESC: u64 = 0b11;
pub const BLOCK: u64 = 0b01;
pub const AF: u64 = 1 << 10;
pub const SH_INNER: u64 = 0b11 << 8;
pub const AP_EL0: u64 = 1 << 6; // AP[1]=1: accessible from EL0
pub const AP_RO: u64 = 1 << 7; // AP[2]=1: read-only at EL1
pub const PXN: u64 = 1 << 53;
pub const UXN: u64 = 1 << 54;
pub const ATTR_DEVICE: u64 = 0 << 2; // MAIR index 0
pub const ATTR_NORMAL: u64 = 1 << 2; // MAIR index 1
pub const ADDR_MASK: u64 = 0x0000_ffff_ffff_f000;

pub const MAIR: u64 = 0x04 | (0xff << 8); // idx0 Device-nGnRE, idx1 Normal WB

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Rodata,
    Data,
    Device,
    UserText,
    UserRodata,
    UserData,
}

pub fn attrs(kind: Kind) -> u64 {
    match kind {
        Kind::Text => AF | SH_INNER | ATTR_NORMAL | AP_RO | UXN,
        Kind::Rodata => AF | SH_INNER | ATTR_NORMAL | AP_RO | PXN | UXN,
        Kind::Data => AF | SH_INNER | ATTR_NORMAL | PXN | UXN,
        // Device memory is outer-shareable by definition; SH bits ignored but set to 0b10.
        Kind::Device => AF | (0b10 << 8) | ATTR_DEVICE | PXN | UXN,
        Kind::UserText => AF | SH_INNER | ATTR_NORMAL | AP_EL0 | AP_RO | PXN,
        Kind::UserRodata => AF | SH_INNER | ATTR_NORMAL | AP_EL0 | AP_RO | PXN | UXN,
        Kind::UserData => AF | SH_INNER | ATTR_NORMAL | AP_EL0 | PXN | UXN,
    }
}

pub fn table_desc(next: u64) -> u64 {
    (next & ADDR_MASK) | TABLE
}
pub fn block_desc(pa: u64, kind: Kind) -> u64 {
    (pa & ADDR_MASK) | BLOCK | attrs(kind)
}
pub fn page_desc(pa: u64, kind: Kind) -> u64 {
    (pa & ADDR_MASK) | PAGE_DESC | attrs(kind)
}

/// TCR_EL1 for a 39-bit TTBR0 space, 4 KiB granule, WB-WA inner/outer cacheable,
/// inner-shareable, TTBR1 walks disabled. `ips` is ID_AA64MMFR0_EL1.PARange (0..=6).
pub fn tcr(ips: u64) -> u64 {
    let t0sz = 64 - 39;
    t0sz | (0b01 << 8) | (0b01 << 10) | (0b11 << 12) | (1 << 23) | ((ips & 7) << 32)
}

/// Writable and executable at once is never produced by `attrs`.
pub fn is_wx(desc: u64) -> bool {
    desc & AP_RO == 0 && (desc & PXN == 0 || desc & UXN == 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    IndexOutOfRange,
    Unaligned,
    AddressOutOfRange,
    AlreadyMapped,
    NotMapped,
}

/// Install a 4 KiB leaf mapping in an already allocated level-3 table.
pub fn map_page(entries: &mut [u64], index: usize, pa: u64, kind: Kind) -> Result<(), MapError> {
    let entry = entries.get_mut(index).ok_or(MapError::IndexOutOfRange)?;
    if !pa.is_multiple_of(4096) {
        return Err(MapError::Unaligned);
    }
    if pa & !ADDR_MASK != 0 {
        return Err(MapError::AddressOutOfRange);
    }
    if *entry & VALID != 0 {
        return Err(MapError::AlreadyMapped);
    }
    *entry = page_desc(pa, kind);
    Ok(())
}

/// Remove a 4 KiB leaf mapping and return its physical base.
pub fn unmap_page(entries: &mut [u64], index: usize) -> Result<u64, MapError> {
    let entry = entries.get_mut(index).ok_or(MapError::IndexOutOfRange)?;
    if *entry & 0b11 != PAGE_DESC {
        return Err(MapError::NotMapped);
    }
    let pa = *entry & ADDR_MASK;
    *entry = 0;
    Ok(pa)
}

/// Change leaf permissions while retaining the physical frame.
pub fn protect_page(entries: &mut [u64], index: usize, kind: Kind) -> Result<(), MapError> {
    let entry = entries.get_mut(index).ok_or(MapError::IndexOutOfRange)?;
    if *entry & 0b11 != PAGE_DESC {
        return Err(MapError::NotMapped);
    }
    *entry = page_desc(*entry & ADDR_MASK, kind);
    Ok(())
}

/// Translate a byte address through a leaf-table slice.
pub fn walk_page(entries: &[u64], index: usize, offset: u64) -> Result<u64, MapError> {
    if offset >= 4096 {
        return Err(MapError::Unaligned);
    }
    let entry = *entries.get(index).ok_or(MapError::IndexOutOfRange)?;
    if entry & 0b11 != PAGE_DESC {
        return Err(MapError::NotMapped);
    }
    Ok((entry & ADDR_MASK) | offset)
}

#[cfg(test)]
mod dynamic_table_tests {
    use super::*;

    #[test]
    fn map_walk_protect_and_unmap_preserve_frame_identity() {
        let mut entries = [0u64; 4];
        map_page(&mut entries, 2, 0x1234_5000, Kind::UserData).unwrap();
        assert_eq!(walk_page(&entries, 2, 0x321), Ok(0x1234_5321));
        protect_page(&mut entries, 2, Kind::UserRodata).unwrap();
        assert_eq!(entries[2] & AP_RO, AP_RO);
        assert_eq!(walk_page(&entries, 2, 0xfff), Ok(0x1234_5fff));
        assert_eq!(unmap_page(&mut entries, 2), Ok(0x1234_5000));
        assert_eq!(walk_page(&entries, 2, 0), Err(MapError::NotMapped));
    }

    #[test]
    fn rejects_conflicts_alignment_and_invalid_indices() {
        let mut entries = [0u64; 1];
        assert_eq!(
            map_page(&mut entries, 0, 0x1001, Kind::UserData),
            Err(MapError::Unaligned)
        );
        map_page(&mut entries, 0, 0x2000, Kind::UserData).unwrap();
        assert_eq!(
            map_page(&mut entries, 0, 0x3000, Kind::UserData),
            Err(MapError::AlreadyMapped)
        );
        assert_eq!(
            map_page(&mut entries, 1, 0x3000, Kind::UserData),
            Err(MapError::IndexOutOfRange)
        );
    }
}


/// Check EL0 access permissions for a valid 4 KiB leaf descriptor.
pub fn permits(desc: u64, write: bool) -> bool {
    desc & 0b11 == PAGE_DESC
        && desc & AP_EL0 != 0
        && (!write || desc & AP_RO == 0)
}

#[cfg(test)]
mod permission_tests {
    use super::*;

    #[test]
    fn user_permissions_enforce_read_only_text_and_kernel_separation() {
        assert!(permits(page_desc(0x1000, Kind::UserData), true));
        assert!(permits(page_desc(0x2000, Kind::UserText), false));
        assert!(!permits(page_desc(0x2000, Kind::UserText), true));
        assert!(!permits(page_desc(0x3000, Kind::Data), false));
    }
}
