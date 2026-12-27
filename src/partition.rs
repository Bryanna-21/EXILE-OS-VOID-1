//! Bounded MBR/EBR and GPT partition discovery plus isolated block-device views.
//!
//! Discovery rejects malformed or ambiguous tables rather than returning partially
//! trusted extents. It performs no writes and is deliberately separate from mount.
use crate::drivers::storage::{BlockDevice, SECTOR};
use crate::error::{KernelError, Result};

const MBR_SIGNATURE: [u8; 2] = [0x55, 0xaa];
const EXTENDED_TYPES: [u8; 3] = [0x05, 0x0f, 0x85];
const MAX_PARTITIONS: usize = 64;
const MAX_GPT_ENTRIES: usize = 128;
const MAX_EBR_HOPS: usize = 16;
const GPT_SIGNATURE: &[u8; 8] = b"EFI PART";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartitionScheme {
    Mbr,
    Gpt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Partition {
    pub first_lba: u64,
    pub sector_count: u64,
    /// MBR type byte; zero for GPT partitions.
    pub mbr_type: u8,
    /// GPT type GUID; zero for MBR partitions.
    pub type_guid: [u8; 16],
    /// GPT unique GUID; zero for MBR partitions.
    pub unique_guid: [u8; 16],
}

impl Partition {
    pub fn end_lba_exclusive(self) -> Result<u64> {
        self.first_lba
            .checked_add(self.sector_count)
            .ok_or(KernelError::Corrupt)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartitionTable {
    pub scheme: PartitionScheme,
    entries: [Option<Partition>; MAX_PARTITIONS],
    len: usize,
}

impl PartitionTable {
    /// Discover a complete, unambiguous partition table. GPT discovery requires
    /// matching, checksummed primary and backup metadata and a valid protective MBR.
    pub fn discover<D: BlockDevice>(device: &mut D) -> Result<Self> {
        if device.sector_count() < 2 {
            return Err(KernelError::Corrupt);
        }
        let mut mbr = [0u8; SECTOR];
        device.read(0, &mut mbr)?;
        if mbr[510..512] != MBR_SIGNATURE {
            return Err(KernelError::BadFormat);
        }
        let has_protective = mbr[446..510]
            .chunks_exact(16)
            .any(|entry| entry[4] == 0xee);
        let mut primary_header = [0u8; SECTOR];
        device.read(1, &mut primary_header)?;
        let has_gpt_header = &primary_header[..8] == GPT_SIGNATURE;
        if has_protective || has_gpt_header {
            Self::discover_gpt(device, &mbr)
        } else {
            Self::discover_mbr(device, &mbr)
        }
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, index: usize) -> Option<Partition> {
        if index >= self.len {
            None
        } else {
            self.entries[index]
        }
    }

    /// Open one discovered extent as an independently bounded block device.
    pub fn open<D: BlockDevice>(&self, device: D, index: usize) -> Result<PartitionDevice<D>> {
        let partition = self.get(index).ok_or(KernelError::NotFound)?;
        PartitionDevice::new(device, partition)
    }

    fn empty(scheme: PartitionScheme) -> Self {
        Self {
            scheme,
            entries: [None; MAX_PARTITIONS],
            len: 0,
        }
    }

    fn push(&mut self, partition: Partition) -> Result<()> {
        if self.len == MAX_PARTITIONS {
            return Err(KernelError::NoSpace);
        }
        if partition.sector_count == 0 {
            return Err(KernelError::Corrupt);
        }
        let end = partition.end_lba_exclusive()?;
        for prior in self.entries[..self.len].iter().flatten() {
            let prior_end = prior.end_lba_exclusive()?;
            if partition.first_lba < prior_end && prior.first_lba < end {
                return Err(KernelError::Corrupt);
            }
        }
        self.entries[self.len] = Some(partition);
        self.len += 1;
        Ok(())
    }

    fn discover_mbr<D: BlockDevice>(device: &mut D, mbr: &[u8; SECTOR]) -> Result<Self> {
        let capacity = device.sector_count();
        let mut table = Self::empty(PartitionScheme::Mbr);
        let mut extended = [(0u64, 0u64); 4];
        let mut extended_len = 0usize;
        for entry in mbr[446..510].chunks_exact(16) {
            if entry.iter().all(|byte| *byte == 0) {
                continue;
            }
            let status = entry[0];
            let kind = entry[4];
            let first = u64::from(u32::from_le_bytes([
                entry[8], entry[9], entry[10], entry[11],
            ]));
            let count = u64::from(u32::from_le_bytes([
                entry[12], entry[13], entry[14], entry[15],
            ]));
            if !matches!(status, 0 | 0x80) || kind == 0 || first == 0 || count == 0 {
                return Err(KernelError::Corrupt);
            }
            let end = first.checked_add(count).ok_or(KernelError::Corrupt)?;
            if end > capacity {
                return Err(KernelError::Corrupt);
            }
            if EXTENDED_TYPES.contains(&kind) {
                extended[extended_len] = (first, end);
                extended_len += 1;
            } else if kind == 0xee {
                return Err(KernelError::Corrupt);
            } else {
                table.push(Partition {
                    first_lba: first,
                    sector_count: count,
                    mbr_type: kind,
                    type_guid: [0; 16],
                    unique_guid: [0; 16],
                })?;
            }
        }

        for (left, &(left_start, left_end)) in extended.iter().take(extended_len).enumerate() {
            for partition in table.entries[..table.len].iter().flatten() {
                let partition_end = partition.end_lba_exclusive()?;
                if left_start < partition_end && partition.first_lba < left_end {
                    return Err(KernelError::Corrupt);
                }
            }
            for &(right_start, right_end) in extended.iter().take(left) {
                if left_start < right_end && right_start < left_end {
                    return Err(KernelError::Corrupt);
                }
            }
        }

        for (base, limit) in extended.into_iter().take(extended_len) {
            let mut current = base;
            let mut visited = [0u64; MAX_EBR_HOPS];
            let mut hops = 0usize;
            loop {
                if current < base || current >= limit || current >= capacity || hops == MAX_EBR_HOPS
                {
                    return Err(KernelError::Corrupt);
                }
                if visited[..hops].contains(&current) {
                    return Err(KernelError::Corrupt);
                }
                visited[hops] = current;
                hops += 1;

                let mut ebr = [0u8; SECTOR];
                device.read(current, &mut ebr)?;
                if ebr[510..512] != MBR_SIGNATURE {
                    return Err(KernelError::Corrupt);
                }
                for entry in ebr[478..510].chunks_exact(16) {
                    if entry.iter().any(|byte| *byte != 0) {
                        return Err(KernelError::Unsupported);
                    }
                }

                let logical = &ebr[446..462];
                if logical.iter().any(|byte| *byte != 0) {
                    let kind = logical[4];
                    let relative = u64::from(u32::from_le_bytes([
                        logical[8], logical[9], logical[10], logical[11],
                    ]));
                    let count = u64::from(u32::from_le_bytes([
                        logical[12], logical[13], logical[14], logical[15],
                    ]));
                    let first = current.checked_add(relative).ok_or(KernelError::Corrupt)?;
                    let end = first.checked_add(count).ok_or(KernelError::Corrupt)?;
                    if !matches!(logical[0], 0 | 0x80)
                        || kind == 0
                        || EXTENDED_TYPES.contains(&kind)
                        || relative == 0
                        || count == 0
                        || first <= current
                        || end > limit
                        || end > capacity
                    {
                        return Err(KernelError::Corrupt);
                    }
                    table.push(Partition {
                        first_lba: first,
                        sector_count: count,
                        mbr_type: kind,
                        type_guid: [0; 16],
                        unique_guid: [0; 16],
                    })?;
                }

                let link = &ebr[462..478];
                if link.iter().all(|byte| *byte == 0) {
                    break;
                }
                let kind = link[4];
                let relative = u64::from(u32::from_le_bytes([
                    link[8], link[9], link[10], link[11],
                ]));
                let count = u64::from(u32::from_le_bytes([
                    link[12], link[13], link[14], link[15],
                ]));
                let next = base.checked_add(relative).ok_or(KernelError::Corrupt)?;
                let end = next.checked_add(count).ok_or(KernelError::Corrupt)?;
                if !matches!(link[0], 0 | 0x80)
                    || !EXTENDED_TYPES.contains(&kind)
                    || relative == 0
                    || count == 0
                    || next < base
                    || end > limit
                {
                    return Err(KernelError::Corrupt);
                }
                current = next;
            }

            for partition in table.entries[..table.len].iter().flatten() {
                let partition_end = partition.end_lba_exclusive()?;
                if visited[..hops]
                    .iter()
                    .any(|ebr_lba| partition.first_lba <= *ebr_lba && *ebr_lba < partition_end)
                {
                    return Err(KernelError::Corrupt);
                }
            }
        }
        Ok(table)
    }

    fn discover_gpt<D: BlockDevice>(device: &mut D, mbr: &[u8; SECTOR]) -> Result<Self> {
        let report = crate::gpt::audit(device)?;
        let backup_ok = report.backup_header_at_last_lba == Some(true)
            && report.backup_header_signature_valid == Some(true)
            && report.backup_header_crc_valid == Some(true)
            && report.backup_revision_supported == Some(true)
            && report.backup_reserved_field_zero == Some(true)
            && report.backup_header_reciprocal == Some(true)
            && report.backup_entry_array_bounds_valid == Some(true)
            && report.backup_entry_array_adjacent_to_header == Some(true)
            && report.backup_entry_array_crc_valid == Some(true)
            && report.backup_entry_array_matches_primary == Some(true);
        if !report.primary_signature_valid
            || !report.primary_header_size_valid
            || !report.primary_header_crc_valid
            || !report.primary_revision_supported
            || !report.primary_reserved_field_zero
            || !report.protective_mbr_signature_valid
            || !report.protective_mbr_entry_valid
            || report.protective_mbr_hybrid_entry_count != 0
            || !report.primary_current_lba_valid
            || !report.primary_backup_lba_valid
            || !report.usable_lba_range_valid
            || !report.disk_guid_nonzero
            || !report.entry_array_bounds_valid
            || !report.primary_entry_array_before_usable_range
            || report.entry_array_crc_valid != Some(true)
            || report.invalid_partition_entries != 0
            || report.invalid_type_guids != 0
            || report.invalid_unique_guids != 0
            || report.duplicate_unique_guids != 0
            || report.entries_with_reserved_attributes != 0
            || report.entries_with_invalid_names != 0
            || report.overlapping_partition_pairs != 0
            || !backup_ok
            || mbr[510..512] != MBR_SIGNATURE
        {
            return Err(KernelError::Corrupt);
        }

        let mut header = [0u8; SECTOR];
        device.read(1, &mut header)?;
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
        let entries_lba = u64::from_le_bytes(
            header[72..80]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let count = u32::from_le_bytes(
            header[80..84]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        ) as usize;
        let size = u32::from_le_bytes(
            header[84..88]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        ) as usize;
        if count > MAX_GPT_ENTRIES || size < 128 || size > 512 || size % 8 != 0 {
            return Err(KernelError::Corrupt);
        }

        let mut table = Self::empty(PartitionScheme::Gpt);
        let mut record = [0u8; 512];
        for index in 0..count {
            read_bytes(
                device,
                entries_lba,
                (index * size) as u64,
                &mut record[..size],
            )?;
            if record[..size].iter().all(|byte| *byte == 0) {
                continue;
            }
            let first = u64::from_le_bytes(
                record[32..40]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            );
            let last = u64::from_le_bytes(
                record[40..48]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            );
            let end = last.checked_add(1).ok_or(KernelError::Corrupt)?;
            if first < first_usable || last > last_usable || first > last {
                return Err(KernelError::Corrupt);
            }
            let mut type_guid = [0u8; 16];
            type_guid.copy_from_slice(&record[..16]);
            let mut unique_guid = [0u8; 16];
            unique_guid.copy_from_slice(&record[16..32]);
            table.push(Partition {
                first_lba: first,
                sector_count: end.checked_sub(first).ok_or(KernelError::Corrupt)?,
                mbr_type: 0,
                type_guid,
                unique_guid,
            })?;
        }
        Ok(table)
    }
}

/// A block-device view that translates relative sectors and cannot escape one partition.
pub struct PartitionDevice<D> {
    device: D,
    first_lba: u64,
    sectors: u64,
}

impl<D: BlockDevice> PartitionDevice<D> {
    pub fn new(device: D, partition: Partition) -> Result<Self> {
        let end = partition.end_lba_exclusive()?;
        if partition.first_lba == 0
            || partition.sector_count == 0
            || end > device.sector_count()
        {
            return Err(KernelError::InvalidArgument);
        }
        Ok(Self {
            device,
            first_lba: partition.first_lba,
            sectors: partition.sector_count,
        })
    }

    pub const fn partition_start(&self) -> u64 {
        self.first_lba
    }

    pub const fn sector_count(&self) -> u64 {
        self.sectors
    }

    pub fn into_inner(self) -> D {
        self.device
    }
}

impl<D: BlockDevice> BlockDevice for PartitionDevice<D> {
    fn sector_count(&self) -> u64 {
        self.sectors
    }

    fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
        if sector >= self.sectors {
            return Err(KernelError::Io);
        }
        let absolute = self
            .first_lba
            .checked_add(sector)
            .ok_or(KernelError::Io)?;
        self.device.read(absolute, out)
    }

    fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
        if sector >= self.sectors {
            return Err(KernelError::Io);
        }
        let absolute = self
            .first_lba
            .checked_add(sector)
            .ok_or(KernelError::Io)?;
        self.device.write(absolute, data)
    }

    fn flush(&mut self) -> Result<()> {
        self.device.flush()
    }

    fn absolute_sector_offset(&self) -> u64 {
        self.first_lba
            .saturating_add(self.device.absolute_sector_offset())
    }
}

fn read_bytes<D: BlockDevice>(
    device: &mut D,
    start: u64,
    offset: u64,
    out: &mut [u8],
) -> Result<()> {
    let mut consumed = 0usize;
    let mut sector = [0u8; SECTOR];
    while consumed < out.len() {
        let absolute = offset
            .checked_add(consumed as u64)
            .ok_or(KernelError::Corrupt)?;
        let lba = start
            .checked_add(absolute / SECTOR as u64)
            .ok_or(KernelError::Corrupt)?;
        let within = (absolute % SECTOR as u64) as usize;
        device.read(lba, &mut sector)?;
        let take = core::cmp::min(SECTOR - within, out.len() - consumed);
        out[consumed..consumed + take].copy_from_slice(&sector[within..within + take]);
        consumed += take;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::storage::RamDisk;

    fn blank_mbr(disk: &mut [u8]) {
        disk[510] = 0x55;
        disk[511] = 0xaa;
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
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
        !crc
    }

    fn put32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put64(bytes: &mut [u8], offset: usize, value: u64) {
        bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn seal_gpt_header(header: &mut [u8; SECTOR]) {
        header[16..20].fill(0);
        let size = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
        let sum = crc32(&header[..size]);
        put32(header, 16, sum);
    }

    fn gpt_image() -> std::vec::Vec<u8> {
        let mut bytes = std::vec![0u8; SECTOR * 128];
        blank_mbr(&mut bytes);
        bytes[450] = 0xee;
        bytes[454..458].copy_from_slice(&1u32.to_le_bytes());
        bytes[458..462].copy_from_slice(&127u32.to_le_bytes());

        let mut entries = std::vec![0u8; SECTOR * 32];
        entries[..16].copy_from_slice(&[1; 16]);
        entries[16..32].copy_from_slice(&[2; 16]);
        put64(&mut entries, 32, 40);
        put64(&mut entries, 40, 49);
        bytes[2 * SECTOR..34 * SECTOR].copy_from_slice(&entries);
        bytes[95 * SECTOR..127 * SECTOR].copy_from_slice(&entries);
        let array_crc = crc32(&entries);

        let mut primary = [0u8; SECTOR];
        primary[..8].copy_from_slice(GPT_SIGNATURE);
        put32(&mut primary, 8, 0x0001_0000);
        put32(&mut primary, 12, 92);
        put64(&mut primary, 24, 1);
        put64(&mut primary, 32, 127);
        put64(&mut primary, 40, 34);
        put64(&mut primary, 48, 94);
        primary[56..72].copy_from_slice(&[3; 16]);
        put64(&mut primary, 72, 2);
        put32(&mut primary, 80, 128);
        put32(&mut primary, 84, 128);
        put32(&mut primary, 88, array_crc);
        seal_gpt_header(&mut primary);
        bytes[SECTOR..2 * SECTOR].copy_from_slice(&primary);

        let mut backup = primary;
        put64(&mut backup, 24, 127);
        put64(&mut backup, 32, 1);
        put64(&mut backup, 72, 95);
        seal_gpt_header(&mut backup);
        bytes[127 * SECTOR..128 * SECTOR].copy_from_slice(&backup);
        bytes
    }

    #[test]
    fn partition_view_enforces_relative_bounds_and_absolute_offset() {
        let mut bytes = [0u8; SECTOR * 8];
        bytes[SECTOR * 3] = 0x5a;
        let disk = RamDisk::new(&mut bytes).unwrap();
        let partition = Partition {
            first_lba: 3,
            sector_count: 2,
            mbr_type: 0x0c,
            type_guid: [0; 16],
            unique_guid: [0; 16],
        };
        let mut view = PartitionDevice::new(disk, partition).unwrap();
        assert_eq!(view.absolute_sector_offset(), 3);
        let mut out = [0u8; SECTOR];
        view.read(0, &mut out).unwrap();
        assert_eq!(out[0], 0x5a);
        assert_eq!(view.read(2, &mut out), Err(KernelError::Io));
        let mut data = [0u8; SECTOR];
        data[0] = 0xa5;
        view.write(1, &data).unwrap();
        assert_eq!(view.read(1, &mut out), Ok(()));
        assert_eq!(out[0], 0xa5);
    }

    #[test]
    fn discovers_gpt_only_with_consistent_primary_and_backup_metadata() {
        let mut bytes = gpt_image();
        let mut disk = RamDisk::new(&mut bytes).unwrap();
        let table = PartitionTable::discover(&mut disk).unwrap();
        assert_eq!(table.scheme, PartitionScheme::Gpt);
        assert_eq!(table.len(), 1);
        let partition = table.get(0).unwrap();
        assert_eq!(partition.first_lba, 40);
        assert_eq!(partition.sector_count, 10);
        assert_eq!(partition.type_guid, [1; 16]);
        assert_eq!(partition.unique_guid, [2; 16]);
    }

    #[test]
    fn rejects_gpt_when_backup_entry_array_is_corrupt() {
        let mut bytes = gpt_image();
        bytes[95 * SECTOR] ^= 1;
        let mut disk = RamDisk::new(&mut bytes).unwrap();
        assert_eq!(
            PartitionTable::discover(&mut disk),
            Err(KernelError::Corrupt)
        );
    }

    #[test]
    fn discovers_bounded_mbr_primary_partition() {
        let mut bytes = [0u8; SECTOR * 16];
        blank_mbr(&mut bytes);
        bytes[450] = 0x0c;
        bytes[454..458].copy_from_slice(&2u32.to_le_bytes());
        bytes[458..462].copy_from_slice(&8u32.to_le_bytes());
        let mut disk = RamDisk::new(&mut bytes).unwrap();
        let table = PartitionTable::discover(&mut disk).unwrap();
        assert_eq!(table.scheme, PartitionScheme::Mbr);
        assert_eq!(table.len(), 1);
        assert_eq!(table.get(0).unwrap().first_lba, 2);
        assert_eq!(table.get(0).unwrap().sector_count, 8);
    }

    #[test]
    fn rejects_out_of_device_mbr_partition() {
        let mut bytes = [0u8; SECTOR * 16];
        blank_mbr(&mut bytes);
        bytes[450] = 0x0c;
        bytes[454..458].copy_from_slice(&2u32.to_le_bytes());
        bytes[458..462].copy_from_slice(&20u32.to_le_bytes());
        let mut disk = RamDisk::new(&mut bytes).unwrap();
        assert_eq!(
            PartitionTable::discover(&mut disk),
            Err(KernelError::Corrupt)
        );
    }

    #[test]
    fn rejects_overlapping_mbr_primary_partitions() {
        let mut bytes = [0u8; SECTOR * 16];
        blank_mbr(&mut bytes);
        bytes[450] = 0x0c;
        bytes[454..458].copy_from_slice(&2u32.to_le_bytes());
        bytes[458..462].copy_from_slice(&8u32.to_le_bytes());
        bytes[466] = 0x83;
        bytes[470..474].copy_from_slice(&6u32.to_le_bytes());
        bytes[474..478].copy_from_slice(&4u32.to_le_bytes());
        let mut disk = RamDisk::new(&mut bytes).unwrap();
        assert_eq!(
            PartitionTable::discover(&mut disk),
            Err(KernelError::Corrupt)
        );
    }

    #[test]
    fn discovers_valid_ebr_logical_partition() {
        let mut bytes = [0u8; SECTOR * 32];
        blank_mbr(&mut bytes);
        bytes[450] = 0x0f;
        bytes[454..458].copy_from_slice(&4u32.to_le_bytes());
        bytes[458..462].copy_from_slice(&24u32.to_le_bytes());
        let ebr = &mut bytes[4 * SECTOR..5 * SECTOR];
        ebr[510] = 0x55;
        ebr[511] = 0xaa;
        ebr[450] = 0x0c;
        ebr[454..458].copy_from_slice(&1u32.to_le_bytes());
        ebr[458..462].copy_from_slice(&5u32.to_le_bytes());
        let mut disk = RamDisk::new(&mut bytes).unwrap();
        let table = PartitionTable::discover(&mut disk).unwrap();
        assert_eq!(table.len(), 1);
        assert_eq!(table.get(0).unwrap().first_lba, 5);
        assert_eq!(table.get(0).unwrap().sector_count, 5);
    }

    #[test]
    fn rejects_ebr_loop_and_malformed_chain() {
        let mut bytes = [0u8; SECTOR * 32];
        blank_mbr(&mut bytes);
        bytes[450] = 0x0f;
        bytes[454..458].copy_from_slice(&4u32.to_le_bytes());
        bytes[458..462].copy_from_slice(&24u32.to_le_bytes());
        for (sector, next_relative, next_count) in
            [(4usize, 2u32, 22u32), (6, 4, 20), (8, 2, 22)]
        {
            let ebr = &mut bytes[sector * SECTOR..(sector + 1) * SECTOR];
            ebr[510] = 0x55;
            ebr[511] = 0xaa;
            ebr[462 + 4] = 0x0f;
            ebr[462 + 8..462 + 12].copy_from_slice(&next_relative.to_le_bytes());
            ebr[462 + 12..462 + 16].copy_from_slice(&next_count.to_le_bytes());
        }
        let mut disk = RamDisk::new(&mut bytes).unwrap();
        assert_eq!(
            PartitionTable::discover(&mut disk),
            Err(KernelError::Corrupt)
        );
    }

    #[test]
    fn malformed_gpt_signature_without_protective_mbr_is_not_treated_as_empty_mbr() {
        let mut bytes = [0u8; SECTOR * 16];
        blank_mbr(&mut bytes);
        bytes[SECTOR..SECTOR + 8].copy_from_slice(GPT_SIGNATURE);
        let mut disk = RamDisk::new(&mut bytes).unwrap();
        assert_eq!(
            PartitionTable::discover(&mut disk),
            Err(KernelError::Corrupt)
        );
    }
}
