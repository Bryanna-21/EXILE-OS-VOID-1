//! Explicit, bounded, read-only GPT partition metadata audit.
use crate::drivers::storage::{BlockDevice, SECTOR};
use crate::error::{KernelError, Result};

const GPT_SIGNATURE: &[u8; 8] = b"EFI PART";
const MAX_GPT_ENTRIES: u32 = 128;
const MIN_HEADER_SIZE: u32 = 92;
const MAX_ENTRY_SIZE: u32 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GptAuditReport {
    pub primary_signature_valid: bool,
    pub primary_header_size_valid: bool,
    pub primary_header_crc_valid: bool,
    pub primary_revision_supported: bool,
    pub primary_reserved_field_zero: bool,
    pub protective_mbr_signature_valid: bool,
    pub protective_mbr_entry_count: u32,
    pub protective_mbr_entry_valid: bool,
    pub protective_mbr_hybrid_entry_count: u32,
    pub primary_current_lba_valid: bool,
    pub primary_backup_lba_valid: bool,
    pub usable_lba_range_valid: bool,
    pub disk_guid_nonzero: bool,
    pub entry_count: u32,
    pub entry_size: u32,
    pub entry_array_bounds_valid: bool,
    pub primary_entry_array_before_usable_range: bool,
    pub entry_array_crc_valid: Option<bool>,
    pub used_entries: u32,
    pub invalid_partition_entries: u32,
    pub invalid_type_guids: u32,
    pub invalid_unique_guids: u32,
    pub duplicate_unique_guids: u32,
    pub entries_with_reserved_attributes: u32,
    pub entries_with_invalid_names: u32,
    pub overlapping_partition_pairs: u32,
    pub backup_header_at_last_lba: Option<bool>,
    pub backup_header_signature_valid: Option<bool>,
    pub backup_header_crc_valid: Option<bool>,
    pub backup_revision_supported: Option<bool>,
    pub backup_reserved_field_zero: Option<bool>,
    pub backup_header_reciprocal: Option<bool>,
    pub backup_entry_array_bounds_valid: Option<bool>,
    pub backup_entry_array_adjacent_to_header: Option<bool>,
    pub backup_entry_array_crc_valid: Option<bool>,
    pub backup_entry_array_matches_primary: Option<bool>,
}

fn crc32_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    crc
}

fn crc32(bytes: &[u8]) -> u32 {
    !crc32_update(!0, bytes)
}

fn read_bytes<D: BlockDevice>(
    device: &mut D,
    start: u64,
    offset: u64,
    out: &mut [u8],
) -> Result<()> {
    let mut absolute = offset;
    let mut written = 0usize;
    let mut sector = [0u8; SECTOR];
    while written < out.len() {
        let lba = start
            .checked_add(absolute / SECTOR as u64)
            .ok_or(KernelError::Corrupt)?;
        let within = (absolute % SECTOR as u64) as usize;
        device.read(lba, &mut sector)?;
        let count = core::cmp::min(SECTOR - within, out.len() - written);
        out[written..written + count].copy_from_slice(&sector[within..within + count]);
        written += count;
        absolute = absolute
            .checked_add(count as u64)
            .ok_or(KernelError::Corrupt)?;
    }
    Ok(())
}

fn valid_utf16_name(bytes: &[u8]) -> bool {
    if bytes.len() < 72 {
        return false;
    }
    let mut index = 0usize;
    while index < 36 {
        let offset = index * 2;
        let unit = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        if unit == 0 {
            return bytes[offset..72].iter().all(|byte| *byte == 0);
        }
        if (0xd800..=0xdbff).contains(&unit) {
            index += 1;
            if index >= 36 {
                return false;
            }
            let low_offset = index * 2;
            let low = u16::from_le_bytes([bytes[low_offset], bytes[low_offset + 1]]);
            if !(0xdc00..=0xdfff).contains(&low) {
                return false;
            }
        } else if (0xdc00..=0xdfff).contains(&unit) {
            return false;
        }
        index += 1;
    }
    true
}

fn header_crc_valid(header: &[u8; SECTOR]) -> bool {
    let size = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;
    if !(MIN_HEADER_SIZE as usize..=SECTOR).contains(&size) {
        return false;
    }
    let expected = u32::from_le_bytes([header[16], header[17], header[18], header[19]]);
    let mut copy = *header;
    copy[16..20].fill(0);
    crc32(&copy[..size]) == expected
}

/// Audit a GPT primary header, bounded entry array, and reciprocal backup header.
/// This operation never writes and is not called by filesystem mount.
pub fn audit<D: BlockDevice>(device: &mut D) -> Result<GptAuditReport> {
    if device.sector_count() < 3 {
        return Err(KernelError::Corrupt);
    }
    let mut header = [0u8; SECTOR];
    device.read(1, &mut header)?;
    let signature = &header[..8] == GPT_SIGNATURE;
    let header_size = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
    let size_valid = (MIN_HEADER_SIZE..=SECTOR as u32).contains(&header_size);
    let header_crc = signature && size_valid && header_crc_valid(&header);
    let revision = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let revision_supported = revision == 0x0001_0000;
    let reserved_field_zero = header[20..24].iter().all(|byte| *byte == 0);
    let current = u64::from_le_bytes(
        header[24..32]
            .try_into()
            .map_err(|_| KernelError::Corrupt)?,
    );
    let backup = u64::from_le_bytes(
        header[32..40]
            .try_into()
            .map_err(|_| KernelError::Corrupt)?,
    );
    let first_usable = u64::from_le_bytes(
        header[40..48]
            .try_into()
            .map_err(|_| KernelError::Corrupt)?,
    );
    let last_usable = u64::from_le_bytes(
        header[48..56]
            .try_into()
            .map_err(|_| KernelError::Corrupt)?,
    );
    let disk_guid_nonzero = header[56..72].iter().any(|byte| *byte != 0);
    let entries_lba = u64::from_le_bytes(
        header[72..80]
            .try_into()
            .map_err(|_| KernelError::Corrupt)?,
    );
    let entry_count = u32::from_le_bytes(
        header[80..84]
            .try_into()
            .map_err(|_| KernelError::Corrupt)?,
    );
    let entry_size = u32::from_le_bytes(
        header[84..88]
            .try_into()
            .map_err(|_| KernelError::Corrupt)?,
    );
    let expected_array_crc = u32::from_le_bytes(
        header[88..92]
            .try_into()
            .map_err(|_| KernelError::Corrupt)?,
    );
    let sectors = device.sector_count();
    let mut protective_mbr = [0u8; SECTOR];
    device.read(0, &mut protective_mbr)?;
    let protective_mbr_signature_valid = protective_mbr[510..512] == [0x55, 0xaa];
    let expected_protective_size =
        core::cmp::min(sectors.saturating_sub(1), u64::from(u32::MAX)) as u32;
    let mut protective_mbr_entry_count = 0u32;
    let mut protective_mbr_hybrid_entry_count = 0u32;
    let mut protective_mbr_entry_valid = false;
    for index in 0..4 {
        let offset = 446 + index * 16;
        let entry = &protective_mbr[offset..offset + 16];
        if entry.iter().all(|byte| *byte == 0) {
            continue;
        }
        let partition_type = entry[4];
        let start_lba = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]);
        let sector_count = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]);
        if partition_type == 0xee {
            protective_mbr_entry_count = protective_mbr_entry_count.saturating_add(1);
            protective_mbr_entry_valid =
                entry[0] == 0 && start_lba == 1 && sector_count == expected_protective_size;
        } else {
            protective_mbr_hybrid_entry_count = protective_mbr_hybrid_entry_count.saturating_add(1);
        }
    }
    protective_mbr_entry_valid &= protective_mbr_entry_count == 1;
    let usable_valid = first_usable >= 2 && first_usable <= last_usable && last_usable < sectors;
    let backup_valid = backup > 1 && backup < sectors && backup != current;
    let current_valid = current == 1;
    let entries_shape_valid = entry_count > 0
        && entry_count <= MAX_GPT_ENTRIES
        && (128..=MAX_ENTRY_SIZE).contains(&entry_size)
        && entry_size % 8 == 0;
    let array_bytes = u64::from(entry_count).checked_mul(u64::from(entry_size));
    let array_sectors = array_bytes.map(|bytes| bytes.div_ceil(SECTOR as u64));
    let array_end = array_sectors.and_then(|count| entries_lba.checked_add(count));
    let array_bounds = entries_shape_valid
        && matches!((array_bytes, array_end), (Some(bytes), Some(end)) if bytes != 0 && entries_lba >= 2 && end <= sectors && (backup_valid && end <= backup));
    let primary_entry_array_before_usable_range =
        array_bounds && matches!(array_end, Some(end) if end <= first_usable);
    let array_crc = if array_bounds {
        let bytes = array_bytes.ok_or(KernelError::Corrupt)?;
        let mut crc = !0u32;
        let mut consumed = 0u64;
        let mut sector = [0u8; SECTOR];
        while consumed < bytes {
            let lba = entries_lba
                .checked_add(consumed / SECTOR as u64)
                .ok_or(KernelError::Corrupt)?;
            device.read(lba, &mut sector)?;
            let take = core::cmp::min(SECTOR as u64, bytes - consumed) as usize;
            crc = crc32_update(crc, &sector[..take]);
            consumed += take as u64;
        }
        Some(!crc == expected_array_crc)
    } else {
        None
    };

    let mut used = 0u32;
    let mut invalid = 0u32;
    let mut invalid_type_guids = 0u32;
    let mut invalid_unique_guids = 0u32;
    let mut duplicate_unique_guids = 0u32;
    let mut reserved_attributes = 0u32;
    let mut invalid_names = 0u32;
    let mut overlaps = 0u32;
    let mut starts = [0u64; MAX_GPT_ENTRIES as usize];
    let mut ends = [0u64; MAX_GPT_ENTRIES as usize];
    let mut valid = [false; MAX_GPT_ENTRIES as usize];
    let mut unique_guids = [[0u8; 16]; MAX_GPT_ENTRIES as usize];
    let mut unique_guid_valid = [false; MAX_GPT_ENTRIES as usize];
    if array_bounds {
        let size = entry_size as usize;
        let mut entry = [0u8; MAX_ENTRY_SIZE as usize];
        for index in 0..entry_count as usize {
            read_bytes(
                device,
                entries_lba,
                (index * size) as u64,
                &mut entry[..size],
            )?;
            // GPT marks an unused entry by zeroing the entire entry, not
            // merely its type GUID. Nonzero metadata with a zero type GUID
            // is malformed and must remain visible to the audit.
            if entry[..size].iter().all(|byte| *byte == 0) {
                continue;
            }
            used = used.saturating_add(1);
            if entry[..16].iter().all(|byte| *byte == 0) {
                invalid_type_guids = invalid_type_guids.saturating_add(1);
            }
            let unique_guid_is_zero = entry[16..32].iter().all(|byte| *byte == 0);
            if unique_guid_is_zero {
                invalid_unique_guids = invalid_unique_guids.saturating_add(1);
            } else {
                let mut duplicate = false;
                for previous in 0..index {
                    if unique_guid_valid[previous]
                        && unique_guids[previous].as_slice() == &entry[16..32]
                    {
                        duplicate = true;
                        break;
                    }
                }
                if duplicate {
                    duplicate_unique_guids = duplicate_unique_guids.saturating_add(1);
                }
                unique_guids[index].copy_from_slice(&entry[16..32]);
                unique_guid_valid[index] = true;
            }
            let attributes =
                u64::from_le_bytes(entry[48..56].try_into().map_err(|_| KernelError::Corrupt)?);
            if attributes & 0x0000_ffff_ffff_fff8 != 0 {
                reserved_attributes = reserved_attributes.saturating_add(1);
            }
            if !valid_utf16_name(&entry[56..128]) {
                invalid_names = invalid_names.saturating_add(1);
            }
            let first =
                u64::from_le_bytes(entry[32..40].try_into().map_err(|_| KernelError::Corrupt)?);
            let last =
                u64::from_le_bytes(entry[40..48].try_into().map_err(|_| KernelError::Corrupt)?);
            let end = last.checked_add(1);
            let is_valid =
                first >= first_usable && first <= last && last <= last_usable && end.is_some();
            if is_valid {
                starts[index] = first;
                ends[index] = end.ok_or(KernelError::Corrupt)?;
                valid[index] = true;
            } else {
                invalid = invalid.saturating_add(1);
            }
        }
        for left in 0..entry_count as usize {
            if !valid[left] {
                continue;
            }
            for right in left + 1..entry_count as usize {
                if valid[right] && starts[left] < ends[right] && starts[right] < ends[left] {
                    overlaps = overlaps.saturating_add(1);
                }
            }
        }
    }

    let (
        backup_signature,
        backup_crc,
        backup_revision,
        backup_reserved_zero,
        reciprocal,
        backup_array_bounds,
        backup_array_adjacent,
        backup_array_crc,
        backup_array_matches,
    ) = if backup_valid {
        let mut backup_header = [0u8; SECTOR];
        device.read(backup, &mut backup_header)?;
        let backup_signature = &backup_header[..8] == GPT_SIGNATURE;
        let backup_size = u32::from_le_bytes([
            backup_header[12],
            backup_header[13],
            backup_header[14],
            backup_header[15],
        ]);
        let backup_crc = backup_signature
            && (MIN_HEADER_SIZE..=SECTOR as u32).contains(&backup_size)
            && header_crc_valid(&backup_header);
        let backup_revision = u32::from_le_bytes([
            backup_header[8],
            backup_header[9],
            backup_header[10],
            backup_header[11],
        ]) == 0x0001_0000;
        let backup_reserved_zero = backup_header[20..24].iter().all(|byte| *byte == 0);
        let backup_current = u64::from_le_bytes(
            backup_header[24..32]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let backup_peer = u64::from_le_bytes(
            backup_header[32..40]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let backup_first = u64::from_le_bytes(
            backup_header[40..48]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let backup_last = u64::from_le_bytes(
            backup_header[48..56]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let backup_entries_lba = u64::from_le_bytes(
            backup_header[72..80]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let backup_entry_count = u32::from_le_bytes(
            backup_header[80..84]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let backup_entry_size = u32::from_le_bytes(
            backup_header[84..88]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let backup_expected_array_crc = u32::from_le_bytes(
            backup_header[88..92]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let reciprocal = backup_current == backup
            && backup_peer == current
            && backup_header[56..72] == header[56..72]
            && backup_first == first_usable
            && backup_last == last_usable
            && backup_entry_count == entry_count
            && backup_entry_size == entry_size
            && backup_expected_array_crc == expected_array_crc;
        let backup_bytes = u64::from(backup_entry_count).checked_mul(u64::from(backup_entry_size));
        let backup_sectors = backup_bytes.map(|bytes| bytes.div_ceil(SECTOR as u64));
        let backup_end = backup_sectors.and_then(|count| backup_entries_lba.checked_add(count));
        let backup_array_bounds = backup_signature
            && backup_crc
            && backup_entry_count == entry_count
            && backup_entry_size == entry_size
            && entries_shape_valid
            && matches!((backup_bytes, backup_end), (Some(bytes), Some(end)) if bytes != 0 && backup_entries_lba > last_usable && end <= backup);
        let backup_array_adjacent =
            backup_array_bounds && matches!(backup_end, Some(end) if end == backup);
        let (backup_array_crc, backup_array_matches) = if backup_array_bounds && array_bounds {
            let bytes = backup_bytes.ok_or(KernelError::Corrupt)?;
            let mut crc = !0u32;
            let mut matches_primary = true;
            let mut consumed = 0u64;
            let mut primary_sector = [0u8; SECTOR];
            let mut backup_sector = [0u8; SECTOR];
            while consumed < bytes {
                let offset = consumed / SECTOR as u64;
                let primary_lba = entries_lba
                    .checked_add(offset)
                    .ok_or(KernelError::Corrupt)?;
                let backup_lba = backup_entries_lba
                    .checked_add(offset)
                    .ok_or(KernelError::Corrupt)?;
                device.read(primary_lba, &mut primary_sector)?;
                device.read(backup_lba, &mut backup_sector)?;
                let take = core::cmp::min(SECTOR as u64, bytes - consumed) as usize;
                crc = crc32_update(crc, &backup_sector[..take]);
                if primary_sector[..take] != backup_sector[..take] {
                    matches_primary = false;
                }
                consumed += take as u64;
            }
            (
                Some(!crc == backup_expected_array_crc),
                Some(matches_primary),
            )
        } else {
            (Some(false), Some(false))
        };
        (
            Some(backup_signature),
            Some(backup_crc),
            Some(backup_revision),
            Some(backup_reserved_zero),
            Some(reciprocal),
            Some(backup_array_bounds),
            Some(backup_array_adjacent),
            backup_array_crc,
            backup_array_matches,
        )
    } else {
        (None, None, None, None, None, None, None, None, None)
    };

    Ok(GptAuditReport {
        primary_signature_valid: signature,
        primary_header_size_valid: size_valid,
        primary_header_crc_valid: header_crc,
        primary_revision_supported: revision_supported,
        primary_reserved_field_zero: reserved_field_zero,
        protective_mbr_signature_valid,
        protective_mbr_entry_count,
        protective_mbr_entry_valid,
        protective_mbr_hybrid_entry_count,
        primary_current_lba_valid: current_valid,
        primary_backup_lba_valid: backup_valid,
        usable_lba_range_valid: usable_valid,
        disk_guid_nonzero,
        entry_count,
        entry_size,
        entry_array_bounds_valid: array_bounds,
        primary_entry_array_before_usable_range,
        entry_array_crc_valid: array_crc,
        used_entries: used,
        invalid_partition_entries: invalid,
        invalid_type_guids,
        invalid_unique_guids,
        duplicate_unique_guids,
        entries_with_reserved_attributes: reserved_attributes,
        entries_with_invalid_names: invalid_names,
        overlapping_partition_pairs: overlaps,
        backup_header_at_last_lba: backup_valid.then_some(backup == sectors - 1),
        backup_header_signature_valid: backup_signature,
        backup_header_crc_valid: backup_crc,
        backup_revision_supported: backup_revision,
        backup_reserved_field_zero: backup_reserved_zero,
        backup_header_reciprocal: reciprocal,
        backup_entry_array_bounds_valid: backup_array_bounds,
        backup_entry_array_adjacent_to_header: backup_array_adjacent,
        backup_entry_array_crc_valid: backup_array_crc,
        backup_entry_array_matches_primary: backup_array_matches,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;
    use std::vec::Vec;

    struct Disk {
        sectors: Vec<[u8; SECTOR]>,
    }
    impl BlockDevice for Disk {
        fn sector_count(&self) -> u64 {
            self.sectors.len() as u64
        }
        fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
            *out = *self.sectors.get(sector as usize).ok_or(KernelError::Io)?;
            Ok(())
        }
        fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
            *self
                .sectors
                .get_mut(sector as usize)
                .ok_or(KernelError::Io)? = *data;
            Ok(())
        }

        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    fn put64(buf: &mut [u8], at: usize, value: u64) {
        buf[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    fn put32(buf: &mut [u8], at: usize, value: u32) {
        buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn seal_header(h: &mut [u8; SECTOR]) {
        h[16..20].fill(0);
        let size = u32::from_le_bytes(h[12..16].try_into().unwrap()) as usize;
        let checksum = crc32(&h[..size]);
        put32(h, 16, checksum);
    }
    fn update_array_crcs(disk: &mut Disk) {
        let crc = crc32(&disk.sectors[2]);
        put32(&mut disk.sectors[1], 88, crc);
        seal_header(&mut disk.sectors[1]);
        put32(&mut disk.sectors[127], 88, crc);
        seal_header(&mut disk.sectors[127]);
    }

    fn fixture() -> Disk {
        let mut sectors = vec![[0u8; SECTOR]; 128];
        let mut protective_mbr = [0u8; SECTOR];
        protective_mbr[446 + 1..446 + 4].copy_from_slice(&[0, 2, 0]);
        protective_mbr[446 + 4] = 0xee;
        protective_mbr[446 + 5..446 + 8].copy_from_slice(&[0xff, 0xff, 0xff]);
        put32(&mut protective_mbr, 446 + 8, 1);
        put32(&mut protective_mbr, 446 + 12, 127);
        protective_mbr[510..512].copy_from_slice(&[0x55, 0xaa]);
        sectors[0] = protective_mbr;
        let mut entries = [0u8; SECTOR];
        entries[..16].copy_from_slice(&[1; 16]);
        entries[16..32].copy_from_slice(&[2; 16]);
        put64(&mut entries, 32, 40);
        put64(&mut entries, 40, 49);
        sectors[2] = entries;
        sectors[126] = entries;
        let array_crc = crc32(&entries);
        let mut primary = [0u8; SECTOR];
        primary[..8].copy_from_slice(GPT_SIGNATURE);
        put32(&mut primary, 8, 0x0001_0000);
        put32(&mut primary, 12, 92);
        put64(&mut primary, 24, 1);
        put64(&mut primary, 32, 127);
        put64(&mut primary, 40, 34);
        put64(&mut primary, 48, 125);
        primary[56..72].copy_from_slice(&[3; 16]);
        put64(&mut primary, 72, 2);
        put32(&mut primary, 80, 4);
        put32(&mut primary, 84, 128);
        put32(&mut primary, 88, array_crc);
        seal_header(&mut primary);
        sectors[1] = primary;
        let mut backup = primary;
        put64(&mut backup, 24, 127);
        put64(&mut backup, 32, 1);
        put64(&mut backup, 72, 126);
        seal_header(&mut backup);
        sectors[127] = backup;
        Disk { sectors }
    }

    #[test]
    fn valid_primary_and_backup_gpt_audit_is_read_only() {
        let mut disk = fixture();
        let before = disk.sectors.clone();
        let report = audit(&mut disk).unwrap();
        assert!(report.primary_signature_valid);
        assert!(report.primary_header_crc_valid);
        assert!(report.primary_revision_supported);
        assert!(report.primary_reserved_field_zero);
        assert!(report.protective_mbr_signature_valid);
        assert_eq!(report.protective_mbr_entry_count, 1);
        assert!(report.protective_mbr_entry_valid);
        assert_eq!(report.protective_mbr_hybrid_entry_count, 0);
        assert!(report.entry_array_bounds_valid);
        assert!(report.primary_entry_array_before_usable_range);
        assert_eq!(report.backup_header_at_last_lba, Some(true));
        assert_eq!(report.backup_entry_array_adjacent_to_header, Some(true));
        assert_eq!(report.entry_array_crc_valid, Some(true));
        assert_eq!(report.used_entries, 1);
        assert_eq!(report.invalid_partition_entries, 0);
        assert_eq!(report.invalid_type_guids, 0);
        assert_eq!(report.invalid_unique_guids, 0);
        assert_eq!(report.duplicate_unique_guids, 0);
        assert_eq!(report.entries_with_reserved_attributes, 0);
        assert_eq!(report.entries_with_invalid_names, 0);
        assert_eq!(report.backup_header_signature_valid, Some(true));
        assert_eq!(report.backup_header_crc_valid, Some(true));
        assert_eq!(report.backup_revision_supported, Some(true));
        assert_eq!(report.backup_reserved_field_zero, Some(true));
        assert_eq!(report.backup_header_reciprocal, Some(true));
        assert_eq!(report.backup_entry_array_bounds_valid, Some(true));
        assert_eq!(report.backup_entry_array_crc_valid, Some(true));
        assert_eq!(report.backup_entry_array_matches_primary, Some(true));
        assert_eq!(disk.sectors, before);
    }

    #[test]
    fn gpt_audit_detects_invalid_protective_mbr_and_hybrid_entries() {
        let mut disk = fixture();
        disk.sectors[0][510] = 0;
        let hybrid = 446 + 16;
        disk.sectors[0][hybrid + 4] = 0x83;
        put32(&mut disk.sectors[0], hybrid + 8, 40);
        put32(&mut disk.sectors[0], hybrid + 12, 20);
        let report = audit(&mut disk).unwrap();
        assert!(!report.protective_mbr_signature_valid);
        assert_eq!(report.protective_mbr_entry_count, 1);
        assert!(report.protective_mbr_entry_valid);
        assert_eq!(report.protective_mbr_hybrid_entry_count, 1);
    }

    #[test]
    fn gpt_audit_reports_primary_and_backup_revision_and_reserved_fields() {
        let mut disk = fixture();
        put32(&mut disk.sectors[1], 8, 0x0002_0000);
        disk.sectors[1][20] = 1;
        seal_header(&mut disk.sectors[1]);
        put32(&mut disk.sectors[127], 8, 0x0002_0000);
        disk.sectors[127][20] = 1;
        seal_header(&mut disk.sectors[127]);
        let report = audit(&mut disk).unwrap();
        assert!(report.primary_header_crc_valid);
        assert!(!report.primary_revision_supported);
        assert!(!report.primary_reserved_field_zero);
        assert_eq!(report.backup_header_crc_valid, Some(true));
        assert_eq!(report.backup_revision_supported, Some(false));
        assert_eq!(report.backup_reserved_field_zero, Some(false));
    }

    #[test]
    fn gpt_audit_detects_header_crc_and_array_crc_corruption() {
        let mut disk = fixture();
        disk.sectors[1][20] ^= 1;
        disk.sectors[2][0] ^= 1;
        let report = audit(&mut disk).unwrap();
        assert!(!report.primary_header_crc_valid);
        assert_eq!(report.entry_array_crc_valid, Some(false));
    }

    #[test]
    fn gpt_audit_rejects_entry_array_outside_device() {
        let mut disk = fixture();
        put64(&mut disk.sectors[1], 72, 127);
        seal_header(&mut disk.sectors[1]);
        let report = audit(&mut disk).unwrap();
        assert!(!report.entry_array_bounds_valid);
        assert_eq!(report.entry_array_crc_valid, None);
    }

    #[test]
    fn gpt_audit_detects_backup_entry_array_crc_and_content_mismatch() {
        let mut disk = fixture();
        disk.sectors[126][0] ^= 1;
        let report = audit(&mut disk).unwrap();
        assert_eq!(report.backup_entry_array_bounds_valid, Some(true));
        assert_eq!(report.backup_entry_array_crc_valid, Some(false));
        assert_eq!(report.backup_entry_array_matches_primary, Some(false));
    }

    #[test]
    fn gpt_audit_reports_primary_array_overlapping_usable_range() {
        let mut disk = fixture();
        put64(&mut disk.sectors[1], 72, 40);
        seal_header(&mut disk.sectors[1]);
        let report = audit(&mut disk).unwrap();
        assert!(report.entry_array_bounds_valid);
        assert!(!report.primary_entry_array_before_usable_range);
    }

    #[test]
    fn gpt_audit_reports_backup_header_not_at_final_lba() {
        let mut disk = fixture();
        put64(&mut disk.sectors[1], 32, 126);
        seal_header(&mut disk.sectors[1]);
        let report = audit(&mut disk).unwrap();
        assert_eq!(report.backup_header_at_last_lba, Some(false));
    }

    #[test]
    fn gpt_audit_rejects_backup_entry_array_inside_usable_range() {
        let mut disk = fixture();
        put64(&mut disk.sectors[127], 72, 100);
        seal_header(&mut disk.sectors[127]);
        let report = audit(&mut disk).unwrap();
        assert_eq!(report.backup_entry_array_bounds_valid, Some(false));
        assert_eq!(report.backup_entry_array_crc_valid, Some(false));
    }

    #[test]
    fn gpt_audit_reports_invalid_partition_entry_identity_and_metadata() {
        let mut disk = fixture();
        disk.sectors[2][..16].fill(0);
        disk.sectors[2][56..58].copy_from_slice(&0xd800u16.to_le_bytes());
        put64(&mut disk.sectors[2], 48, 1 << 3);

        let second = 128usize;
        disk.sectors[2][second..second + 16].copy_from_slice(&[9; 16]);
        disk.sectors[2][second + 16..second + 32].copy_from_slice(&[2; 16]);
        put64(&mut disk.sectors[2], second + 32, 50);
        put64(&mut disk.sectors[2], second + 40, 59);

        let third = 256usize;
        disk.sectors[2][third..third + 16].copy_from_slice(&[7; 16]);
        put64(&mut disk.sectors[2], third + 32, 60);
        put64(&mut disk.sectors[2], third + 40, 69);
        disk.sectors[126] = disk.sectors[2];
        update_array_crcs(&mut disk);

        let report = audit(&mut disk).unwrap();
        assert_eq!(report.invalid_type_guids, 1);
        assert_eq!(report.invalid_unique_guids, 1);
        assert_eq!(report.duplicate_unique_guids, 1);
        assert_eq!(report.entries_with_reserved_attributes, 1);
        assert_eq!(report.entries_with_invalid_names, 1);
    }

    #[test]
    fn gpt_audit_rejects_unpaired_surrogates_in_partition_names() {
        let mut disk = fixture();
        disk.sectors[2][56..58].copy_from_slice(&0xdc00u16.to_le_bytes());
        disk.sectors[126] = disk.sectors[2];
        update_array_crcs(&mut disk);
        let report = audit(&mut disk).unwrap();
        assert_eq!(report.entries_with_invalid_names, 1);
    }

    #[test]
    fn gpt_audit_reports_overlapping_partition_entries() {
        let mut disk = fixture();
        let mut entry = [0u8; 128];
        entry[..16].copy_from_slice(&[9; 16]);
        put64(&mut entry, 32, 45);
        put64(&mut entry, 40, 55);
        disk.sectors[2][128..256].copy_from_slice(&entry);
        let crc = crc32(&disk.sectors[2]);
        put32(&mut disk.sectors[1], 88, crc);
        seal_header(&mut disk.sectors[1]);
        let report = audit(&mut disk).unwrap();
        assert_eq!(report.overlapping_partition_pairs, 1);
    }
}
