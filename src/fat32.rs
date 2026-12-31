//! Bounded FAT32 reader/writer for the shared VFS contract.
//!
//! K6.6 adds directory traversal, file creation/growth, and mirrored FAT
//! allocation. K6.7 adds directory operations; K6.8–K6.10 add bounded VFAT
//! long-name support; K6.11 adds rename and regular-file moves. K6.12 adds
//! best-effort rollback for reported partial mirrored-FAT write failures; K6.13
//! validates and maintains advisory FSInfo hints. No
//! journaling or crash-atomic metadata guarantee is provided.
use crate::drivers::storage::{BlockDevice, SECTOR};
use crate::error::{KernelError, Result};
use crate::fat32_lfn;
use crate::fs::vfs::{DirEntry, FileSystem, MAX_NAME, Node};

const MBR_SIGNATURE: [u8; 2] = [0x55, 0xaa];
const FAT32_TYPES: [u8; 2] = [0x0b, 0x0c];
const EXTENDED_MBR_TYPES: [u8; 3] = [0x05, 0x0f, 0x85];
const ATTR_READ_ONLY: u8 = 0x01;
const ATTR_DIRECTORY: u8 = 0x10;
const ATTR_VOLUME_ID: u8 = 0x08;
const ATTR_LONG_NAME: u8 = 0x0f;

type DirectoryRecord = (u64, [u8; 32], [u8; MAX_NAME], u8);
const EOC_MIN: u32 = 0x0fff_fff8;
const BAD_CLUSTER: u32 = 0x0fff_fff7;
const FSINFO_LEAD_SIGNATURE: u32 = 0x4161_5252;
const FSINFO_STRUCT_SIGNATURE: u32 = 0x6141_7272;
const FSINFO_TRAIL_SIGNATURE: u32 = 0xaa55_0000;
const FSINFO_UNKNOWN: u32 = 0xffff_ffff;

#[derive(Clone, Copy, Debug)]
struct Geometry {
    volume_start: u64,
    volume_sectors: u64,
    reserved_sectors: u16,
    backup_boot_sector: Option<u16>,
    fat_start: u64,
    fat_sectors: u32,
    fat_count: u8,
    data_start: u64,
    sectors_per_cluster: u32,
    cluster_count: u32,
    root_cluster: u32,
    fsinfo_sector: Option<u16>,
}

/// Read-only summary of the two FAT copies. Sector indices are relative to each FAT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatMirrorReport {
    pub sectors_compared: u32,
    pub mismatched_sectors: u32,
    pub first_mismatch: Option<u32>,
}

/// Result of an explicitly requested primary-to-secondary FAT copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatMirrorRepairReport {
    pub sectors_examined: u32,
    pub sectors_repaired: u32,
}

/// Read-only classification summary for the primary FAT copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatTableAuditReport {
    pub entries_scanned: u32,
    pub free_clusters: u32,
    pub linked_clusters: u32,
    pub end_of_chain_clusters: u32,
    pub bad_clusters: u32,
    pub reserved_entries: u32,
    pub invalid_entries: u32,
    pub first_invalid_cluster: Option<u32>,
}

/// Read-only result for one FAT32 allocation chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatChainAuditReport {
    pub first_cluster: u32,
    pub clusters_visited: u32,
    pub reached_end_of_chain: bool,
    pub cycle_detected: bool,
}

/// Read-only validation of a file's allocated chain against its logical size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatFileChainAuditReport {
    pub first_cluster: u32,
    pub file_size_bytes: u32,
    pub cluster_size_bytes: u32,
    pub required_clusters: u32,
    pub allocated_clusters: Option<u32>,
    pub chain_complete: bool,
    pub has_enough_clusters: bool,
}

/// Read-only summary of directory records in one FAT32 directory chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatDirectoryAuditReport {
    pub slots_scanned: u32,
    pub active_entries: u32,
    pub deleted_entries: u32,
    pub long_name_records: u32,
    pub volume_labels: u32,
    pub malformed_long_name_sequences: u32,
    pub invalid_entries: u32,
    pub reached_end_marker: bool,
}

/// Read-only file-chain summary for regular files in one directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatDirectoryFileChainAuditReport {
    pub files_scanned: u32,
    pub empty_files: u32,
    pub files_with_short_chains: u32,
    pub files_with_cycles: u32,
    pub invalid_file_entries: u32,
}

/// Read-only aggregate for a bounded FAT32 directory-tree audit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatTreeAuditReport {
    pub directories_scanned: u32,
    pub files_scanned: u32,
    pub empty_files: u32,
    pub files_with_short_chains: u32,
    pub files_with_cycles: u32,
    pub invalid_file_entries: u32,
    pub invalid_directory_entries: u32,
    pub directory_cycles: u32,
    pub directories_skipped_at_depth_limit: u32,
    pub maximum_depth_reached: u32,
    /// Child directories whose first entry is not a valid self-reference.
    pub directories_with_invalid_dot_entries: u32,
    /// Child directories whose second entry does not reference their parent.
    pub directories_with_invalid_dotdot_entries: u32,
}

/// Read-only cluster ownership and orphan summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatClusterOwnershipAuditReport {
    pub clusters_in_volume: u32,
    pub bitmap_bytes_required: usize,
    pub clusters_marked: u32,
    pub repeated_cluster_references: u32,
    pub orphaned_allocated_clusters: Option<u32>,
    pub incomplete_entries: u32,
    pub directories_scanned: u32,
    pub files_scanned: u32,
    pub directories_skipped_at_depth_limit: u32,
}

/// Read-only comparison of advisory FSInfo hints with the primary FAT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatFsInfoAuditReport {
    pub sector_present: bool,
    pub signatures_valid: bool,
    pub recorded_free_clusters: Option<u32>,
    pub actual_free_clusters: u32,
    pub free_count_matches: Option<bool>,
    pub next_free_cluster: Option<u32>,
    pub next_free_is_free: Option<bool>,
    pub backup_sector: Option<u16>,
    pub backup_sector_in_reserved_area: Option<bool>,
    pub backup_signatures_valid: Option<bool>,
    pub backup_free_count_matches: Option<bool>,
    pub backup_next_free_matches: Option<bool>,
}

/// Read-only validation of the FAT32 primary boot record and declared backup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatBootSectorAuditReport {
    pub primary_signature_valid: bool,
    pub primary_jump_valid: bool,
    pub hidden_sector_count_matches: bool,
    pub bytes_per_sector_matches: bool,
    pub sectors_per_cluster_matches: bool,
    pub reserved_sector_count_matches: bool,
    pub fat_count_matches: bool,
    pub total_sector_count_matches: bool,
    pub fat_size_matches: bool,
    pub root_cluster_matches: bool,
    pub fsinfo_sector_matches: bool,
    pub backup_sector_matches: bool,
    pub data_region_layout_matches: bool,
    pub legacy_fat_fields_valid: bool,
    pub backup_sector: Option<u16>,
    pub backup_sector_in_reserved_area: Option<bool>,
    pub backup_signature_valid: Option<bool>,
    pub backup_jump_valid: Option<bool>,
    pub backup_hidden_sector_count_matches: Option<bool>,
    pub backup_bpb_matches: Option<bool>,
}

/// Read-only validation of the MBR partition table for a mounted FAT32 partition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatPartitionTableAuditReport {
    /// False for a FAT32 superfloppy, whose sector zero is the volume boot record.
    pub partitioned_volume: bool,
    pub signature_valid: Option<bool>,
    pub non_empty_entries: u8,
    pub invalid_boot_indicators: u8,
    pub invalid_extents: u8,
    pub overlapping_partition_pairs: u8,
    pub matching_volume_entries: u8,
    pub extended_partition_entries: u8,
    pub logical_partition_entries: u8,
    pub invalid_ebr_sectors: u8,
    pub ebr_chain_loops: u8,
    pub ebr_chain_truncations: u8,
    pub overlapping_logical_partition_pairs: u8,
    /// Zero-based MBR partition-table slot.
    pub mounted_partition_entry: Option<u8>,
    pub mounted_partition_type: Option<u8>,
    /// True only when exactly one FAT32 entry matches the mounted extent.
    pub mounted_volume_entry_matches: Option<bool>,
}

/// Combined, read-only results from the explicit FAT32 volume audit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FatVolumeAuditReport {
    pub partition_table: FatPartitionTableAuditReport,
    pub boot_sector: FatBootSectorAuditReport,
    /// None for volumes configured with only one FAT copy.
    pub fat_mirror: Option<FatMirrorReport>,
    pub fat_table: FatTableAuditReport,
    pub fsinfo: FatFsInfoAuditReport,
    pub directory_tree: FatTreeAuditReport,
    pub cluster_ownership: FatClusterOwnershipAuditReport,
}

pub struct Fat32<D: BlockDevice> {
    device: D,
    geometry: Geometry,
    allocation_hint: u32,
    fsinfo_free_count: Option<u32>,
    fsinfo_next_free: u32,
}

impl<D: BlockDevice> Fat32<D> {
    /// Mount a FAT32 volume from either an MBR FAT32 partition or a superfloppy.
    /// No sector is modified during mount.
    pub fn mount(mut device: D) -> Result<Self> {
        let mut sector = [0u8; SECTOR];
        device.read(0, &mut sector)?;
        let has_mbr = sector[510..512] == MBR_SIGNATURE && !looks_like_fat32_boot_sector(&sector);
        let mut candidate = None;
        if has_mbr {
            for index in 0..4 {
                let offset = 446 + index * 16;
                if FAT32_TYPES.contains(&sector[offset + 4]) {
                    let start = u32::from_le_bytes(
                        sector[offset + 8..offset + 12]
                            .try_into()
                            .map_err(|_| KernelError::Corrupt)?,
                    ) as u64;
                    let count = u32::from_le_bytes(
                        sector[offset + 12..offset + 16]
                            .try_into()
                            .map_err(|_| KernelError::Corrupt)?,
                    ) as u64;
                    if start != 0 && count != 0 {
                        candidate = Some((start, count));
                        break;
                    }
                }
            }
        }
        let (start, limit) = candidate.unwrap_or((0, device.sector_count()));
        let geometry = Self::parse_geometry(&mut device, start, limit)?;
        let (fsinfo_free_count, fsinfo_next_free) = Self::read_fsinfo(&mut device, &geometry);
        Ok(Self {
            device,
            geometry,
            allocation_hint: fsinfo_next_free,
            fsinfo_free_count,
            fsinfo_next_free,
        })
    }

    /// Compare the primary and secondary FAT copies without modifying the device.
    /// The scan uses two sector buffers and has bounded memory usage.
    pub fn inspect_fat_mirrors(&mut self) -> Result<FatMirrorReport> {
        if self.geometry.fat_count < 2 {
            return Err(KernelError::Unsupported);
        }
        let mut primary = [0u8; SECTOR];
        let mut secondary = [0u8; SECTOR];
        let mut report = FatMirrorReport {
            sectors_compared: 0,
            mismatched_sectors: 0,
            first_mismatch: None,
        };
        for index in 0..self.geometry.fat_sectors {
            let primary_sector = self
                .geometry
                .fat_start
                .checked_add(u64::from(index))
                .ok_or(KernelError::Corrupt)?;
            let secondary_sector = primary_sector
                .checked_add(u64::from(self.geometry.fat_sectors))
                .ok_or(KernelError::Corrupt)?;
            self.device.read(primary_sector, &mut primary)?;
            self.device.read(secondary_sector, &mut secondary)?;
            report.sectors_compared = report.sectors_compared.saturating_add(1);
            if primary != secondary {
                if report.first_mismatch.is_none() {
                    report.first_mismatch = Some(index);
                }
                report.mismatched_sectors = report.mismatched_sectors.saturating_add(1);
            }
        }
        Ok(report)
    }

    /// Explicitly copy the primary FAT to the secondary FAT after caller review.
    /// This is destructive to secondary-only information and is not atomic:
    /// interruption may leave a partial copy. Mount never invokes this method.
    pub fn repair_secondary_fat_from_primary(&mut self) -> Result<FatMirrorRepairReport> {
        if self.geometry.fat_count < 2 {
            return Err(KernelError::Unsupported);
        }
        // Complete a read-only preflight before the first write so read errors
        // cannot cause a partially initiated repair. This does not prove that
        // the primary copy is semantically correct.
        let inspection = self.inspect_fat_mirrors()?;
        let mut repaired = 0u32;
        let mut primary = [0u8; SECTOR];
        let mut secondary = [0u8; SECTOR];
        for index in 0..self.geometry.fat_sectors {
            let primary_sector = self
                .geometry
                .fat_start
                .checked_add(u64::from(index))
                .ok_or(KernelError::Corrupt)?;
            let secondary_sector = primary_sector
                .checked_add(u64::from(self.geometry.fat_sectors))
                .ok_or(KernelError::Corrupt)?;
            self.device.read(primary_sector, &mut primary)?;
            self.device.read(secondary_sector, &mut secondary)?;
            if primary != secondary {
                self.device.write(secondary_sector, &primary)?;
                repaired = repaired.saturating_add(1);
            }
        }
        Ok(FatMirrorRepairReport {
            sectors_examined: inspection.sectors_compared,
            sectors_repaired: repaired,
        })
    }

    /// Validate the primary FAT32 boot record and its optional backup copy.
    ///
    /// Only BPB bytes are compared with the backup; boot-code bytes may differ.
    /// A declared backup outside the reserved region is reported, never read.
    /// This is an explicit read-only audit and is not part of mount.
    pub fn audit_boot_sector(&mut self) -> Result<FatBootSectorAuditReport> {
        let mut primary = [0u8; SECTOR];
        self.device.read(self.geometry.volume_start, &mut primary)?;
        let jump = (primary[0] == 0xeb && primary[2] == 0x90) || primary[0] == 0xe9;
        let hidden = u32::from_le_bytes(
            primary[28..32]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let absolute_volume_start = self
            .geometry
            .volume_start
            .checked_add(self.device.absolute_sector_offset())
            .ok_or(KernelError::Corrupt)?;
        let bytes_per_sector = u16::from_le_bytes([primary[11], primary[12]]);
        let sectors_per_cluster = u32::from(primary[13]);
        let reserved_sectors = u16::from_le_bytes([primary[14], primary[15]]);
        let fat_count = primary[16];
        let root_entry_count = u16::from_le_bytes([primary[17], primary[18]]);
        let total_sectors_16 = u16::from_le_bytes([primary[19], primary[20]]);
        let fat_size_16 = u16::from_le_bytes([primary[22], primary[23]]);
        let ext_flags = u16::from_le_bytes([primary[40], primary[41]]);
        let fsinfo_raw = u16::from_le_bytes([primary[48], primary[49]]);
        let backup_raw = u16::from_le_bytes([primary[50], primary[51]]);
        let total_sectors_32 = u32::from_le_bytes(
            primary[32..36]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let fat_size_32 = u32::from_le_bytes(
            primary[36..40]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let version = u16::from_le_bytes([primary[42], primary[43]]);
        let root_cluster = u32::from_le_bytes(
            primary[44..48]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        ) & 0x0fff_ffff;
        let fsinfo_sector = if fsinfo_raw == 0 || fsinfo_raw == u16::MAX {
            None
        } else {
            Some(fsinfo_raw)
        };
        let declared_backup_sector = if backup_raw == 0 || backup_raw == u16::MAX {
            None
        } else {
            Some(backup_raw)
        };
        let data_region_layout_matches = {
            let fat_area = u64::from(fat_count).checked_mul(u64::from(fat_size_32));
            let data_relative =
                fat_area.and_then(|area| u64::from(reserved_sectors).checked_add(area));
            match data_relative {
                Some(data_relative)
                    if sectors_per_cluster != 0 && data_relative < u64::from(total_sectors_32) =>
                {
                    let cluster_count = (u64::from(total_sectors_32) - data_relative)
                        / u64::from(sectors_per_cluster);
                    self.geometry
                        .volume_start
                        .checked_add(u64::from(reserved_sectors))
                        == Some(self.geometry.fat_start)
                        && self.geometry.volume_start.checked_add(data_relative)
                            == Some(self.geometry.data_start)
                        && cluster_count == u64::from(self.geometry.cluster_count)
                }
                _ => false,
            }
        };
        let backup_sector = self.geometry.backup_boot_sector;
        let backup_sector_in_reserved_area =
            backup_sector.map(|sector| sector != 0 && sector < self.geometry.reserved_sectors);
        let (
            backup_signature_valid,
            backup_jump_valid,
            backup_hidden_sector_count_matches,
            backup_bpb_matches,
        ) = if backup_sector_in_reserved_area == Some(true) {
            let absolute = self
                .geometry
                .volume_start
                .checked_add(u64::from(backup_sector.ok_or(KernelError::Corrupt)?))
                .ok_or(KernelError::Corrupt)?;
            let mut backup = [0u8; SECTOR];
            self.device.read(absolute, &mut backup)?;
            let backup_jump = (backup[0] == 0xeb && backup[2] == 0x90) || backup[0] == 0xe9;
            let backup_hidden = u32::from_le_bytes(
                backup[28..32]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            );
            (
                Some(backup[510..512] == MBR_SIGNATURE),
                Some(backup_jump),
                Some(u64::from(backup_hidden) == absolute_volume_start),
                Some(backup[11..90] == primary[11..90]),
            )
        } else {
            (None, None, None, None)
        };
        Ok(FatBootSectorAuditReport {
            primary_signature_valid: primary[510..512] == MBR_SIGNATURE,
            primary_jump_valid: jump,
            hidden_sector_count_matches: u64::from(hidden) == absolute_volume_start,
            bytes_per_sector_matches: bytes_per_sector == SECTOR as u16,
            sectors_per_cluster_matches: sectors_per_cluster == self.geometry.sectors_per_cluster,
            reserved_sector_count_matches: reserved_sectors == self.geometry.reserved_sectors,
            fat_count_matches: fat_count == self.geometry.fat_count,
            total_sector_count_matches: u64::from(total_sectors_32) == self.geometry.volume_sectors
                && total_sectors_16 == 0,
            fat_size_matches: fat_size_32 == self.geometry.fat_sectors && fat_size_16 == 0,
            root_cluster_matches: root_cluster == self.geometry.root_cluster,
            fsinfo_sector_matches: fsinfo_sector == self.geometry.fsinfo_sector,
            backup_sector_matches: declared_backup_sector == self.geometry.backup_boot_sector,
            data_region_layout_matches,
            legacy_fat_fields_valid: root_entry_count == 0
                && total_sectors_16 == 0
                && fat_size_16 == 0
                && ext_flags == 0
                && version == 0,
            backup_sector,
            backup_sector_in_reserved_area,
            backup_signature_valid,
            backup_jump_valid,
            backup_hidden_sector_count_matches,
            backup_bpb_matches,
        })
    }

    /// Audit the MBR partition table that selected this FAT32 volume.
    ///
    /// Superfloppy volumes are reported as not partitioned; sector zero is their
    /// volume boot record and is deliberately not interpreted as an MBR. For an
    /// MBR-backed volume, all four primary entries are checked for valid boot
    /// indicators, bounded non-empty extents, overlap, and a unique exact match
    /// for the mounted FAT32 partition. This operation is read-only and is not
    /// part of mount or normal file operations.
    pub fn audit_partition_table(&mut self) -> Result<FatPartitionTableAuditReport> {
        if self.geometry.volume_start == 0 {
            return Ok(FatPartitionTableAuditReport {
                partitioned_volume: false,
                signature_valid: None,
                non_empty_entries: 0,
                invalid_boot_indicators: 0,
                invalid_extents: 0,
                overlapping_partition_pairs: 0,
                matching_volume_entries: 0,
                extended_partition_entries: 0,
                logical_partition_entries: 0,
                invalid_ebr_sectors: 0,
                ebr_chain_loops: 0,
                ebr_chain_truncations: 0,
                overlapping_logical_partition_pairs: 0,
                mounted_partition_entry: None,
                mounted_partition_type: None,
                mounted_volume_entry_matches: None,
            });
        }

        let mut mbr = [0u8; SECTOR];
        self.device.read(0, &mut mbr)?;
        let signature_valid = mbr[510..512] == MBR_SIGNATURE;
        let mut starts = [0u64; 4];
        let mut ends = [0u64; 4];
        let mut valid_extents = [false; 4];
        let mut report = FatPartitionTableAuditReport {
            partitioned_volume: true,
            signature_valid: Some(signature_valid),
            non_empty_entries: 0,
            invalid_boot_indicators: 0,
            invalid_extents: 0,
            overlapping_partition_pairs: 0,
            matching_volume_entries: 0,
            extended_partition_entries: 0,
            logical_partition_entries: 0,
            invalid_ebr_sectors: 0,
            ebr_chain_loops: 0,
            ebr_chain_truncations: 0,
            overlapping_logical_partition_pairs: 0,
            mounted_partition_entry: None,
            mounted_partition_type: None,
            mounted_volume_entry_matches: Some(false),
        };

        for index in 0..4 {
            let offset = 446 + index * 16;
            let status = mbr[offset];
            let partition_type = mbr[offset + 4];
            let start = u64::from(u32::from_le_bytes(
                mbr[offset + 8..offset + 12]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            ));
            let count = u64::from(u32::from_le_bytes(
                mbr[offset + 12..offset + 16]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            ));
            if status == 0 && partition_type == 0 && start == 0 && count == 0 {
                continue;
            }

            report.non_empty_entries = report.non_empty_entries.saturating_add(1);
            if status != 0 && status != 0x80 {
                report.invalid_boot_indicators = report.invalid_boot_indicators.saturating_add(1);
            }
            let end = start.checked_add(count);
            let extent_valid = partition_type != 0
                && start != 0
                && count != 0
                && matches!(end, Some(value) if value <= self.device.sector_count());
            if !extent_valid {
                report.invalid_extents = report.invalid_extents.saturating_add(1);
                continue;
            }
            let end = end.ok_or(KernelError::Corrupt)?;
            starts[index] = start;
            ends[index] = end;
            valid_extents[index] = true;

            if FAT32_TYPES.contains(&partition_type)
                && start == self.geometry.volume_start
                && count == self.geometry.volume_sectors
            {
                report.matching_volume_entries = report.matching_volume_entries.saturating_add(1);
                if report.mounted_partition_entry.is_none() {
                    report.mounted_partition_entry = Some(index as u8);
                    report.mounted_partition_type = Some(partition_type);
                }
            }
        }

        for left in 0..4 {
            if !valid_extents[left] {
                continue;
            }
            for right in (left + 1)..4 {
                if valid_extents[right] && starts[left] < ends[right] && starts[right] < ends[left]
                {
                    report.overlapping_partition_pairs =
                        report.overlapping_partition_pairs.saturating_add(1);
                }
            }
        }
        // Walk each primary extended partition using a fixed EBR budget.
        // EBR links are relative to the extended-partition base; logical data
        // extents are relative to the current EBR sector.
        let mut logical_starts = [0u64; 64];
        let mut logical_ends = [0u64; 64];
        let mut logical_valid = [false; 64];
        let mut logical_count = 0usize;
        for primary in 0..4 {
            if !valid_extents[primary] || !EXTENDED_MBR_TYPES.contains(&mbr[446 + primary * 16 + 4])
            {
                continue;
            }
            report.extended_partition_entries = report.extended_partition_entries.saturating_add(1);
            let extended_start = starts[primary];
            let extended_end = ends[primary];
            let mut current_ebr = extended_start;
            let mut visited = [0u64; 16];
            for (visited_count, hop) in (0..16).enumerate() {
                if current_ebr < extended_start || current_ebr >= extended_end {
                    report.invalid_ebr_sectors = report.invalid_ebr_sectors.saturating_add(1);
                    break;
                }
                if visited[..visited_count].contains(&current_ebr) {
                    report.ebr_chain_loops = report.ebr_chain_loops.saturating_add(1);
                    break;
                }
                visited[visited_count] = current_ebr;

                let mut ebr = [0u8; SECTOR];
                self.device.read(current_ebr, &mut ebr)?;
                if ebr[510..512] != MBR_SIGNATURE {
                    report.invalid_ebr_sectors = report.invalid_ebr_sectors.saturating_add(1);
                    break;
                }

                let first = 446usize;
                let logical_status = ebr[first];
                let logical_type = ebr[first + 4];
                let logical_relative = u64::from(u32::from_le_bytes(
                    ebr[first + 8..first + 12]
                        .try_into()
                        .map_err(|_| KernelError::Corrupt)?,
                ));
                let logical_sectors = u64::from(u32::from_le_bytes(
                    ebr[first + 12..first + 16]
                        .try_into()
                        .map_err(|_| KernelError::Corrupt)?,
                ));
                let logical_nonempty = logical_status != 0
                    || logical_type != 0
                    || logical_relative != 0
                    || logical_sectors != 0;
                if logical_nonempty {
                    if logical_status != 0 && logical_status != 0x80 {
                        report.invalid_boot_indicators =
                            report.invalid_boot_indicators.saturating_add(1);
                    }
                    let logical_start = current_ebr.checked_add(logical_relative);
                    let logical_end =
                        logical_start.and_then(|start| start.checked_add(logical_sectors));
                    let valid = match (logical_start, logical_end) {
                        (Some(start), Some(end)) => {
                            logical_type != 0
                                && !EXTENDED_MBR_TYPES.contains(&logical_type)
                                && logical_relative != 0
                                && logical_sectors != 0
                                && start > current_ebr
                                && start < end
                                && end <= extended_end
                                && end <= self.device.sector_count()
                        }
                        _ => false,
                    };
                    if valid {
                        let start = logical_start.ok_or(KernelError::Corrupt)?;
                        let end = logical_end.ok_or(KernelError::Corrupt)?;
                        if logical_count < logical_starts.len() {
                            logical_starts[logical_count] = start;
                            logical_ends[logical_count] = end;
                            logical_valid[logical_count] = true;
                            logical_count += 1;
                            report.logical_partition_entries =
                                report.logical_partition_entries.saturating_add(1);
                        }
                    } else {
                        report.invalid_extents = report.invalid_extents.saturating_add(1);
                    }
                }

                let link = 462usize;
                let link_status = ebr[link];
                let link_type = ebr[link + 4];
                let link_relative = u64::from(u32::from_le_bytes(
                    ebr[link + 8..link + 12]
                        .try_into()
                        .map_err(|_| KernelError::Corrupt)?,
                ));
                let link_sectors = u64::from(u32::from_le_bytes(
                    ebr[link + 12..link + 16]
                        .try_into()
                        .map_err(|_| KernelError::Corrupt)?,
                ));
                let link_nonempty =
                    link_status != 0 || link_type != 0 || link_relative != 0 || link_sectors != 0;
                if !link_nonempty {
                    break;
                }
                if link_status != 0 && link_status != 0x80 {
                    report.invalid_boot_indicators =
                        report.invalid_boot_indicators.saturating_add(1);
                }
                let next_ebr = extended_start.checked_add(link_relative);
                let next_end = next_ebr.and_then(|start| start.checked_add(link_sectors));
                let valid_link = match (next_ebr, next_end) {
                    (Some(start), Some(end)) => {
                        EXTENDED_MBR_TYPES.contains(&link_type)
                            && link_relative != 0
                            && link_sectors != 0
                            && start >= extended_start
                            && start < end
                            && end <= extended_end
                            && end <= self.device.sector_count()
                    }
                    _ => false,
                };
                if !valid_link {
                    report.invalid_extents = report.invalid_extents.saturating_add(1);
                    break;
                }
                current_ebr = next_ebr.ok_or(KernelError::Corrupt)?;
                if hop == 15 {
                    report.ebr_chain_truncations = report.ebr_chain_truncations.saturating_add(1);
                }
            }
        }

        for left in 0..logical_count {
            if !logical_valid[left] {
                continue;
            }
            for right in (left + 1)..logical_count {
                if logical_valid[right]
                    && logical_starts[left] < logical_ends[right]
                    && logical_starts[right] < logical_ends[left]
                {
                    report.overlapping_logical_partition_pairs =
                        report.overlapping_logical_partition_pairs.saturating_add(1);
                }
            }
        }

        report.mounted_volume_entry_matches =
            Some(signature_valid && report.matching_volume_entries == 1);
        Ok(report)
    }

    /// Audit every data-cluster entry in the primary FAT without modifying it.
    ///
    /// This classifies individual entries only. It does not prove that chains are
    /// acyclic, uniquely owned, or reachable from directory entries.
    pub fn audit_primary_fat(&mut self) -> Result<FatTableAuditReport> {
        let mut report = FatTableAuditReport {
            entries_scanned: 0,
            free_clusters: 0,
            linked_clusters: 0,
            end_of_chain_clusters: 0,
            bad_clusters: 0,
            reserved_entries: 0,
            invalid_entries: 0,
            first_invalid_cluster: None,
        };
        let mut block = [0u8; SECTOR];
        for sector_index in 0..self.geometry.fat_sectors {
            let sector = self
                .geometry
                .fat_start
                .checked_add(u64::from(sector_index))
                .ok_or(KernelError::Corrupt)?;
            self.device.read(sector, &mut block)?;
            for slot in 0..(SECTOR / 4) {
                let cluster = sector_index
                    .checked_mul((SECTOR / 4) as u32)
                    .and_then(|base| base.checked_add(slot as u32))
                    .ok_or(KernelError::Corrupt)?;
                if cluster < 2 || !self.cluster_valid(cluster) {
                    continue;
                }
                let offset = slot * 4;
                let value = u32::from_le_bytes(
                    block[offset..offset + 4]
                        .try_into()
                        .map_err(|_| KernelError::Corrupt)?,
                ) & 0x0fff_ffff;
                report.entries_scanned = report.entries_scanned.saturating_add(1);
                match value {
                    0 => {
                        report.free_clusters = report.free_clusters.saturating_add(1);
                    }
                    1 | 0x0fff_fff0..=0x0fff_fff6 => {
                        report.reserved_entries = report.reserved_entries.saturating_add(1);
                    }
                    BAD_CLUSTER => {
                        report.bad_clusters = report.bad_clusters.saturating_add(1);
                    }
                    EOC_MIN..=0x0fff_ffff => {
                        report.end_of_chain_clusters =
                            report.end_of_chain_clusters.saturating_add(1);
                    }
                    _ if self.cluster_valid(value) => {
                        report.linked_clusters = report.linked_clusters.saturating_add(1);
                    }
                    _ => {
                        if report.first_invalid_cluster.is_none() {
                            report.first_invalid_cluster = Some(cluster);
                        }
                        report.invalid_entries = report.invalid_entries.saturating_add(1);
                    }
                }
            }
        }
        Ok(report)
    }

    /// Compare FSInfo's advisory counters with the authoritative primary FAT.
    ///
    /// This operation is read-only. Unknown or invalid FSInfo hints are reported
    /// as absent/unknown; they never override FAT contents.
    pub fn audit_fsinfo(&mut self) -> Result<FatFsInfoAuditReport> {
        let Some(relative) = self.geometry.fsinfo_sector else {
            let table = self.audit_primary_fat()?;
            return Ok(FatFsInfoAuditReport {
                sector_present: false,
                signatures_valid: false,
                recorded_free_clusters: None,
                actual_free_clusters: table.free_clusters,
                free_count_matches: None,
                next_free_cluster: None,
                next_free_is_free: None,
                backup_sector: None,
                backup_sector_in_reserved_area: None,
                backup_signatures_valid: None,
                backup_free_count_matches: None,
                backup_next_free_matches: None,
            });
        };
        let sector = self
            .geometry
            .volume_start
            .checked_add(u64::from(relative))
            .ok_or(KernelError::Corrupt)?;
        let mut block = [0u8; SECTOR];
        self.device.read(sector, &mut block)?;
        let lead = u32::from_le_bytes(block[0..4].try_into().map_err(|_| KernelError::Corrupt)?);
        let structure = u32::from_le_bytes(
            block[484..488]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let trail = u32::from_le_bytes(
            block[508..512]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let signatures_valid = lead == FSINFO_LEAD_SIGNATURE
            && structure == FSINFO_STRUCT_SIGNATURE
            && trail == FSINFO_TRAIL_SIGNATURE;
        let table = self.audit_primary_fat()?;
        if !signatures_valid {
            return Ok(FatFsInfoAuditReport {
                sector_present: true,
                signatures_valid: false,
                recorded_free_clusters: None,
                actual_free_clusters: table.free_clusters,
                free_count_matches: None,
                next_free_cluster: None,
                next_free_is_free: None,
                backup_sector: None,
                backup_sector_in_reserved_area: None,
                backup_signatures_valid: None,
                backup_free_count_matches: None,
                backup_next_free_matches: None,
            });
        }
        let raw_free = u32::from_le_bytes(
            block[488..492]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let recorded_free_clusters =
            if raw_free == FSINFO_UNKNOWN || raw_free > self.geometry.cluster_count {
                None
            } else {
                Some(raw_free)
            };
        let next = u32::from_le_bytes(
            block[492..496]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let next_free_cluster = if self.cluster_valid(next) {
            Some(next)
        } else {
            None
        };
        let next_free_is_free = match next_free_cluster {
            Some(cluster) => Some(self.fat_entry(cluster)? == 0),
            None => None,
        };
        let backup_sector = self
            .geometry
            .backup_boot_sector
            .and_then(|backup| backup.checked_add(relative));
        let backup_sector_in_reserved_area =
            backup_sector.map(|sector| sector != 0 && sector < self.geometry.reserved_sectors);
        let (backup_signatures_valid, backup_free_count_matches, backup_next_free_matches) =
            if backup_sector_in_reserved_area == Some(true) {
                let absolute = self
                    .geometry
                    .volume_start
                    .checked_add(u64::from(backup_sector.ok_or(KernelError::Corrupt)?))
                    .ok_or(KernelError::Corrupt)?;
                let mut backup = [0u8; SECTOR];
                self.device.read(absolute, &mut backup)?;
                let backup_lead =
                    u32::from_le_bytes(backup[0..4].try_into().map_err(|_| KernelError::Corrupt)?);
                let backup_structure = u32::from_le_bytes(
                    backup[484..488]
                        .try_into()
                        .map_err(|_| KernelError::Corrupt)?,
                );
                let backup_trail = u32::from_le_bytes(
                    backup[508..512]
                        .try_into()
                        .map_err(|_| KernelError::Corrupt)?,
                );
                let valid = backup_lead == FSINFO_LEAD_SIGNATURE
                    && backup_structure == FSINFO_STRUCT_SIGNATURE
                    && backup_trail == FSINFO_TRAIL_SIGNATURE;
                if valid {
                    (
                        Some(true),
                        Some(backup[488..492] == block[488..492]),
                        Some(backup[492..496] == block[492..496]),
                    )
                } else {
                    (Some(false), None, None)
                }
            } else {
                (None, None, None)
            };
        Ok(FatFsInfoAuditReport {
            sector_present: true,
            signatures_valid: true,
            recorded_free_clusters,
            actual_free_clusters: table.free_clusters,
            free_count_matches: recorded_free_clusters.map(|value| value == table.free_clusters),
            next_free_cluster,
            next_free_is_free,
            backup_sector,
            backup_sector_in_reserved_area,
            backup_signatures_valid,
            backup_free_count_matches,
            backup_next_free_matches,
        })
    }

    /// Audit one allocated cluster chain without changing the volume.
    ///
    /// Floyd cycle detection keeps memory usage constant. Invalid FAT links and
    /// device I/O errors are returned to the caller; no repair is attempted.
    pub fn audit_chain(&mut self, first: u32) -> Result<FatChainAuditReport> {
        if !self.cluster_valid(first) {
            return Err(KernelError::InvalidArgument);
        }

        let mut slow = first;
        let mut fast = Some(first);
        for _ in 0..self.geometry.cluster_count {
            let Some(next_slow) = self.next_cluster(slow)? else {
                break;
            };
            slow = next_slow;
            fast = match fast {
                Some(cluster) => match self.next_cluster(cluster)? {
                    Some(one) => self.next_cluster(one)?,
                    None => None,
                },
                None => None,
            };
            if fast == Some(slow) {
                return Ok(FatChainAuditReport {
                    first_cluster: first,
                    clusters_visited: 0,
                    reached_end_of_chain: false,
                    cycle_detected: true,
                });
            }
        }

        let mut current = first;
        let mut visited = 0u32;
        loop {
            if visited >= self.geometry.cluster_count {
                return Err(KernelError::Corrupt);
            }
            visited = visited.checked_add(1).ok_or(KernelError::Corrupt)?;
            match self.next_cluster(current)? {
                Some(next) => current = next,
                None => {
                    return Ok(FatChainAuditReport {
                        first_cluster: first,
                        clusters_visited: visited,
                        reached_end_of_chain: true,
                        cycle_detected: false,
                    });
                }
            }
        }
    }

    /// Check whether a file's cluster chain can contain its declared byte length.
    ///
    /// The audit is read-only. It detects cycles through audit_chain and reports
    /// an incomplete/cyclic chain separately from a chain that is simply too short.
    /// Extra allocated clusters are reported but are not treated as corruption.
    pub fn audit_file_chain(
        &mut self,
        first_cluster: u32,
        file_size_bytes: u32,
    ) -> Result<FatFileChainAuditReport> {
        let cluster_size = self
            .geometry
            .sectors_per_cluster
            .checked_mul(SECTOR as u32)
            .ok_or(KernelError::Corrupt)?;
        let required_clusters = file_size_bytes.div_ceil(cluster_size);

        if first_cluster == 0 {
            if file_size_bytes != 0 {
                return Err(KernelError::InvalidArgument);
            }
            return Ok(FatFileChainAuditReport {
                first_cluster,
                file_size_bytes,
                cluster_size_bytes: cluster_size,
                required_clusters,
                allocated_clusters: Some(0),
                chain_complete: true,
                has_enough_clusters: true,
            });
        }

        let chain = self.audit_chain(first_cluster)?;
        let allocated_clusters = if chain.cycle_detected {
            None
        } else {
            Some(chain.clusters_visited)
        };
        let chain_complete = chain.reached_end_of_chain && !chain.cycle_detected;
        let has_enough_clusters = allocated_clusters
            .map(|count| chain_complete && count >= required_clusters)
            .unwrap_or(false);

        Ok(FatFileChainAuditReport {
            first_cluster,
            file_size_bytes,
            cluster_size_bytes: cluster_size,
            required_clusters,
            allocated_clusters,
            chain_complete,
            has_enough_clusters,
        })
    }

    /// Audit one directory chain's record structure without modifying the volume.
    ///
    /// This checks record attributes, first-cluster references, and bounded VFAT
    /// sequences. It does not recurse into child directories or establish global
    /// cluster ownership.
    pub fn audit_directory(&mut self, first: u32) -> Result<FatDirectoryAuditReport> {
        if !self.cluster_valid(first) {
            return Err(KernelError::InvalidArgument);
        }
        let mut report = FatDirectoryAuditReport {
            slots_scanned: 0,
            active_entries: 0,
            deleted_entries: 0,
            long_name_records: 0,
            volume_labels: 0,
            malformed_long_name_sequences: 0,
            invalid_entries: 0,
            reached_end_marker: false,
        };
        let mut cluster = first;
        let mut traversed = 0u32;
        let mut pending = [[0u8; 32]; 2];
        let mut pending_len = 0usize;
        let mut pending_overflow = false;
        loop {
            let base = self.cluster_sector(cluster)?;
            for sector_index in 0..self.geometry.sectors_per_cluster {
                let sector_no = base
                    .checked_add(u64::from(sector_index))
                    .ok_or(KernelError::Corrupt)?;
                let mut sector = [0u8; SECTOR];
                self.device.read(sector_no, &mut sector)?;
                for slot in 0..(SECTOR / 32) {
                    report.slots_scanned = report
                        .slots_scanned
                        .checked_add(1)
                        .ok_or(KernelError::Corrupt)?;
                    let start = slot * 32;
                    let mut raw = [0u8; 32];
                    raw.copy_from_slice(&sector[start..start + 32]);
                    if raw[0] == 0 {
                        report.reached_end_marker = true;
                        if pending_len != 0 || pending_overflow {
                            report.malformed_long_name_sequences =
                                report.malformed_long_name_sequences.saturating_add(1);
                        }
                        return Ok(report);
                    }
                    if raw[0] == 0xe5 {
                        report.deleted_entries = report.deleted_entries.saturating_add(1);
                        pending_len = 0;
                        pending_overflow = false;
                        continue;
                    }
                    if raw[11] == ATTR_LONG_NAME {
                        report.long_name_records = report.long_name_records.saturating_add(1);
                        if pending_len < pending.len() {
                            pending[pending_len] = raw;
                            pending_len += 1;
                        } else {
                            pending_overflow = true;
                        }
                        continue;
                    }
                    if raw[11] & ATTR_VOLUME_ID != 0 {
                        report.volume_labels = report.volume_labels.saturating_add(1);
                        if pending_len != 0 || pending_overflow {
                            report.malformed_long_name_sequences =
                                report.malformed_long_name_sequences.saturating_add(1);
                        }
                        pending_len = 0;
                        pending_overflow = false;

                        let cluster_hi = u16::from_le_bytes([raw[20], raw[21]]) as u32;
                        let cluster_lo = u16::from_le_bytes([raw[26], raw[27]]) as u32;
                        let entry_cluster = (cluster_hi << 16) | cluster_lo;
                        let size = u32::from_le_bytes(
                            raw[28..32].try_into().map_err(|_| KernelError::Corrupt)?,
                        );
                        if first != self.geometry.root_cluster
                            || raw[11] != ATTR_VOLUME_ID
                            || entry_cluster != 0
                            || size != 0
                            || report.volume_labels > 1
                        {
                            report.invalid_entries = report.invalid_entries.saturating_add(1);
                        }
                        continue;
                    }

                    report.active_entries = report.active_entries.saturating_add(1);
                    if pending_len != 0 || pending_overflow {
                        let alias: &[u8; 11] =
                            raw[..11].try_into().map_err(|_| KernelError::Corrupt)?;
                        let valid_lfn = !pending_overflow
                            && fat32_lfn::decode(&pending[..pending_len], alias).is_ok();
                        if !valid_lfn {
                            report.malformed_long_name_sequences =
                                report.malformed_long_name_sequences.saturating_add(1);
                        }
                    }
                    pending_len = 0;
                    pending_overflow = false;

                    let cluster_hi = u16::from_le_bytes([raw[20], raw[21]]) as u32;
                    let cluster_lo = u16::from_le_bytes([raw[26], raw[27]]) as u32;
                    let entry_cluster = (cluster_hi << 16) | cluster_lo;
                    let is_directory = raw[11] & ATTR_DIRECTORY != 0;
                    let size = u32::from_le_bytes(
                        raw[28..32].try_into().map_err(|_| KernelError::Corrupt)?,
                    );
                    let invalid_cluster = (is_directory && !self.cluster_valid(entry_cluster))
                        || (entry_cluster != 0 && !self.cluster_valid(entry_cluster))
                        || (!is_directory && size != 0 && entry_cluster == 0);
                    if raw[11] & 0xc0 != 0
                        || invalid_cluster
                        || (is_directory && size != 0)
                        || render_short_name(&raw).is_err()
                    {
                        report.invalid_entries = report.invalid_entries.saturating_add(1);
                    }
                }
            }
            traversed = traversed.checked_add(1).ok_or(KernelError::Corrupt)?;
            if traversed > self.geometry.cluster_count {
                return Err(KernelError::Corrupt);
            }
            match self.next_cluster(cluster)? {
                Some(next) => cluster = next,
                None => {
                    if pending_len != 0 || pending_overflow {
                        report.malformed_long_name_sequences =
                            report.malformed_long_name_sequences.saturating_add(1);
                    }
                    return Ok(report);
                }
            }
        }
    }

    /// Audit regular-file allocation chains recorded in one directory.
    ///
    /// This bounded, read-only pass checks each regular file's declared size
    /// against its FAT chain. It does not recurse into child directories or
    /// establish global cluster ownership. Invalid FAT links and I/O errors
    /// propagate; malformed file-entry cluster references are counted.
    pub fn audit_directory_file_chains(
        &mut self,
        first: u32,
    ) -> Result<FatDirectoryFileChainAuditReport> {
        if !self.cluster_valid(first) {
            return Err(KernelError::InvalidArgument);
        }
        let mut report = FatDirectoryFileChainAuditReport {
            files_scanned: 0,
            empty_files: 0,
            files_with_short_chains: 0,
            files_with_cycles: 0,
            invalid_file_entries: 0,
        };
        let mut cluster = first;
        let mut traversed = 0u32;
        loop {
            let base = self.cluster_sector(cluster)?;
            for sector_index in 0..self.geometry.sectors_per_cluster {
                let sector_no = base
                    .checked_add(u64::from(sector_index))
                    .ok_or(KernelError::Corrupt)?;
                let mut sector = [0u8; SECTOR];
                self.device.read(sector_no, &mut sector)?;
                for slot in 0..(SECTOR / 32) {
                    let start = slot * 32;
                    let mut raw = [0u8; 32];
                    raw.copy_from_slice(&sector[start..start + 32]);
                    if raw[0] == 0 {
                        return Ok(report);
                    }
                    if raw[0] == 0xe5 || raw[11] == ATTR_LONG_NAME || raw[11] & ATTR_VOLUME_ID != 0
                    {
                        continue;
                    }
                    if raw[11] & ATTR_DIRECTORY != 0 {
                        continue;
                    }

                    report.files_scanned = report.files_scanned.saturating_add(1);
                    let cluster_hi = u16::from_le_bytes([raw[20], raw[21]]) as u32;
                    let cluster_lo = u16::from_le_bytes([raw[26], raw[27]]) as u32;
                    let entry_cluster = (cluster_hi << 16) | cluster_lo;
                    let size = u32::from_le_bytes(
                        raw[28..32].try_into().map_err(|_| KernelError::Corrupt)?,
                    );
                    if raw[11] & 0xc0 != 0
                        || render_short_name(&raw).is_err()
                        || (entry_cluster != 0 && !self.cluster_valid(entry_cluster))
                        || (entry_cluster == 0 && size != 0)
                    {
                        report.invalid_file_entries = report.invalid_file_entries.saturating_add(1);
                        continue;
                    }
                    if entry_cluster == 0 {
                        report.empty_files = report.empty_files.saturating_add(1);
                        continue;
                    }

                    let audit = self.audit_file_chain(entry_cluster, size)?;
                    if !audit.chain_complete {
                        report.files_with_cycles = report.files_with_cycles.saturating_add(1);
                    } else if !audit.has_enough_clusters {
                        report.files_with_short_chains =
                            report.files_with_short_chains.saturating_add(1);
                    }
                }
            }
            traversed = traversed.checked_add(1).ok_or(KernelError::Corrupt)?;
            if traversed > self.geometry.cluster_count {
                return Err(KernelError::Corrupt);
            }
            match self.next_cluster(cluster)? {
                Some(next) => cluster = next,
                None => return Ok(report),
            }
        }
    }

    /// Audit regular files throughout a directory tree without modifying the volume.
    ///
    /// Traversal is iterative and uses a fixed 16-entry stack. Directory references
    /// back to an ancestor are reported as cycles. Directories beyond the depth
    /// bound are counted but not entered; this is not a global cross-link or
    /// cluster-ownership analysis.
    fn audit_mark_cluster_chain(
        &mut self,
        first: u32,
        ownership: &mut [u8],
        report: &mut FatClusterOwnershipAuditReport,
    ) -> Result<bool> {
        if !self.cluster_valid(first) {
            return Err(KernelError::Corrupt);
        }
        let mut cluster = first;
        let mut traversed = 0u32;
        loop {
            let bit = (cluster - 2) as usize;
            let mask = 1u8 << (bit % 8);
            if ownership[bit / 8] & mask != 0 {
                report.repeated_cluster_references =
                    report.repeated_cluster_references.saturating_add(1);
                return Ok(false);
            }
            ownership[bit / 8] |= mask;
            report.clusters_marked = report.clusters_marked.saturating_add(1);
            traversed = traversed.checked_add(1).ok_or(KernelError::Corrupt)?;
            if traversed > self.geometry.cluster_count {
                return Err(KernelError::Corrupt);
            }
            match self.next_cluster(cluster)? {
                Some(next) => cluster = next,
                None => return Ok(true),
            }
        }
    }

    /// Audit cluster ownership reachable from a directory tree.
    ///
    /// Caller-provided scratch memory must contain at least ceil(cluster_count / 8)
    /// bytes. The required prefix is cleared before use. This operation is read-only
    /// and never runs during mount. Orphan counts are returned only when traversal
    /// encountered no invalid entries, repeated references, or depth truncation.
    pub fn audit_cluster_ownership(
        &mut self,
        first: u32,
        ownership: &mut [u8],
    ) -> Result<FatClusterOwnershipAuditReport> {
        const MAX_DEPTH: usize = 16;
        if !self.cluster_valid(first) {
            return Err(KernelError::InvalidArgument);
        }
        let required = (self.geometry.cluster_count as usize)
            .checked_add(7)
            .ok_or(KernelError::InvalidArgument)?
            / 8;
        if ownership.len() < required {
            return Err(KernelError::InvalidArgument);
        }
        ownership[..required].fill(0);
        let mut report = FatClusterOwnershipAuditReport {
            clusters_in_volume: self.geometry.cluster_count,
            bitmap_bytes_required: required,
            clusters_marked: 0,
            repeated_cluster_references: 0,
            orphaned_allocated_clusters: None,
            incomplete_entries: 0,
            directories_scanned: 0,
            files_scanned: 0,
            directories_skipped_at_depth_limit: 0,
        };
        if !self.audit_mark_cluster_chain(first, ownership, &mut report)? {
            return Err(KernelError::Corrupt);
        }
        let mut directory_clusters = [0u32; MAX_DEPTH];
        let mut directory_cursors = [0u32; MAX_DEPTH];
        directory_clusters[0] = first;
        let mut depth = 1usize;
        report.directories_scanned = 1;

        while depth != 0 {
            let frame = depth - 1;
            let entry = self.directory_entry(
                directory_clusters[frame],
                None,
                &mut directory_cursors[frame],
            )?;
            let Some((_, raw, _, _)) = entry else {
                depth -= 1;
                continue;
            };
            let high = u16::from_le_bytes([raw[20], raw[21]]) as u32;
            let low = u16::from_le_bytes([raw[26], raw[27]]) as u32;
            let first_cluster = (high << 16) | low;
            if raw[11] & ATTR_DIRECTORY != 0 {
                let directory_size =
                    u32::from_le_bytes(raw[28..32].try_into().map_err(|_| KernelError::Corrupt)?);
                if raw[11] & 0xc0 != 0 || directory_size != 0 || !self.cluster_valid(first_cluster)
                {
                    report.incomplete_entries = report.incomplete_entries.saturating_add(1);
                    continue;
                }
                if depth == MAX_DEPTH {
                    report.directories_skipped_at_depth_limit =
                        report.directories_skipped_at_depth_limit.saturating_add(1);
                    continue;
                }
                if !self.audit_mark_cluster_chain(first_cluster, ownership, &mut report)? {
                    continue;
                }
                directory_clusters[depth] = first_cluster;
                directory_cursors[depth] = 0;
                depth += 1;
                report.directories_scanned = report.directories_scanned.saturating_add(1);
                continue;
            }

            let size =
                u32::from_le_bytes(raw[28..32].try_into().map_err(|_| KernelError::Corrupt)?);
            if raw[11] & 0xc0 != 0
                || render_short_name(&raw).is_err()
                || (first_cluster != 0 && !self.cluster_valid(first_cluster))
                || (first_cluster == 0 && size != 0)
            {
                report.incomplete_entries = report.incomplete_entries.saturating_add(1);
                continue;
            }
            report.files_scanned = report.files_scanned.saturating_add(1);
            if first_cluster != 0 {
                let _ = self.audit_mark_cluster_chain(first_cluster, ownership, &mut report)?;
            }
        }

        if first == self.geometry.root_cluster
            && report.repeated_cluster_references == 0
            && report.incomplete_entries == 0
            && report.directories_skipped_at_depth_limit == 0
        {
            let mut orphaned = 0u32;
            let mut block = [0u8; SECTOR];
            for sector_index in 0..self.geometry.fat_sectors {
                let sector = self
                    .geometry
                    .fat_start
                    .checked_add(u64::from(sector_index))
                    .ok_or(KernelError::Corrupt)?;
                self.device.read(sector, &mut block)?;
                for slot in 0..(SECTOR / 4) {
                    let cluster = sector_index
                        .checked_mul((SECTOR / 4) as u32)
                        .and_then(|base| base.checked_add(slot as u32))
                        .ok_or(KernelError::Corrupt)?;
                    if !self.cluster_valid(cluster) {
                        continue;
                    }
                    let offset = slot * 4;
                    let value = u32::from_le_bytes(
                        block[offset..offset + 4]
                            .try_into()
                            .map_err(|_| KernelError::Corrupt)?,
                    ) & 0x0fff_ffff;
                    if value == 0
                        || value == 1
                        || (0x0fff_fff0..=0x0fff_fff6).contains(&value)
                        || value == BAD_CLUSTER
                    {
                        continue;
                    }
                    if value < EOC_MIN && !self.cluster_valid(value) {
                        report.incomplete_entries = report.incomplete_entries.saturating_add(1);
                        continue;
                    }
                    let bit = (cluster - 2) as usize;
                    if ownership[bit / 8] & (1u8 << (bit % 8)) == 0 {
                        orphaned = orphaned.saturating_add(1);
                    }
                }
            }
            if report.incomplete_entries == 0 {
                report.orphaned_allocated_clusters = Some(orphaned);
            }
        }
        Ok(report)
    }

    /// Check the mandatory "." and ".." records at the start of a child directory.
    ///
    /// The FAT32 root directory is exempt because it has no parent directory
    /// entry pair. This helper is read-only and checks only the first sector.
    fn audit_directory_link_entries(
        &mut self,
        directory: u32,
        expected_parent: u32,
    ) -> Result<(bool, bool)> {
        let base = self.cluster_sector(directory)?;
        let mut sector = [0u8; SECTOR];
        self.device.read(base, &mut sector)?;
        let dot = &sector[..32];
        let dotdot = &sector[32..64];
        let dot_cluster = (u16::from_le_bytes([dot[20], dot[21]]) as u32) << 16
            | u16::from_le_bytes([dot[26], dot[27]]) as u32;
        let dotdot_cluster = (u16::from_le_bytes([dotdot[20], dotdot[21]]) as u32) << 16
            | u16::from_le_bytes([dotdot[26], dotdot[27]]) as u32;
        let dot_valid = &dot[..11] == b".          "
            && dot[11] == ATTR_DIRECTORY
            && dot_cluster == directory
            && dot[28..32] == [0; 4];
        let dotdot_valid = &dotdot[..11] == b"..         "
            && dotdot[11] == ATTR_DIRECTORY
            && dotdot_cluster == expected_parent
            && dotdot[28..32] == [0; 4];
        Ok((!dot_valid, !dotdot_valid))
    }

    pub fn audit_directory_tree(&mut self, first: u32) -> Result<FatTreeAuditReport> {
        const MAX_DEPTH: usize = 16;
        if !self.cluster_valid(first) {
            return Err(KernelError::InvalidArgument);
        }
        let mut report = FatTreeAuditReport {
            directories_scanned: 1,
            files_scanned: 0,
            empty_files: 0,
            files_with_short_chains: 0,
            files_with_cycles: 0,
            invalid_file_entries: 0,
            invalid_directory_entries: 0,
            directory_cycles: 0,
            directories_skipped_at_depth_limit: 0,
            maximum_depth_reached: 1,
            directories_with_invalid_dot_entries: 0,
            directories_with_invalid_dotdot_entries: 0,
        };
        let mut directory_clusters = [0u32; MAX_DEPTH];
        let mut directory_cursors = [0u32; MAX_DEPTH];
        directory_clusters[0] = first;
        let mut depth = 1usize;

        while depth != 0 {
            let frame = depth - 1;
            let entry = self.directory_entry(
                directory_clusters[frame],
                None,
                &mut directory_cursors[frame],
            )?;
            let Some((_, raw, _, _)) = entry else {
                depth -= 1;
                continue;
            };

            let cluster_hi = u16::from_le_bytes([raw[20], raw[21]]) as u32;
            let cluster_lo = u16::from_le_bytes([raw[26], raw[27]]) as u32;
            let entry_cluster = (cluster_hi << 16) | cluster_lo;

            if raw[11] & ATTR_DIRECTORY != 0 {
                let directory_size =
                    u32::from_le_bytes(raw[28..32].try_into().map_err(|_| KernelError::Corrupt)?);
                if raw[11] & 0xc0 != 0 || directory_size != 0 || !self.cluster_valid(entry_cluster)
                {
                    report.invalid_directory_entries =
                        report.invalid_directory_entries.saturating_add(1);
                    continue;
                }
                if directory_clusters[..depth].contains(&entry_cluster) {
                    report.directory_cycles = report.directory_cycles.saturating_add(1);
                    continue;
                }
                if depth == MAX_DEPTH {
                    report.directories_skipped_at_depth_limit =
                        report.directories_skipped_at_depth_limit.saturating_add(1);
                    continue;
                }
                let expected_parent = directory_clusters[depth - 1];
                let (bad_dot, bad_dotdot) =
                    self.audit_directory_link_entries(entry_cluster, expected_parent)?;
                if bad_dot {
                    report.directories_with_invalid_dot_entries = report
                        .directories_with_invalid_dot_entries
                        .saturating_add(1);
                }
                if bad_dotdot {
                    report.directories_with_invalid_dotdot_entries = report
                        .directories_with_invalid_dotdot_entries
                        .saturating_add(1);
                }
                directory_clusters[depth] = entry_cluster;
                directory_cursors[depth] = 0;
                depth += 1;
                report.directories_scanned = report.directories_scanned.saturating_add(1);
                report.maximum_depth_reached = report.maximum_depth_reached.max(depth as u32);
                continue;
            }

            report.files_scanned = report.files_scanned.saturating_add(1);
            let size =
                u32::from_le_bytes(raw[28..32].try_into().map_err(|_| KernelError::Corrupt)?);
            if raw[11] & 0xc0 != 0
                || render_short_name(&raw).is_err()
                || (entry_cluster != 0 && !self.cluster_valid(entry_cluster))
                || (entry_cluster == 0 && size != 0)
            {
                report.invalid_file_entries = report.invalid_file_entries.saturating_add(1);
                continue;
            }
            if entry_cluster == 0 {
                report.empty_files = report.empty_files.saturating_add(1);
                continue;
            }

            let audit = self.audit_file_chain(entry_cluster, size)?;
            if !audit.chain_complete {
                report.files_with_cycles = report.files_with_cycles.saturating_add(1);
            } else if !audit.has_enough_clusters {
                report.files_with_short_chains = report.files_with_short_chains.saturating_add(1);
            }
        }
        Ok(report)
    }

    /// Run the explicit, read-only audit suite against the volume root.
    ///
    /// The caller supplies the cluster-ownership bitmap required by
    /// `audit_cluster_ownership`. This intentionally performs several
    /// independent scans; it is not called by mount or normal file operations.
    /// No repair is attempted. A one-FAT volume reports `fat_mirror: None`.
    pub fn audit_volume(&mut self, ownership: &mut [u8]) -> Result<FatVolumeAuditReport> {
        let root = self.geometry.root_cluster;
        let partition_table = self.audit_partition_table()?;
        let boot_sector = self.audit_boot_sector()?;
        let fat_table = self.audit_primary_fat()?;
        let fat_mirror = if self.geometry.fat_count > 1 {
            Some(self.inspect_fat_mirrors()?)
        } else {
            None
        };
        let fsinfo = self.audit_fsinfo()?;
        let directory_tree = self.audit_directory_tree(root)?;
        let cluster_ownership = self.audit_cluster_ownership(root, ownership)?;
        Ok(FatVolumeAuditReport {
            partition_table,
            boot_sector,
            fat_mirror,
            fat_table,
            fsinfo,
            directory_tree,
            cluster_ownership,
        })
    }

    pub fn into_device(self) -> D {
        self.device
    }

    fn parse_geometry(device: &mut D, start: u64, limit: u64) -> Result<Geometry> {
        let end = start.checked_add(limit).ok_or(KernelError::Corrupt)?;
        if limit == 0 || end > device.sector_count() {
            return Err(KernelError::Corrupt);
        }
        let mut b = [0u8; SECTOR];
        device.read(start, &mut b)?;
        if b[510..512] != MBR_SIGNATURE {
            return Err(KernelError::BadFormat);
        }
        let bytes_per_sector = u16::from_le_bytes([b[11], b[12]]);
        let spc = u32::from(b[13]);
        let reserved = u32::from(u16::from_le_bytes([b[14], b[15]]));
        let fats = b[16];
        let root_entries = u16::from_le_bytes([b[17], b[18]]);
        let total16 = u16::from_le_bytes([b[19], b[20]]);
        let fat16 = u16::from_le_bytes([b[22], b[23]]);
        let ext_flags = u16::from_le_bytes([b[40], b[41]]);
        let fsinfo_raw = u16::from_le_bytes([b[48], b[49]]);
        let backup_raw = u16::from_le_bytes([b[50], b[51]]);
        let total32 = u32::from_le_bytes(b[32..36].try_into().map_err(|_| KernelError::Corrupt)?);
        let fat32 = u32::from_le_bytes(b[36..40].try_into().map_err(|_| KernelError::Corrupt)?);
        let version = u16::from_le_bytes(b[42..44].try_into().map_err(|_| KernelError::Corrupt)?);
        let root = u32::from_le_bytes(b[44..48].try_into().map_err(|_| KernelError::Corrupt)?)
            & 0x0fff_ffff;

        if bytes_per_sector != SECTOR as u16
            || spc == 0
            || spc > 128
            || !spc.is_power_of_two()
            || reserved == 0
            || !(1..=2).contains(&fats)
            || root_entries != 0
            || total16 != 0
            || fat16 != 0
            || ext_flags != 0
            || fat32 == 0
            || version != 0
            || total32 == 0
        {
            return Err(KernelError::BadFormat);
        }
        let total = u64::from(total32);
        if total > limit {
            return Err(KernelError::Corrupt);
        }
        let fat_area = u64::from(fats)
            .checked_mul(u64::from(fat32))
            .ok_or(KernelError::Corrupt)?;
        let data_rel = u64::from(reserved)
            .checked_add(fat_area)
            .ok_or(KernelError::Corrupt)?;
        if data_rel >= total {
            return Err(KernelError::Corrupt);
        }
        let clusters = (total - data_rel) / u64::from(spc);
        if !(65_525..=0x0fff_fff5).contains(&clusters) {
            return Err(KernelError::BadFormat);
        }
        let fat_entries = u64::from(fat32)
            .checked_mul((SECTOR / 4) as u64)
            .ok_or(KernelError::Corrupt)?;
        if fat_entries < clusters + 2 || root < 2 || u64::from(root) >= clusters + 2 {
            return Err(KernelError::Corrupt);
        }
        let fat_start = start
            .checked_add(u64::from(reserved))
            .ok_or(KernelError::Corrupt)?;
        let data_start = start.checked_add(data_rel).ok_or(KernelError::Corrupt)?;
        let volume_end = start.checked_add(total).ok_or(KernelError::Corrupt)?;
        if volume_end > device.sector_count() {
            return Err(KernelError::Corrupt);
        }
        Ok(Geometry {
            volume_start: start,
            volume_sectors: total,
            reserved_sectors: reserved as u16,
            backup_boot_sector: if backup_raw == 0 || backup_raw == u16::MAX {
                None
            } else {
                Some(backup_raw)
            },
            fat_start,
            fat_sectors: fat32,
            fat_count: fats,
            data_start,
            sectors_per_cluster: spc,
            cluster_count: clusters as u32,
            root_cluster: root,
            fsinfo_sector: if fsinfo_raw == 0 || fsinfo_raw == u16::MAX {
                None
            } else if fsinfo_raw < reserved as u16 {
                Some(fsinfo_raw)
            } else {
                return Err(KernelError::BadFormat);
            },
        })
    }

    fn read_fsinfo(device: &mut D, geometry: &Geometry) -> (Option<u32>, u32) {
        let Some(relative) = geometry.fsinfo_sector else {
            return (None, 2);
        };
        let sector = match geometry.volume_start.checked_add(u64::from(relative)) {
            Some(value) => value,
            None => return (None, 2),
        };
        let mut block = [0u8; SECTOR];
        if device.read(sector, &mut block).is_err() {
            return (None, 2);
        }
        let lead = u32::from_le_bytes(block[0..4].try_into().unwrap_or([0; 4]));
        let structure = u32::from_le_bytes(block[484..488].try_into().unwrap_or([0; 4]));
        let trail = u32::from_le_bytes(block[508..512].try_into().unwrap_or([0; 4]));
        if lead != FSINFO_LEAD_SIGNATURE
            || structure != FSINFO_STRUCT_SIGNATURE
            || trail != FSINFO_TRAIL_SIGNATURE
        {
            return (None, 2);
        }
        let free = u32::from_le_bytes(block[488..492].try_into().unwrap_or([0; 4]));
        let next = u32::from_le_bytes(block[492..496].try_into().unwrap_or([0; 4]));
        let free = if free == FSINFO_UNKNOWN || free > geometry.cluster_count {
            None
        } else {
            Some(free)
        };
        let next = if next >= 2 && next < geometry.cluster_count.saturating_add(2) {
            next
        } else {
            2
        };
        (free, next)
    }

    /// Persist advisory FSInfo values. FAT entries remain authoritative; callers
    /// must not fail a successful allocation/free merely because this hint write fails.
    fn persist_fsinfo(&mut self) -> Result<()> {
        let Some(relative) = self.geometry.fsinfo_sector else {
            return Ok(());
        };
        let sector = self
            .geometry
            .volume_start
            .checked_add(u64::from(relative))
            .ok_or(KernelError::Corrupt)?;
        let mut block = [0u8; SECTOR];
        self.device.read(sector, &mut block)?;
        if u32::from_le_bytes(block[0..4].try_into().map_err(|_| KernelError::Corrupt)?)
            != FSINFO_LEAD_SIGNATURE
            || u32::from_le_bytes(
                block[484..488]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            ) != FSINFO_STRUCT_SIGNATURE
            || u32::from_le_bytes(
                block[508..512]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            ) != FSINFO_TRAIL_SIGNATURE
        {
            return Err(KernelError::BadFormat);
        }
        let free = self.fsinfo_free_count.unwrap_or(FSINFO_UNKNOWN);
        block[488..492].copy_from_slice(&free.to_le_bytes());
        block[492..496].copy_from_slice(&self.fsinfo_next_free.to_le_bytes());
        self.device.write(sector, &block)
    }

    fn cluster_valid(&self, cluster: u32) -> bool {
        cluster >= 2 && cluster < self.geometry.cluster_count.saturating_add(2)
    }

    fn cluster_sector(&self, cluster: u32) -> Result<u64> {
        if !self.cluster_valid(cluster) {
            return Err(KernelError::Corrupt);
        }
        let relative = u64::from(cluster - 2)
            .checked_mul(u64::from(self.geometry.sectors_per_cluster))
            .ok_or(KernelError::Corrupt)?;
        let sector = self
            .geometry
            .data_start
            .checked_add(relative)
            .ok_or(KernelError::Corrupt)?;
        let last = sector
            .checked_add(u64::from(self.geometry.sectors_per_cluster))
            .ok_or(KernelError::Corrupt)?;
        let volume_end = self
            .geometry
            .volume_start
            .checked_add(self.geometry.volume_sectors)
            .ok_or(KernelError::Corrupt)?;
        if last > volume_end {
            return Err(KernelError::Corrupt);
        }
        Ok(sector)
    }

    fn next_cluster(&mut self, cluster: u32) -> Result<Option<u32>> {
        if !self.cluster_valid(cluster) {
            return Err(KernelError::Corrupt);
        }
        let byte = u64::from(cluster)
            .checked_mul(4)
            .ok_or(KernelError::Corrupt)?;
        let sector = self
            .geometry
            .fat_start
            .checked_add(byte / SECTOR as u64)
            .ok_or(KernelError::Corrupt)?;
        if byte / SECTOR as u64 >= u64::from(self.geometry.fat_sectors) {
            return Err(KernelError::Corrupt);
        }
        let mut b = [0u8; SECTOR];
        self.device.read(sector, &mut b)?;
        let offset = (byte % SECTOR as u64) as usize;
        let value = u32::from_le_bytes(
            b[offset..offset + 4]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        ) & 0x0fff_ffff;
        if value >= EOC_MIN {
            return Ok(None);
        }
        if value == 0 || value == 1 || value == BAD_CLUSTER || !self.cluster_valid(value) {
            return Err(KernelError::Corrupt);
        }
        Ok(Some(value))
    }

    fn validate_chain_prefix(&mut self, first: u32, steps: u32) -> Result<()> {
        let mut slow = first;
        let mut fast = Some(first);
        for _ in 0..steps {
            let Some(next_slow) = self.next_cluster(slow)? else {
                return Ok(());
            };
            slow = next_slow;
            fast = match fast {
                Some(value) => match self.next_cluster(value)? {
                    Some(one) => self.next_cluster(one)?,
                    None => None,
                },
                None => None,
            };
            if fast == Some(slow) {
                return Err(KernelError::Corrupt);
            }
        }
        Ok(())
    }

    fn cluster_at(&mut self, first: u32, index: u32) -> Result<u32> {
        if !self.cluster_valid(first) || index >= self.geometry.cluster_count {
            return Err(KernelError::Corrupt);
        }
        self.validate_chain_prefix(first, index)?;
        let mut current = first;
        for _ in 0..index {
            current = self.next_cluster(current)?.ok_or(KernelError::Corrupt)?;
        }
        Ok(current)
    }

    fn read_file_bytes(&mut self, first: u32, offset: u32, out: &mut [u8]) -> Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let cluster_bytes = self
            .geometry
            .sectors_per_cluster
            .checked_mul(SECTOR as u32)
            .ok_or(KernelError::Corrupt)?;
        let mut done = 0usize;
        while done < out.len() {
            let absolute = offset
                .checked_add(u32::try_from(done).map_err(|_| KernelError::Corrupt)?)
                .ok_or(KernelError::Corrupt)?;
            let cluster_index = absolute / cluster_bytes;
            let within_cluster = absolute % cluster_bytes;
            let cluster = self.cluster_at(first, cluster_index)?;
            let sector_index = within_cluster / SECTOR as u32;
            let within_sector = (within_cluster % SECTOR as u32) as usize;
            let sector = self
                .cluster_sector(cluster)?
                .checked_add(u64::from(sector_index))
                .ok_or(KernelError::Corrupt)?;
            let mut block = [0u8; SECTOR];
            self.device.read(sector, &mut block)?;
            let count = (SECTOR - within_sector).min(out.len() - done);
            out[done..done + count].copy_from_slice(&block[within_sector..within_sector + count]);
            done += count;
        }
        Ok(done)
    }

    fn write_file_bytes(&mut self, first: u32, offset: u32, data: &[u8]) -> Result<usize> {
        let cluster_bytes = self
            .geometry
            .sectors_per_cluster
            .checked_mul(SECTOR as u32)
            .ok_or(KernelError::Corrupt)?;
        let mut done = 0usize;
        while done < data.len() {
            let absolute = offset
                .checked_add(u32::try_from(done).map_err(|_| KernelError::Corrupt)?)
                .ok_or(KernelError::NoSpace)?;
            let cluster = self.cluster_at(first, absolute / cluster_bytes)?;
            let within_cluster = absolute % cluster_bytes;
            let sector_index = within_cluster / SECTOR as u32;
            let within_sector = (within_cluster % SECTOR as u32) as usize;
            let sector = self
                .cluster_sector(cluster)?
                .checked_add(u64::from(sector_index))
                .ok_or(KernelError::Corrupt)?;
            let mut block = [0u8; SECTOR];
            self.device.read(sector, &mut block)?;
            let count = (SECTOR - within_sector).min(data.len() - done);
            block[within_sector..within_sector + count].copy_from_slice(&data[done..done + count]);
            self.device.write(sector, &block)?;
            done += count;
        }
        Ok(done)
    }

    fn fat_entry(&mut self, cluster: u32) -> Result<u32> {
        if !self.cluster_valid(cluster) {
            return Err(KernelError::Corrupt);
        }
        let byte = u64::from(cluster)
            .checked_mul(4)
            .ok_or(KernelError::Corrupt)?;
        let sector_index = byte / SECTOR as u64;
        if sector_index >= u64::from(self.geometry.fat_sectors) {
            return Err(KernelError::Corrupt);
        }
        let sector = self
            .geometry
            .fat_start
            .checked_add(sector_index)
            .ok_or(KernelError::Corrupt)?;
        let mut block = [0u8; SECTOR];
        self.device.read(sector, &mut block)?;
        let offset = (byte % SECTOR as u64) as usize;
        Ok(u32::from_le_bytes(
            block[offset..offset + 4]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        ) & 0x0fff_ffff)
    }

    /// Update every FAT copy while preserving each entry's reserved high nibble.
    ///
    /// If a later mirror write fails, restore already-written sectors in reverse
    /// order. This is best-effort error rollback, not a power-loss transaction:
    /// a failed rollback or sudden reset can still leave divergent FAT copies.
    fn set_fat_entry(&mut self, cluster: u32, value: u32) -> Result<()> {
        if !self.cluster_valid(cluster) || value > 0x0fff_ffff {
            return Err(KernelError::Corrupt);
        }
        let byte = u64::from(cluster)
            .checked_mul(4)
            .ok_or(KernelError::Corrupt)?;
        let sector_index = byte / SECTOR as u64;
        if sector_index >= u64::from(self.geometry.fat_sectors) {
            return Err(KernelError::Corrupt);
        }
        let offset = (byte % SECTOR as u64) as usize;
        let mut sectors = [0u64; 2];
        let mut originals = [[0u8; SECTOR]; 2];
        let mut written = 0usize;

        // Keep the primary-first allocation/link ordering and mirror-first
        // freeing order: a partial free should leak rather than reuse a cluster.
        for index in 0..self.geometry.fat_count {
            let copy = if value == 0 {
                self.geometry.fat_count - 1 - index
            } else {
                index
            };
            let base = self
                .geometry
                .fat_start
                .checked_add(u64::from(copy) * u64::from(self.geometry.fat_sectors))
                .ok_or(KernelError::Corrupt)?;
            let sector = base.checked_add(sector_index).ok_or(KernelError::Corrupt)?;
            let mut block = [0u8; SECTOR];
            self.device.read(sector, &mut block)?;
            let old = u32::from_le_bytes(
                block[offset..offset + 4]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            );
            originals[written] = block;
            sectors[written] = sector;
            block[offset..offset + 4].copy_from_slice(&((old & 0xf000_0000) | value).to_le_bytes());
            if let Err(error) = self.device.write(sector, &block) {
                // A one-shot I/O failure can often be recovered immediately.
                // Never hide the original write error if rollback also fails.
                while written > 0 {
                    written -= 1;
                    let _ = self.device.write(sectors[written], &originals[written]);
                }
                return Err(error);
            }
            written += 1;
        }
        Ok(())
    }

    fn allocate_cluster(&mut self) -> Result<u32> {
        let count = self.geometry.cluster_count;
        let start = if self.cluster_valid(self.allocation_hint) {
            self.allocation_hint
        } else {
            2
        };
        let first_index = start - 2;
        for step in 0..count {
            let candidate = 2 + ((first_index + step) % count);
            if self.fat_entry(candidate)? == 0 {
                let base = self.cluster_sector(candidate)?;
                let zero = [0u8; SECTOR];
                for index in 0..self.geometry.sectors_per_cluster {
                    self.device.write(base + u64::from(index), &zero)?;
                }
                self.set_fat_entry(candidate, 0x0fff_ffff)?;
                self.allocation_hint = if candidate + 1 >= count + 2 {
                    2
                } else {
                    candidate + 1
                };
                self.fsinfo_next_free = self.allocation_hint;
                self.fsinfo_free_count =
                    self.fsinfo_free_count.and_then(|free| free.checked_sub(1));
                if self.persist_fsinfo().is_err() {
                    self.fsinfo_free_count = None;
                    let _ = self.persist_fsinfo();
                }
                return Ok(candidate);
            }
        }
        Err(KernelError::NoSpace)
    }

    fn ensure_chain_capacity(&mut self, first: &mut u32, needed: u32) -> Result<()> {
        if needed == 0 {
            return Ok(());
        }
        if needed > self.geometry.cluster_count {
            return Err(KernelError::NoSpace);
        }
        if *first == 0 {
            *first = self.allocate_cluster()?;
        }
        if !self.cluster_valid(*first) {
            return Err(KernelError::Corrupt);
        }
        self.validate_chain_prefix(*first, needed)?;
        let mut current = *first;
        let mut length = 1u32;
        while length < needed {
            match self.next_cluster(current)? {
                Some(next) => current = next,
                None => {
                    let next = self.allocate_cluster()?;
                    self.set_fat_entry(current, next)?;
                    current = next;
                }
            }
            length = length.checked_add(1).ok_or(KernelError::Corrupt)?;
        }
        Ok(())
    }

    fn free_chain(&mut self, first: u32) -> Result<()> {
        if first == 0 {
            return Ok(());
        }
        // Validate the entire chain before changing any FAT entry. This avoids
        // partially freeing a corrupt or cyclic chain.
        self.validate_chain_for_free(first)?;
        let mut current = first;
        let mut traversed = 0u32;
        loop {
            if !self.cluster_valid(current) || traversed >= self.geometry.cluster_count {
                return Err(KernelError::Corrupt);
            }
            let next = match self.next_cluster(current) {
                Ok(value) => value,
                Err(error) => {
                    self.fsinfo_free_count = None;
                    let _ = self.persist_fsinfo();
                    return Err(error);
                }
            };
            if let Err(error) = self.set_fat_entry(current, 0) {
                self.fsinfo_free_count = None;
                let _ = self.persist_fsinfo();
                return Err(error);
            }
            traversed += 1;
            match next {
                Some(value) => current = value,
                None => {
                    self.fsinfo_next_free = first;
                    self.fsinfo_free_count = self.fsinfo_free_count.and_then(|free| {
                        free.checked_add(traversed)
                            .filter(|count| *count <= self.geometry.cluster_count)
                    });
                    if self.persist_fsinfo().is_err() {
                        self.fsinfo_free_count = None;
                        let _ = self.persist_fsinfo();
                    }
                    return Ok(());
                }
            }
        }
    }

    fn directory_entry_at(&mut self, id: u64) -> Result<[u8; 32]> {
        let sector_no = id / 16;
        let slot = (id % 16) as usize;
        let mut sector = [0u8; SECTOR];
        self.device.read(sector_no, &mut sector)?;
        let mut raw = [0u8; 32];
        raw.copy_from_slice(&sector[slot * 32..slot * 32 + 32]);
        Ok(raw)
    }

    // Apply up to three adjacent directory records as one bounded metadata
    // operation. Sectors are snapshotted before any write; if a write reports
    // failure, restore the attempted sector and every earlier sector in reverse
    // order because a failed block write may have partially reached the device.
    fn write_directory_entries(&mut self, entries: &[(u64, [u8; 32])]) -> Result<()> {
        if entries.is_empty() || entries.len() > 3 {
            return Err(KernelError::InvalidArgument);
        }
        let mut sector_ids = [0u64; 3];
        let mut originals = [[0u8; SECTOR]; 3];
        let mut updated = [[0u8; SECTOR]; 3];
        let mut sector_count = 0usize;

        for (id, raw) in entries {
            let sector_no = id / 16;
            let slot = (id % 16) as usize;
            let index = match sector_ids[..sector_count]
                .iter()
                .position(|existing| *existing == sector_no)
            {
                Some(index) => index,
                None => {
                    if sector_count == sector_ids.len() {
                        return Err(KernelError::InvalidArgument);
                    }
                    self.device.read(sector_no, &mut originals[sector_count])?;
                    updated[sector_count] = originals[sector_count];
                    sector_ids[sector_count] = sector_no;
                    sector_count += 1;
                    sector_count - 1
                }
            };
            let start = slot * 32;
            updated[index][start..start + 32].copy_from_slice(raw);
        }

        for index in 0..sector_count {
            if let Err(error) = self.device.write(sector_ids[index], &updated[index]) {
                // Include the failed write: an I/O error does not guarantee that
                // the device left the target sector untouched.
                for rollback in (0..=index).rev() {
                    let _ = self
                        .device
                        .write(sector_ids[rollback], &originals[rollback]);
                }
                return Err(error);
            }
        }
        Ok(())
    }

    fn write_directory_entry(&mut self, id: u64, raw: &[u8; 32]) -> Result<()> {
        self.write_directory_entries(&[(id, *raw)])
    }

    fn mark_directory_entries_deleted(&mut self, ids: &[u64]) -> Result<()> {
        if ids.is_empty() || ids.len() > 3 {
            return Err(KernelError::InvalidArgument);
        }
        let mut entries = [(0u64, [0u8; 32]); 3];
        for (index, id) in ids.iter().enumerate() {
            let mut raw = self.directory_entry_at(*id)?;
            if raw[0] == 0 || raw[0] == 0xe5 {
                return Err(KernelError::NotFound);
            }
            raw[0] = 0xe5;
            entries[index] = (*id, raw);
        }
        self.write_directory_entries(&entries[..ids.len()])
    }

    fn free_directory_slots(&mut self, first: u32, needed: usize) -> Result<u64> {
        if !self.cluster_valid(first) || needed == 0 {
            return Err(KernelError::InvalidArgument);
        }
        let mut cluster = first;
        let mut traversed = 0u32;
        let mut run_start = None;
        let mut run_len = 0usize;
        let mut end_seen = false;
        loop {
            let base = self.cluster_sector(cluster)?;
            for sector_index in 0..self.geometry.sectors_per_cluster {
                let sector_no = base
                    .checked_add(u64::from(sector_index))
                    .ok_or(KernelError::Corrupt)?;
                let mut sector = [0u8; SECTOR];
                self.device.read(sector_no, &mut sector)?;
                for slot in 0..16usize {
                    let first_byte = sector[slot * 32];
                    let free = end_seen || first_byte == 0 || first_byte == 0xe5;
                    if first_byte == 0 {
                        end_seen = true;
                    }
                    if free {
                        let id = sector_no
                            .checked_mul(16)
                            .and_then(|v| v.checked_add(slot as u64))
                            .ok_or(KernelError::Corrupt)?;
                        if run_len == 0 {
                            run_start = Some(id);
                        }
                        run_len += 1;
                        if run_len >= needed {
                            return run_start.ok_or(KernelError::Corrupt);
                        }
                    } else {
                        run_start = None;
                        run_len = 0;
                    }
                }
            }
            traversed = traversed.checked_add(1).ok_or(KernelError::Corrupt)?;
            if traversed >= self.geometry.cluster_count {
                return Err(KernelError::NoSpace);
            }
            match self.next_cluster(cluster)? {
                Some(next) => cluster = next,
                None => {
                    let next = self.allocate_cluster()?;
                    self.set_fat_entry(cluster, next)?;
                    cluster = next;
                }
            }
        }
    }

    fn alias_in_use(&mut self, directory: u32, alias: &[u8; 11]) -> Result<bool> {
        let mut cursor = 0;
        while let Some((_, raw, _, _)) = self.directory_entry(directory, None, &mut cursor)? {
            if &raw[..11] == alias {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn prepare_long_name(
        &mut self,
        directory: u32,
        name: &str,
    ) -> Result<([u8; 11], [[u8; 32]; 2], usize)> {
        if !valid_lfn_component(name) {
            return Err(KernelError::InvalidArgument);
        }
        let mut alias = [0u8; 11];
        let mut needs_lfn = true;
        if valid_short_name(name.as_bytes()) {
            encode_short_name(name.as_bytes(), &mut alias)?;
            needs_lfn = name.bytes().any(|b| b.is_ascii_lowercase());
        } else {
            let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
            let mut clean_stem = [0u8; 24];
            let mut stem_len = 0usize;
            for ch in stem.chars() {
                if (ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
                    && stem_len < clean_stem.len()
                {
                    clean_stem[stem_len] = ascii_upper(ch as u8);
                    stem_len += 1;
                }
            }
            if stem_len == 0 {
                clean_stem[..4].copy_from_slice(b"FILE");
                stem_len = 4;
            }
            alias[8..].fill(b' ');
            let mut ext_len = 0usize;
            for ch in extension.chars() {
                if (ch.is_ascii_alphanumeric() || ch == '_' || ch == '-') && ext_len < 3 {
                    alias[8 + ext_len] = ascii_upper(ch as u8);
                    ext_len += 1;
                }
            }
            let mut found = false;
            for suffix in 1u32..=999_999 {
                let mut digit_buffer = [0u8; 6];
                let mut value = suffix;
                let mut digit_count = 0usize;
                while value != 0 {
                    digit_count += 1;
                    digit_buffer[6 - digit_count] = b'0' + (value % 10) as u8;
                    value /= 10;
                }
                let digits = &digit_buffer[6 - digit_count..];
                let prefix_len = 8usize
                    .checked_sub(digit_count + 1)
                    .ok_or(KernelError::NoSpace)?;
                alias[..8].fill(b' ');
                let copy_len = stem_len.min(prefix_len);
                alias[..copy_len].copy_from_slice(&clean_stem[..copy_len]);
                alias[prefix_len] = b'~';
                alias[prefix_len + 1..prefix_len + 1 + digit_count].copy_from_slice(digits);
                if !self.alias_in_use(directory, &alias)? {
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(KernelError::NoSpace);
            }
        }
        if !needs_lfn {
            return Ok((alias, [[0; 32]; 2], 0));
        }
        let (records, count) = fat32_lfn::encode(name, &alias)?;
        Ok((alias, records, count))
    }

    fn write_named_entry(&mut self, directory: u32, name: &str, mut raw: [u8; 32]) -> Result<u64> {
        if !valid_lfn_component(name) {
            return Err(KernelError::InvalidArgument);
        }
        let mut cursor = 0;
        if self
            .directory_entry(directory, Some(name.as_bytes()), &mut cursor)?
            .is_some()
        {
            return Err(KernelError::AlreadyExists);
        }
        let (alias, records, lfn_count) = self.prepare_long_name(directory, name)?;
        raw[..11].copy_from_slice(&alias);
        let first = self.free_directory_slots(directory, lfn_count + 1)?;
        let short_id = first
            .checked_add(lfn_count as u64)
            .ok_or(KernelError::Corrupt)?;
        let mut entries = [(0u64, [0u8; 32]); 3];
        for (index, record) in records.iter().take(lfn_count).enumerate() {
            entries[index] = (first + index as u64, *record);
        }
        entries[lfn_count] = (short_id, raw);
        self.write_directory_entries(&entries[..lfn_count + 1])?;
        Ok(short_id)
    }

    fn node_from_entry(&self, id: u64, raw: &[u8; 32]) -> Result<Node> {
        let attr = raw[11];
        let cluster_hi = u16::from_le_bytes([raw[20], raw[21]]) as u32;
        let cluster_lo = u16::from_le_bytes([raw[26], raw[27]]) as u32;
        let first = (cluster_hi << 16) | cluster_lo;
        let size = u32::from_le_bytes(raw[28..32].try_into().map_err(|_| KernelError::Corrupt)?);
        let is_dir = attr & ATTR_DIRECTORY != 0;
        if (is_dir && !self.cluster_valid(first)) || (!is_dir && first == 0 && size != 0) {
            return Err(KernelError::Corrupt);
        }
        if first != 0 && !self.cluster_valid(first) {
            return Err(KernelError::Corrupt);
        }
        Ok(Node {
            start: first,
            size,
            is_dir,
            entry: id,
        })
    }

    fn directory_entry(
        &mut self,
        directory_cluster: u32,
        wanted: Option<&[u8]>,
        cursor: &mut u32,
    ) -> Result<Option<DirectoryRecord>> {
        if !self.cluster_valid(directory_cluster) {
            return Err(KernelError::Corrupt);
        }
        let target = *cursor;
        let mut ordinal = 0u32;
        let mut cluster = directory_cluster;
        let mut traversed = 0u32;
        let mut pending = [[0u8; 32]; 2];
        let mut pending_len = 0usize;
        let mut pending_overflow = false;
        loop {
            let base = self.cluster_sector(cluster)?;
            for sector_index in 0..self.geometry.sectors_per_cluster {
                let sector_no = base
                    .checked_add(u64::from(sector_index))
                    .ok_or(KernelError::Corrupt)?;
                let mut sector = [0u8; SECTOR];
                self.device.read(sector_no, &mut sector)?;
                for slot in 0..16usize {
                    let current = ordinal;
                    ordinal = ordinal.checked_add(1).ok_or(KernelError::Corrupt)?;
                    *cursor = ordinal;
                    let start = slot * 32;
                    let mut raw = [0u8; 32];
                    raw.copy_from_slice(&sector[start..start + 32]);
                    if raw[0] == 0 {
                        return Ok(None);
                    }
                    if raw[0] == 0xe5 {
                        pending_len = 0;
                        pending_overflow = false;
                        continue;
                    }
                    if raw[11] == ATTR_LONG_NAME {
                        if pending_len < pending.len() {
                            pending[pending_len] = raw;
                            pending_len += 1;
                        } else {
                            pending_overflow = true;
                        }
                        continue;
                    }
                    if raw[0] == b'.' || raw[11] & ATTR_VOLUME_ID != 0 {
                        pending_len = 0;
                        pending_overflow = false;
                        continue;
                    }
                    if raw[11] & 0xc0 != 0 {
                        return Err(KernelError::Corrupt);
                    }
                    let long_name = if pending_len != 0 && !pending_overflow {
                        let alias: &[u8; 11] =
                            raw[..11].try_into().map_err(|_| KernelError::Corrupt)?;
                        fat32_lfn::decode(&pending[..pending_len], alias).ok()
                    } else {
                        None
                    };
                    pending_len = 0;
                    pending_overflow = false;
                    let (display_name, display_len) = match long_name {
                        Some(decoded) => decoded,
                        None => render_short_name(&raw)?,
                    };
                    if let Some(name) = wanted {
                        if short_name_eq(&raw, name)
                            || name_eq(&display_name[..display_len as usize], name)
                        {
                            return Ok(Some((
                                sector_no * 16 + slot as u64,
                                raw,
                                display_name,
                                display_len,
                            )));
                        }
                    } else if current >= target {
                        return Ok(Some((
                            sector_no * 16 + slot as u64,
                            raw,
                            display_name,
                            display_len,
                        )));
                    }
                }
            }
            traversed = traversed.checked_add(1).ok_or(KernelError::Corrupt)?;
            if traversed > self.geometry.cluster_count {
                return Err(KernelError::Corrupt);
            }
            match self.next_cluster(cluster)? {
                Some(next) => cluster = next,
                None => return Ok(None),
            }
        }
    }

    fn parent_and_component(&mut self, path: &str) -> Result<(u32, [u8; MAX_NAME], u8)> {
        if !path.starts_with('/') || path == "/" || path.len() > crate::fs::vfs::MAX_PATH {
            return Err(KernelError::InvalidArgument);
        }
        let (parent_path, name) = path.rsplit_once('/').ok_or(KernelError::InvalidArgument)?;
        if !valid_lfn_component(name) {
            return Err(KernelError::InvalidArgument);
        }
        let parent = if parent_path.is_empty() {
            self.geometry.root_cluster
        } else {
            let node = self.lookup_path(parent_path)?;
            if !node.is_dir {
                return Err(KernelError::NotDirectory);
            }
            let raw = self.directory_entry_at(node.entry)?;
            if raw[11] & ATTR_READ_ONLY != 0 {
                return Err(KernelError::PermissionDenied);
            }
            node.start
        };
        let mut component = [0u8; MAX_NAME];
        component[..name.len()].copy_from_slice(name.as_bytes());
        Ok((parent, component, name.len() as u8))
    }

    fn preceding_lfn_slots(
        &mut self,
        directory: u32,
        short_id: u64,
        alias: &[u8; 11],
    ) -> Result<([u64; 2], usize)> {
        let mut ids = [0u64; 2];
        let mut records = [[0u8; 32]; 2];
        let mut pending = 0usize;
        let mut cluster = directory;
        let mut traversed = 0u32;
        loop {
            let base = self.cluster_sector(cluster)?;
            for sector_index in 0..self.geometry.sectors_per_cluster {
                let sector_no = base
                    .checked_add(u64::from(sector_index))
                    .ok_or(KernelError::Corrupt)?;
                let mut sector = [0u8; SECTOR];
                self.device.read(sector_no, &mut sector)?;
                for slot in 0..16usize {
                    let id = sector_no
                        .checked_mul(16)
                        .and_then(|value| value.checked_add(slot as u64))
                        .ok_or(KernelError::Corrupt)?;
                    let mut raw = [0u8; 32];
                    raw.copy_from_slice(&sector[slot * 32..slot * 32 + 32]);
                    if raw[0] == 0 {
                        return Err(KernelError::Corrupt);
                    }
                    if raw[0] == 0xe5 {
                        pending = 0;
                        continue;
                    }
                    if raw[11] == ATTR_LONG_NAME {
                        if pending < records.len() {
                            records[pending] = raw;
                            ids[pending] = id;
                            pending += 1;
                        } else {
                            pending = 0;
                        }
                        continue;
                    }
                    if id == short_id {
                        if pending != 0 && fat32_lfn::decode(&records[..pending], alias).is_ok() {
                            return Ok((ids, pending));
                        }
                        return Ok((ids, 0));
                    }
                    pending = 0;
                }
            }
            traversed = traversed.checked_add(1).ok_or(KernelError::Corrupt)?;
            if traversed > self.geometry.cluster_count {
                return Err(KernelError::Corrupt);
            }
            match self.next_cluster(cluster)? {
                Some(next) => cluster = next,
                None => return Err(KernelError::Corrupt),
            }
        }
    }

    fn chain_is_empty(&mut self, first: u32) -> Result<bool> {
        let mut cursor = 0;
        Ok(self.directory_entry(first, None, &mut cursor)?.is_none())
    }

    fn validate_chain_for_free(&mut self, first: u32) -> Result<()> {
        if first == 0 {
            return Ok(());
        }
        if !self.cluster_valid(first) {
            return Err(KernelError::Corrupt);
        }
        let mut current = first;
        for _ in 0..self.geometry.cluster_count {
            match self.next_cluster(current)? {
                Some(next) => current = next,
                None => return Ok(()),
            }
        }
        Err(KernelError::Corrupt)
    }

    fn mark_entry_deleted(&mut self, id: u64) -> Result<()> {
        let mut raw = self.directory_entry_at(id)?;
        if raw[0] == 0 || raw[0] == 0xe5 {
            return Err(KernelError::NotFound);
        }
        raw[0] = 0xe5;
        self.write_directory_entry(id, &raw)
    }

    fn lookup_path(&mut self, path: &str) -> Result<Node> {
        let mut directory = self.geometry.root_cluster;
        let mut components = path
            .strip_prefix('/')
            .ok_or(KernelError::InvalidArgument)?
            .split('/');
        loop {
            let component = components.next().ok_or(KernelError::InvalidArgument)?;
            if !valid_lfn_component(component) {
                return Err(KernelError::InvalidArgument);
            }
            let mut cursor = 0;
            let (entry, raw, _, _) = self
                .directory_entry(directory, Some(component.as_bytes()), &mut cursor)?
                .ok_or(KernelError::NotFound)?;
            let node = self.node_from_entry(entry, &raw)?;
            if components.clone().next().is_some() {
                if !node.is_dir {
                    return Err(KernelError::NotDirectory);
                }
                directory = node.start;
            } else {
                return Ok(node);
            }
        }
    }
}

fn looks_like_fat32_boot_sector(sector: &[u8; SECTOR]) -> bool {
    if sector[510..512] != MBR_SIGNATURE
        || !((sector[0] == 0xeb && sector[2] == 0x90) || sector[0] == 0xe9)
    {
        return false;
    }
    let bytes_per_sector = u16::from_le_bytes([sector[11], sector[12]]);
    let sectors_per_cluster = sector[13];
    let reserved = u16::from_le_bytes([sector[14], sector[15]]);
    let fats = sector[16];
    let root_entries = u16::from_le_bytes([sector[17], sector[18]]);
    let total16 = u16::from_le_bytes([sector[19], sector[20]]);
    let fat16 = u16::from_le_bytes([sector[22], sector[23]]);
    let total32 = u32::from_le_bytes([sector[32], sector[33], sector[34], sector[35]]);
    let fat32 = u32::from_le_bytes([sector[36], sector[37], sector[38], sector[39]]);
    let version = u16::from_le_bytes([sector[42], sector[43]]);
    bytes_per_sector == SECTOR as u16
        && sectors_per_cluster != 0
        && sectors_per_cluster <= 128
        && sectors_per_cluster.is_power_of_two()
        && reserved != 0
        && (1..=2).contains(&fats)
        && root_entries == 0
        && total16 == 0
        && fat16 == 0
        && total32 != 0
        && fat32 != 0
        && version == 0
}

fn valid_lfn_component(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name != "."
        && name != ".."
        && !name.ends_with(' ')
        && !name.ends_with('.')
        && name.chars().all(|ch| {
            !ch.is_control() && !matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
}

fn name_eq(stored: &[u8], wanted: &[u8]) -> bool {
    stored.len() == wanted.len()
        && stored.iter().zip(wanted).all(|(left, right)| {
            if left.is_ascii() && right.is_ascii() {
                ascii_upper(*left) == ascii_upper(*right)
            } else {
                left == right
            }
        })
}

fn valid_short_name(path: &[u8]) -> bool {
    if path.is_empty() || path.len() > 12 || path.contains(&b'/') {
        return false;
    }
    let mut parts = path.split(|b| *b == b'.');
    let base = parts.next().unwrap_or_default();
    let ext = parts.next();
    base.len() <= 8
        && !base.is_empty()
        && ext.is_none_or(|value| !value.is_empty() && value.len() <= 3)
        && parts.next().is_none()
        && path
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-' | b'.'))
}

fn encode_short_name(path: &[u8], output: &mut [u8]) -> Result<()> {
    if output.len() != 11 || !valid_short_name(path) {
        return Err(KernelError::InvalidArgument);
    }
    output.fill(b' ');
    let mut parts = path.split(|b| *b == b'.');
    let base = parts.next().ok_or(KernelError::InvalidArgument)?;
    let ext = parts.next().unwrap_or_default();
    for (dst, src) in output[..8].iter_mut().zip(base) {
        *dst = ascii_upper(*src);
    }
    for (dst, src) in output[8..].iter_mut().zip(ext) {
        *dst = ascii_upper(*src);
    }
    Ok(())
}

fn short_name_eq(raw: &[u8; 32], path: &[u8]) -> bool {
    if !valid_short_name(path) {
        return false;
    }
    let mut rendered = [0u8; 13];
    let mut len = 0usize;
    let base_end = raw[..8]
        .iter()
        .rposition(|b| *b != b' ')
        .map_or(0, |i| i + 1);
    let ext_end = raw[8..11]
        .iter()
        .rposition(|b| *b != b' ')
        .map_or(0, |i| i + 1);
    if base_end == 0 {
        return false;
    }
    for b in &raw[..base_end] {
        rendered[len] = ascii_upper(*b);
        len += 1;
    }
    if ext_end != 0 {
        rendered[len] = b'.';
        len += 1;
        for b in &raw[8..8 + ext_end] {
            rendered[len] = ascii_upper(*b);
            len += 1;
        }
    }
    len == path.len()
        && rendered[..len]
            .iter()
            .zip(path)
            .all(|(a, b)| *a == ascii_upper(*b))
}

fn ascii_upper(b: u8) -> u8 {
    if b.is_ascii_lowercase() { b - 32 } else { b }
}

fn render_short_name(raw: &[u8; 32]) -> Result<([u8; MAX_NAME], u8)> {
    let base_end = raw[..8]
        .iter()
        .rposition(|b| *b != b' ')
        .map_or(0, |i| i + 1);
    let ext_end = raw[8..11]
        .iter()
        .rposition(|b| *b != b' ')
        .map_or(0, |i| i + 1);
    let len = base_end + if ext_end > 0 { ext_end + 1 } else { 0 };
    if base_end == 0 || len > MAX_NAME || raw[..11].iter().any(|b| !b.is_ascii()) {
        return Err(KernelError::Corrupt);
    }
    let mut name = [0u8; MAX_NAME];
    name[..base_end].copy_from_slice(&raw[..base_end]);
    if ext_end > 0 {
        name[base_end] = b'.';
        for i in 0..ext_end {
            name[base_end + 1 + i] = raw[8 + i];
        }
    }
    Ok((name, len as u8))
}

impl<D: BlockDevice> FileSystem for Fat32<D> {
    fn lookup(&mut self, path: &str) -> Result<Node> {
        if path == "/" {
            return Ok(Node {
                start: self.geometry.root_cluster,
                size: 0,
                is_dir: true,
                entry: 0,
            });
        }
        let name = path.strip_prefix('/').ok_or(KernelError::InvalidArgument)?;
        if name.is_empty() {
            return Err(KernelError::InvalidArgument);
        }
        self.lookup_path(path)
    }

    fn create(&mut self, path: &str) -> Result<Node> {
        let (parent, name) = path.rsplit_once('/').ok_or(KernelError::InvalidArgument)?;
        if !path.starts_with('/') || name.is_empty() || name.contains('/') {
            return Err(KernelError::InvalidArgument);
        }
        let directory = if parent.is_empty() {
            self.geometry.root_cluster
        } else {
            let node = self.lookup_path(parent)?;
            if !node.is_dir {
                return Err(KernelError::NotDirectory);
            }
            if self.directory_entry_at(node.entry)?[11] & ATTR_READ_ONLY != 0 {
                return Err(KernelError::PermissionDenied);
            }
            node.start
        };
        let mut raw = [0u8; 32];
        raw[11] = 0x20;
        let id = self.write_named_entry(directory, name, raw)?;
        let entry = self.directory_entry_at(id)?;
        self.node_from_entry(id, &entry)
    }

    fn mkdir(&mut self, path: &str) -> Result<Node> {
        let (parent_path, name) = path.rsplit_once('/').ok_or(KernelError::InvalidArgument)?;
        if !path.starts_with('/') || name.is_empty() {
            return Err(KernelError::InvalidArgument);
        }
        let parent = if parent_path.is_empty() {
            self.geometry.root_cluster
        } else {
            let node = self.lookup_path(parent_path)?;
            if !node.is_dir {
                return Err(KernelError::NotDirectory);
            }
            if self.directory_entry_at(node.entry)?[11] & ATTR_READ_ONLY != 0 {
                return Err(KernelError::PermissionDenied);
            }
            node.start
        };
        let child = self.allocate_cluster()?;
        let base = self.cluster_sector(child)?;
        let mut sector = [0u8; SECTOR];
        self.device.read(base, &mut sector)?;
        let mut dot = [0u8; 32];
        dot[..11].copy_from_slice(b".          ");
        dot[11] = ATTR_DIRECTORY;
        dot[20..22].copy_from_slice(&((child >> 16) as u16).to_le_bytes());
        dot[26..28].copy_from_slice(&(child as u16).to_le_bytes());
        let mut dotdot = [0u8; 32];
        dotdot[..11].copy_from_slice(b"..         ");
        dotdot[11] = ATTR_DIRECTORY;
        dotdot[20..22].copy_from_slice(&((parent >> 16) as u16).to_le_bytes());
        dotdot[26..28].copy_from_slice(&(parent as u16).to_le_bytes());
        sector[..32].copy_from_slice(&dot);
        sector[32..64].copy_from_slice(&dotdot);
        if let Err(error) = self.device.write(base, &sector) {
            let _ = self.set_fat_entry(child, 0);
            return Err(error);
        }
        let mut raw = [0u8; 32];
        raw[11] = ATTR_DIRECTORY;
        raw[20..22].copy_from_slice(&((child >> 16) as u16).to_le_bytes());
        raw[26..28].copy_from_slice(&(child as u16).to_le_bytes());
        let id = match self.write_named_entry(parent, name, raw) {
            Ok(id) => id,
            Err(error) => {
                let _ = self.free_chain(child);
                return Err(error);
            }
        };
        let entry = self.directory_entry_at(id)?;
        self.node_from_entry(id, &entry)
    }

    fn unlink(&mut self, path: &str) -> Result<()> {
        let node = self.lookup_path(path)?;
        if node.is_dir {
            return Err(KernelError::IsDirectory);
        }
        let raw = self.directory_entry_at(node.entry)?;
        if raw[11] & ATTR_READ_ONLY != 0 {
            return Err(KernelError::PermissionDenied);
        }
        // Remove the namespace reference first. A later FAT write failure leaks
        // clusters rather than leaving a live file pointing at released storage.
        self.mark_entry_deleted(node.entry)?;
        self.free_chain(node.start)
    }

    fn rmdir(&mut self, path: &str) -> Result<()> {
        let node = self.lookup_path(path)?;
        if !node.is_dir {
            return Err(KernelError::NotDirectory);
        }
        let raw = self.directory_entry_at(node.entry)?;
        if raw[11] & ATTR_READ_ONLY != 0 {
            return Err(KernelError::PermissionDenied);
        }
        if !self.chain_is_empty(node.start)? {
            return Err(KernelError::Busy);
        }
        self.mark_entry_deleted(node.entry)?;
        self.free_chain(node.start)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        let (source_parent, _, _) = self.parent_and_component(from)?;
        let (target_parent, target_name, target_len) = self.parent_and_component(to)?;
        let source = self.lookup_path(from)?;
        if source_parent == target_parent && from.rsplit('/').next() == to.rsplit('/').next() {
            return Ok(());
        }
        if source.is_dir && source_parent != target_parent {
            // Moving directories requires updating and validating their ".." entry.
            return Err(KernelError::Unsupported);
        }
        let name = core::str::from_utf8(&target_name[..target_len as usize])
            .map_err(|_| KernelError::InvalidArgument)?;
        let mut cursor = 0;
        if let Some((target_id, _, _, _)) =
            self.directory_entry(target_parent, Some(name.as_bytes()), &mut cursor)?
        {
            if target_id != source.entry {
                return Err(KernelError::AlreadyExists);
            }
        }
        let raw = self.directory_entry_at(source.entry)?;
        if raw[11] & ATTR_READ_ONLY != 0 {
            return Err(KernelError::PermissionDenied);
        }

        // Publish the new name first. If this fails, the original entry remains
        // intact. A later source-cleanup failure can leave two links to the same
        // cluster, but never destroys the file's data.
        self.write_named_entry(target_parent, name, raw)?;
        let mut source_alias = [0u8; 11];
        source_alias.copy_from_slice(&raw[..11]);
        let (old_lfn_ids, old_lfn_count) =
            self.preceding_lfn_slots(source_parent, source.entry, &source_alias)?;
        let mut retired = [0u64; 3];
        retired[..old_lfn_count].copy_from_slice(&old_lfn_ids[..old_lfn_count]);
        retired[old_lfn_count] = source.entry;
        // Retire the old VFAT sequence and short entry together. If the bounded
        // sector update fails, best-effort rollback keeps the source namespace
        // entry intact; the already-published destination remains safe.
        self.mark_directory_entries_deleted(&retired[..old_lfn_count + 1])?;
        Ok(())
    }

    fn read(&mut self, node: &Node, offset: u32, buffer: &mut [u8]) -> Result<usize> {
        if node.is_dir {
            return Err(KernelError::IsDirectory);
        }
        if offset >= node.size || buffer.is_empty() {
            return Ok(0);
        }
        let count = buffer.len().min((node.size - offset) as usize);
        self.read_file_bytes(node.start, offset, &mut buffer[..count])
    }

    fn write(&mut self, node: &mut Node, offset: u32, input: &[u8]) -> Result<usize> {
        if node.is_dir {
            return Err(KernelError::IsDirectory);
        }
        if offset > node.size {
            return Err(KernelError::InvalidArgument);
        }
        let end = offset
            .checked_add(u32::try_from(input.len()).map_err(|_| KernelError::NoSpace)?)
            .ok_or(KernelError::NoSpace)?;
        if input.is_empty() {
            return Ok(0);
        }
        let cluster_bytes = self
            .geometry
            .sectors_per_cluster
            .checked_mul(SECTOR as u32)
            .ok_or(KernelError::Corrupt)?;
        let needed = end
            .checked_add(cluster_bytes - 1)
            .ok_or(KernelError::NoSpace)?
            / cluster_bytes;
        let mut raw = self.directory_entry_at(node.entry)?;
        if raw[11] & ATTR_DIRECTORY != 0 {
            return Err(KernelError::IsDirectory);
        }
        if raw[11] & ATTR_READ_ONLY != 0 {
            return Err(KernelError::PermissionDenied);
        }
        let mut first = node.start;
        self.ensure_chain_capacity(&mut first, needed)?;
        self.write_file_bytes(first, offset, input)?;
        raw[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
        raw[26..28].copy_from_slice(&(first as u16).to_le_bytes());
        raw[28..32].copy_from_slice(&end.max(node.size).to_le_bytes());
        self.write_directory_entry(node.entry, &raw)?;
        node.start = first;
        node.size = end.max(node.size);
        Ok(input.len())
    }

    fn truncate(&mut self, node: &mut Node) -> Result<()> {
        if node.is_dir {
            return Err(KernelError::IsDirectory);
        }
        let mut raw = self.directory_entry_at(node.entry)?;
        if raw[11] & ATTR_READ_ONLY != 0 {
            return Err(KernelError::PermissionDenied);
        }
        let old_first = node.start;
        raw[20..22].fill(0);
        raw[26..28].fill(0);
        raw[28..32].fill(0);
        // Detach the file before releasing clusters. A failure while freeing can
        // leak space, but cannot leave the directory pointing at a freed chain.
        self.write_directory_entry(node.entry, &raw)?;
        node.start = 0;
        node.size = 0;
        self.free_chain(old_first)
    }

    fn next_entry(&mut self, node: &Node, cursor: &mut u32) -> Result<Option<DirEntry>> {
        if !node.is_dir || !self.cluster_valid(node.start) {
            return Err(KernelError::NotDirectory);
        }
        let Some((entry_id, raw, name, name_len)) =
            self.directory_entry(node.start, None, cursor)?
        else {
            return Ok(None);
        };
        Ok(Some(DirEntry {
            name,
            name_len,
            node: self.node_from_entry(entry_id, &raw)?,
        }))
    }

    fn sync(&mut self) -> Result<()> {
        self.device.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    struct MemDisk {
        sectors: Vec<[u8; SECTOR]>,
    }
    impl BlockDevice for MemDisk {
        fn sector_count(&self) -> u64 {
            self.sectors.len() as u64
        }
        fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
            out.copy_from_slice(self.sectors.get(sector as usize).ok_or(KernelError::Io)?);
            Ok(())
        }
        fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
            self.sectors
                .get_mut(sector as usize)
                .ok_or(KernelError::Io)?
                .copy_from_slice(data);
            Ok(())
        }

        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    struct FaultDisk {
        inner: MemDisk,
        writes_before_failure: usize,
        failed: bool,
    }

    impl BlockDevice for FaultDisk {
        fn sector_count(&self) -> u64 {
            self.inner.sector_count()
        }

        fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
            self.inner.read(sector, out)
        }

        fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
            if !self.failed {
                if self.writes_before_failure == 0 {
                    self.failed = true;
                    return Err(KernelError::Io);
                }
                self.writes_before_failure -= 1;
            }
            self.inner.write(sector, data)
        }

        fn flush(&mut self) -> Result<()> {
            self.inner.flush()
        }
    }

    /// Simulates power loss: after the configured number of durable writes,
    /// every subsequent write fails, including best-effort rollback attempts.
    struct CrashDisk {
        inner: MemDisk,
        writes_before_loss: usize,
        power_lost: bool,
        writes_completed: usize,
    }

    impl BlockDevice for CrashDisk {
        fn sector_count(&self) -> u64 {
            self.inner.sector_count()
        }

        fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
            self.inner.read(sector, out)
        }

        fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
            if self.power_lost {
                return Err(KernelError::Io);
            }
            if self.writes_before_loss == 0 {
                self.power_lost = true;
                return Err(KernelError::Io);
            }
            self.writes_before_loss -= 1;
            self.inner.write(sector, data)?;
            self.writes_completed = self.writes_completed.saturating_add(1);
            Ok(())
        }

        fn flush(&mut self) -> Result<()> {
            if self.power_lost {
                Err(KernelError::Io)
            } else {
                self.inner.flush()
            }
        }
    }

    fn fixture() -> MemDisk {
        const RESERVED: usize = 32;
        const FAT_SECTORS: usize = 512;
        const FAT_COPIES: usize = 2;
        const CLUSTERS: usize = 65_525;
        const TOTAL: usize = RESERVED + FAT_COPIES * FAT_SECTORS + CLUSTERS;
        let mut disk = MemDisk {
            sectors: std::vec![[0; SECTOR]; TOTAL],
        };
        let b = &mut disk.sectors[0];
        b[0..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
        b[11..13].copy_from_slice(&512u16.to_le_bytes());
        b[13] = 1;
        b[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
        b[16] = FAT_COPIES as u8;
        b[17..19].copy_from_slice(&0u16.to_le_bytes());
        b[19..21].copy_from_slice(&0u16.to_le_bytes());
        b[22..24].copy_from_slice(&0u16.to_le_bytes());
        b[32..36].copy_from_slice(&(TOTAL as u32).to_le_bytes());
        b[36..40].copy_from_slice(&(FAT_SECTORS as u32).to_le_bytes());
        b[42..44].copy_from_slice(&0u16.to_le_bytes());
        b[44..48].copy_from_slice(&2u32.to_le_bytes());
        b[48..50].copy_from_slice(&u16::MAX.to_le_bytes());
        b[510..512].copy_from_slice(&MBR_SIGNATURE);
        let fat = RESERVED;
        disk.sectors[fat][0..4].copy_from_slice(&0x0fff_fff8u32.to_le_bytes());
        disk.sectors[fat][4..8].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
        disk.sectors[fat][8..12].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        disk.sectors[fat][12..16].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        let data_start = RESERVED + FAT_COPIES * FAT_SECTORS;
        let second_fat = RESERVED + FAT_SECTORS;
        let mut first_fat_entries = [0u8; 16];
        first_fat_entries.copy_from_slice(&disk.sectors[RESERVED][..16]);
        disk.sectors[second_fat][..16].copy_from_slice(&first_fat_entries);
        disk.sectors[data_start][0..11].copy_from_slice(b"HELLO   TXT");
        disk.sectors[data_start][11] = 0x20;
        disk.sectors[data_start][26..28].copy_from_slice(&3u16.to_le_bytes());
        disk.sectors[data_start][28..32].copy_from_slice(&5u32.to_le_bytes());
        disk.sectors[data_start + 1][..5].copy_from_slice(b"hello");
        disk
    }

    fn partitioned_fixture() -> MemDisk {
        let volume = fixture();
        let volume_sectors = volume.sectors.len();
        let start = 10usize;
        let mut sectors = std::vec![[0u8; SECTOR]; volume_sectors + start];
        sectors[start..].copy_from_slice(&volume.sectors);
        sectors[start][28..32].copy_from_slice(&(start as u32).to_le_bytes());

        let mbr = &mut sectors[0];
        let entry = 446;
        mbr[entry] = 0x80;
        mbr[entry + 4] = 0x0c;
        mbr[entry + 8..entry + 12].copy_from_slice(&(start as u32).to_le_bytes());
        mbr[entry + 12..entry + 16].copy_from_slice(&(volume_sectors as u32).to_le_bytes());
        mbr[510..512].copy_from_slice(&MBR_SIGNATURE);
        MemDisk { sectors }
    }

    fn extended_partition_fixture() -> (MemDisk, u64) {
        let mut disk = partitioned_fixture();
        let extended_start = disk.sectors.len() as u64 + 4;
        let extended_sectors = 40u64;
        disk.sectors
            .resize((extended_start + extended_sectors) as usize, [0u8; SECTOR]);
        let entry = 446 + 16;
        disk.sectors[0][entry + 4] = 0x0f;
        disk.sectors[0][entry + 8..entry + 12]
            .copy_from_slice(&(extended_start as u32).to_le_bytes());
        disk.sectors[0][entry + 12..entry + 16]
            .copy_from_slice(&(extended_sectors as u32).to_le_bytes());
        disk.sectors[extended_start as usize][510..512].copy_from_slice(&MBR_SIGNATURE);
        let logical = 446;
        disk.sectors[extended_start as usize][logical + 4] = 0x0c;
        disk.sectors[extended_start as usize][logical + 8..logical + 12]
            .copy_from_slice(&1u32.to_le_bytes());
        disk.sectors[extended_start as usize][logical + 12..logical + 16]
            .copy_from_slice(&4u32.to_le_bytes());
        (disk, extended_start)
    }

    fn enable_fsinfo(disk: &mut MemDisk, free_count: u32, next_free: u32) {
        disk.sectors[0][48..50].copy_from_slice(&1u16.to_le_bytes());
        let info = &mut disk.sectors[1];
        info[0..4].copy_from_slice(&FSINFO_LEAD_SIGNATURE.to_le_bytes());
        info[484..488].copy_from_slice(&FSINFO_STRUCT_SIGNATURE.to_le_bytes());
        info[488..492].copy_from_slice(&free_count.to_le_bytes());
        info[492..496].copy_from_slice(&next_free.to_le_bytes());
        info[508..512].copy_from_slice(&FSINFO_TRAIL_SIGNATURE.to_le_bytes());
    }

    #[test]
    fn valid_fsinfo_hints_guide_allocation_and_are_persisted() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 65_523, 5);
        let mut fs = Fat32::mount(disk).unwrap();
        assert_eq!(fs.allocation_hint, 5);
        let allocated = fs.allocate_cluster().unwrap();
        assert_eq!(allocated, 5);
        assert_eq!(fs.fsinfo_free_count, Some(65_522));
        let mut disk = fs.into_device();
        let mut info = [0u8; SECTOR];
        disk.read(1, &mut info).unwrap();
        assert_eq!(
            u32::from_le_bytes(info[488..492].try_into().unwrap()),
            65_522
        );
        assert_eq!(u32::from_le_bytes(info[492..496].try_into().unwrap()), 6);
        assert_eq!(
            u32::from_le_bytes(info[0..4].try_into().unwrap()),
            FSINFO_LEAD_SIGNATURE
        );
    }

    #[test]
    fn freeing_a_chain_increments_valid_fsinfo_free_count() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 65_523, 5);
        let mut fs = Fat32::mount(disk).unwrap();
        let allocated = fs.allocate_cluster().unwrap();
        assert_eq!(fs.fsinfo_free_count, Some(65_522));
        fs.free_chain(allocated).unwrap();
        assert_eq!(fs.fsinfo_free_count, Some(65_523));
        let mut disk = fs.into_device();
        let mut info = [0u8; SECTOR];
        disk.read(1, &mut info).unwrap();
        assert_eq!(
            u32::from_le_bytes(info[488..492].try_into().unwrap()),
            65_523
        );
        assert_eq!(
            u32::from_le_bytes(info[492..496].try_into().unwrap()),
            allocated
        );
    }

    #[test]
    fn invalid_fsinfo_signatures_disable_hints_without_blocking_mount() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 65_523, 5);
        disk.sectors[1][484] ^= 0xff;
        let mut fs = Fat32::mount(disk).unwrap();
        assert_eq!(fs.fsinfo_free_count, None);
        assert_eq!(fs.allocation_hint, 2);
        let allocated = fs.allocate_cluster().unwrap();
        assert_eq!(allocated, 4);
    }

    #[test]
    fn mirrored_fat_update_rolls_back_primary_when_secondary_write_fails() {
        let mut disk = fixture();
        // Distinct reserved high nibbles make sure rollback restores full sectors.
        disk.sectors[32][16..20].copy_from_slice(&0xa000_0000u32.to_le_bytes());
        disk.sectors[544][16..20].copy_from_slice(&0xb000_0000u32.to_le_bytes());
        let fault = FaultDisk {
            inner: disk,
            writes_before_failure: 1,
            failed: false,
        };
        let mut fs = Fat32::mount(fault).unwrap();
        assert_eq!(fs.set_fat_entry(4, 0x0fff_ffff), Err(KernelError::Io));
        let disk = fs.into_device();
        assert!(disk.failed);
        let mut primary = [0u8; SECTOR];
        let mut mirror = [0u8; SECTOR];
        let mut inner = disk.inner;
        inner.read(32, &mut primary).unwrap();
        inner.read(544, &mut mirror).unwrap();
        assert_eq!(
            u32::from_le_bytes(primary[16..20].try_into().unwrap()),
            0xa000_0000
        );
        assert_eq!(
            u32::from_le_bytes(mirror[16..20].try_into().unwrap()),
            0xb000_0000
        );
    }

    #[test]
    fn failed_mirrored_fat_rollback_is_visible_after_remount_and_allocation_uses_primary() {
        struct RollbackFailureDisk {
            inner: MemDisk,
            writes_before_failure: usize,
            first_failure_seen: bool,
            rollback_failure_seen: bool,
        }

        impl BlockDevice for RollbackFailureDisk {
            fn sector_count(&self) -> u64 {
                self.inner.sector_count()
            }

            fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
                self.inner.read(sector, out)
            }

            fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
                if !self.first_failure_seen {
                    if self.writes_before_failure == 0 {
                        self.first_failure_seen = true;
                        return Err(KernelError::Io);
                    }
                    self.writes_before_failure -= 1;
                } else if !self.rollback_failure_seen {
                    self.rollback_failure_seen = true;
                    return Err(KernelError::Io);
                }
                self.inner.write(sector, data)
            }

            fn flush(&mut self) -> Result<()> {
                self.inner.flush()
            }
        }

        let fault = RollbackFailureDisk {
            inner: fixture(),
            writes_before_failure: 1,
            first_failure_seen: false,
            rollback_failure_seen: false,
        };
        let mut fs = Fat32::mount(fault).unwrap();
        assert_eq!(fs.set_fat_entry(4, 0x0fff_ffff), Err(KernelError::Io));

        let disk = fs.into_device();
        assert!(disk.first_failure_seen);
        assert!(disk.rollback_failure_seen);
        let mut recovered = Fat32::mount(disk.inner).unwrap();
        assert_eq!(recovered.fat_entry(4).unwrap(), 0x0fff_ffff);

        let mirrors = recovered.inspect_fat_mirrors().unwrap();
        assert_eq!(mirrors.mismatched_sectors, 1);
        assert_eq!(mirrors.first_mismatch, Some(0));

        // The primary FAT remains authoritative for allocation. The stale
        // secondary copy must not cause cluster 4 to be allocated a second time.
        assert_eq!(recovered.allocate_cluster().unwrap(), 5);
    }

    #[test]
    fn primary_fat_audit_classifies_entries_without_writing() {
        let mut disk = fixture();
        disk.sectors[32][16..20].copy_from_slice(&0x0fff_fff0u32.to_le_bytes());
        disk.sectors[32][20..24].copy_from_slice(&BAD_CLUSTER.to_le_bytes());
        disk.sectors[32][24..28].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        let before = disk.sectors[32];
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_primary_fat().unwrap();
        assert_eq!(report.entries_scanned, 65_525);
        assert_eq!(report.free_clusters, 65_520);
        assert_eq!(report.end_of_chain_clusters, 2);
        assert_eq!(report.bad_clusters, 1);
        assert_eq!(report.reserved_entries, 1);
        assert_eq!(report.invalid_entries, 1);
        assert_eq!(report.first_invalid_cluster, Some(6));
        let disk = fs.into_device();
        assert_eq!(disk.sectors[32], before);
    }

    #[test]
    fn primary_fat_audit_reports_fixture_baseline() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let report = fs.audit_primary_fat().unwrap();
        assert_eq!(report.entries_scanned, 65_525);
        assert_eq!(report.free_clusters, 65_523);
        assert_eq!(report.end_of_chain_clusters, 2);
        assert_eq!(report.linked_clusters, 0);
        assert_eq!(report.bad_clusters, 0);
        assert_eq!(report.reserved_entries, 0);
        assert_eq!(report.invalid_entries, 0);
        assert_eq!(report.first_invalid_cluster, None);
    }

    #[test]
    fn fsinfo_audit_compares_hints_with_fat_without_writing() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 65_523, 4);
        let before = disk.sectors[1];
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_fsinfo().unwrap();
        assert!(report.sector_present);
        assert!(report.signatures_valid);
        assert_eq!(report.recorded_free_clusters, Some(65_523));
        assert_eq!(report.actual_free_clusters, 65_523);
        assert_eq!(report.free_count_matches, Some(true));
        assert_eq!(report.next_free_cluster, Some(4));
        assert_eq!(report.next_free_is_free, Some(true));
        assert_eq!(fs.into_device().sectors[1], before);
    }

    #[test]
    fn fsinfo_audit_accepts_matching_backup_copy_without_writing() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 65_523, 4);
        disk.sectors[0][50..52].copy_from_slice(&6u16.to_le_bytes());
        disk.sectors[7] = disk.sectors[1];
        let before_primary = disk.sectors[1];
        let before_backup = disk.sectors[7];
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_fsinfo().unwrap();
        assert_eq!(report.backup_sector, Some(7));
        assert_eq!(report.backup_sector_in_reserved_area, Some(true));
        assert_eq!(report.backup_signatures_valid, Some(true));
        assert_eq!(report.backup_free_count_matches, Some(true));
        assert_eq!(report.backup_next_free_matches, Some(true));
        let disk = fs.into_device();
        assert_eq!(disk.sectors[1], before_primary);
        assert_eq!(disk.sectors[7], before_backup);
    }

    #[test]
    fn fsinfo_audit_reports_backup_hint_mismatches() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 65_523, 4);
        disk.sectors[0][50..52].copy_from_slice(&6u16.to_le_bytes());
        disk.sectors[7] = disk.sectors[1];
        disk.sectors[7][488..492].copy_from_slice(&12u32.to_le_bytes());
        disk.sectors[7][492..496].copy_from_slice(&5u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_fsinfo().unwrap();
        assert_eq!(report.backup_signatures_valid, Some(true));
        assert_eq!(report.backup_free_count_matches, Some(false));
        assert_eq!(report.backup_next_free_matches, Some(false));
    }

    #[test]
    fn fsinfo_audit_does_not_read_backup_outside_reserved_region() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 65_523, 4);
        disk.sectors[0][50..52].copy_from_slice(&31u16.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_fsinfo().unwrap();
        assert_eq!(report.backup_sector, Some(32));
        assert_eq!(report.backup_sector_in_reserved_area, Some(false));
        assert_eq!(report.backup_signatures_valid, None);
        assert_eq!(report.backup_free_count_matches, None);
        assert_eq!(report.backup_next_free_matches, None);
    }

    #[test]
    fn fsinfo_audit_reports_invalid_backup_signatures() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 65_523, 4);
        disk.sectors[0][50..52].copy_from_slice(&6u16.to_le_bytes());
        disk.sectors[7] = disk.sectors[1];
        disk.sectors[7][484] ^= 0xff;
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_fsinfo().unwrap();
        assert_eq!(report.backup_signatures_valid, Some(false));
        assert_eq!(report.backup_free_count_matches, None);
        assert_eq!(report.backup_next_free_matches, None);
    }

    #[test]
    fn fsinfo_audit_reports_stale_count_and_allocated_hint() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 7, 3);
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_fsinfo().unwrap();
        assert_eq!(report.free_count_matches, Some(false));
        assert_eq!(report.next_free_is_free, Some(false));
    }

    #[test]
    fn directory_file_chain_audit_reports_valid_file_without_writing() {
        let disk = fixture();
        let before = disk.sectors[1056];
        let mut fs = Fat32::mount(disk).unwrap();
        let root = fs.geometry.root_cluster;
        let report = fs.audit_directory_file_chains(root).unwrap();
        assert_eq!(report.files_scanned, 1);
        assert_eq!(report.empty_files, 0);
        assert_eq!(report.files_with_short_chains, 0);
        assert_eq!(report.files_with_cycles, 0);
        assert_eq!(report.invalid_file_entries, 0);
        assert_eq!(fs.into_device().sectors[1056], before);
    }

    #[test]
    fn directory_file_chain_audit_reports_short_chain_and_cycle() {
        let mut disk = fixture();
        disk.sectors[1056][28..32].copy_from_slice(&513u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let root = fs.geometry.root_cluster;
        let report = fs.audit_directory_file_chains(root).unwrap();
        assert_eq!(report.files_with_short_chains, 1);

        let mut disk = fixture();
        disk.sectors[32][12..16].copy_from_slice(&3u32.to_le_bytes());
        disk.sectors[544][12..16].copy_from_slice(&3u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let root = fs.geometry.root_cluster;
        let report = fs.audit_directory_file_chains(root).unwrap();
        assert_eq!(report.files_with_cycles, 1);
    }

    #[test]
    fn directory_file_chain_audit_counts_empty_and_invalid_entries() {
        let mut disk = fixture();
        disk.sectors[1056][26..28].copy_from_slice(&0u16.to_le_bytes());
        disk.sectors[1056][28..32].copy_from_slice(&0u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let root = fs.geometry.root_cluster;
        let report = fs.audit_directory_file_chains(root).unwrap();
        assert_eq!(report.empty_files, 1);

        let mut disk = fixture();
        disk.sectors[1056][26..28].copy_from_slice(&0u16.to_le_bytes());
        disk.sectors[1056][28..32].copy_from_slice(&1u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let root = fs.geometry.root_cluster;
        let report = fs.audit_directory_file_chains(root).unwrap();
        assert_eq!(report.invalid_file_entries, 1);
    }

    #[test]
    fn cluster_ownership_audit_marks_tree_and_reports_no_orphans() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        fs.mkdir("/CHILD").unwrap();
        let mut nested = fs.create("/CHILD/INNER.TXT").unwrap();
        fs.write(&mut nested, 0, b"x").unwrap();
        let required = (fs.geometry.cluster_count as usize).div_ceil(8);
        let mut ownership = std::vec![0u8; required];
        let report = fs
            .audit_cluster_ownership(fs.geometry.root_cluster, &mut ownership)
            .unwrap();
        assert_eq!(report.bitmap_bytes_required, required);
        assert_eq!(report.clusters_marked, 4);
        assert_eq!(report.repeated_cluster_references, 0);
        assert_eq!(report.orphaned_allocated_clusters, Some(0));
        assert_eq!(report.directories_scanned, 2);
        assert_eq!(report.files_scanned, 2);
    }

    #[test]
    fn cluster_ownership_audit_reports_unreferenced_allocations() {
        let mut disk = fixture();
        for fat_sector in [32usize, 544usize] {
            disk.sectors[fat_sector][16..20].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        }
        let mut fs = Fat32::mount(disk).unwrap();
        let required = (fs.geometry.cluster_count as usize).div_ceil(8);
        let mut ownership = std::vec![0u8; required];
        let report = fs
            .audit_cluster_ownership(fs.geometry.root_cluster, &mut ownership)
            .unwrap();
        assert_eq!(report.orphaned_allocated_clusters, Some(1));
        assert_eq!(report.clusters_marked, 2);
    }

    #[test]
    fn cluster_ownership_audit_withholds_orphan_total_on_cross_link() {
        let mut disk = fixture();
        let data_start = 32 + 2 * 512;
        let second = &mut disk.sectors[data_start][32..64];
        second[..11].copy_from_slice(b"OTHER   TXT");
        second[11] = 0x20;
        second[26..28].copy_from_slice(&3u16.to_le_bytes());
        second[28..32].copy_from_slice(&5u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let required = (fs.geometry.cluster_count as usize).div_ceil(8);
        let mut ownership = std::vec![0u8; required];
        let report = fs
            .audit_cluster_ownership(fs.geometry.root_cluster, &mut ownership)
            .unwrap();
        assert_eq!(report.repeated_cluster_references, 1);
        assert_eq!(report.orphaned_allocated_clusters, None);
    }

    #[test]
    fn cluster_ownership_audit_rejects_short_workspace() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let mut ownership = [0u8; 1];
        assert_eq!(
            fs.audit_cluster_ownership(fs.geometry.root_cluster, &mut ownership),
            Err(KernelError::InvalidArgument)
        );
    }

    #[test]
    fn directory_tree_audit_visits_nested_files_without_writing() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let child = fs.mkdir("/CHILD").unwrap();
        let mut nested = fs.create("/CHILD/INNER.TXT").unwrap();
        fs.write(&mut nested, 0, b"x").unwrap();
        let root_sector = fs.cluster_sector(fs.geometry.root_cluster).unwrap() as usize;
        let child_sector = fs.cluster_sector(child.start).unwrap() as usize;
        let report = fs.audit_directory_tree(fs.geometry.root_cluster).unwrap();
        assert_eq!(report.directories_scanned, 2);
        assert_eq!(report.files_scanned, 2);
        assert_eq!(report.empty_files, 0);
        assert_eq!(report.files_with_short_chains, 0);
        assert_eq!(report.files_with_cycles, 0);
        assert_eq!(report.invalid_file_entries, 0);
        assert_eq!(report.invalid_directory_entries, 0);
        assert_eq!(report.directory_cycles, 0);
        assert_eq!(report.maximum_depth_reached, 2);
        let disk = fs.into_device();
        assert_eq!(disk.sectors[root_sector][..11], *b"HELLO   TXT");
        assert_eq!(disk.sectors[child_sector][0], b'.');
    }

    #[test]
    fn directory_tree_audit_reports_ancestor_directory_cycles() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let child = fs.mkdir("/CHILD").unwrap();
        let mut disk = fs.into_device();
        let child_sector = 1056 + (child.start - 2) as usize;
        let entry = &mut disk.sectors[child_sector][64..96];
        entry[..11].copy_from_slice(b"BACK       ");
        entry[11] = ATTR_DIRECTORY;
        entry[26..28].copy_from_slice(&2u16.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_directory_tree(2).unwrap();
        assert_eq!(report.directories_scanned, 2);
        assert_eq!(report.directory_cycles, 1);
        assert_eq!(report.maximum_depth_reached, 2);
    }

    #[test]
    fn directory_audit_reports_root_entries_without_writing() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let root = fs.geometry.root_cluster;
        let report = fs.audit_directory(root).unwrap();
        assert_eq!(report.active_entries, 1);
        assert_eq!(report.deleted_entries, 0);
        assert_eq!(report.long_name_records, 0);
        assert_eq!(report.malformed_long_name_sequences, 0);
        assert_eq!(report.invalid_entries, 0);
        assert!(report.reached_end_marker);
        let disk = fs.into_device();
        assert_eq!(disk.sectors[1056][0], b'H');
    }

    #[test]
    fn directory_audit_reports_invalid_attributes_without_writing() {
        let mut disk = fixture();
        disk.sectors[1056][11] |= 0xc0;
        let before = disk.sectors[1056];
        let mut fs = Fat32::mount(disk).unwrap();
        let root = fs.geometry.root_cluster;
        let report = fs.audit_directory(root).unwrap();
        assert_eq!(report.active_entries, 1);
        assert_eq!(report.invalid_entries, 1);
        let disk = fs.into_device();
        assert_eq!(disk.sectors[1056], before);
    }

    #[test]
    fn directory_audit_counts_deleted_slots() {
        let mut disk = fixture();
        disk.sectors[1056][0] = 0xe5;
        let mut fs = Fat32::mount(disk).unwrap();
        let root = fs.geometry.root_cluster;
        let report = fs.audit_directory(root).unwrap();
        assert_eq!(report.deleted_entries, 1);
        assert_eq!(report.active_entries, 0);
        assert!(report.reached_end_marker);
    }

    #[test]
    fn chain_audit_reports_a_valid_single_cluster_chain_without_writing() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let report = fs.audit_chain(3).unwrap();
        assert_eq!(
            report,
            FatChainAuditReport {
                first_cluster: 3,
                clusters_visited: 1,
                reached_end_of_chain: true,
                cycle_detected: false,
            }
        );
        let disk = fs.into_device();
        assert_eq!(
            u32::from_le_bytes(disk.sectors[32][12..16].try_into().unwrap()),
            0x0fff_ffff
        );
    }

    #[test]
    fn chain_audit_detects_cycles_using_constant_memory() {
        let mut disk = fixture();
        disk.sectors[32][16..20].copy_from_slice(&5u32.to_le_bytes());
        disk.sectors[32][20..24].copy_from_slice(&4u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_chain(4).unwrap();
        assert!(report.cycle_detected);
        assert!(!report.reached_end_of_chain);
        let disk = fs.into_device();
        assert_eq!(
            u32::from_le_bytes(disk.sectors[32][16..20].try_into().unwrap()),
            5
        );
    }

    #[test]
    fn chain_audit_rejects_invalid_first_cluster() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        assert_eq!(fs.audit_chain(1), Err(KernelError::InvalidArgument));
    }

    #[test]
    fn chain_audit_propagates_invalid_fat_links() {
        let mut disk = fixture();
        disk.sectors[32][12..16].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        assert_eq!(fs.audit_chain(3), Err(KernelError::Corrupt));
    }

    #[test]
    fn file_chain_audit_accepts_a_single_cluster_file_without_writing() {
        let disk = fixture();
        let before = disk.sectors[32];
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_file_chain(3, 5).unwrap();
        assert_eq!(report.first_cluster, 3);
        assert_eq!(report.file_size_bytes, 5);
        assert_eq!(report.cluster_size_bytes, 512);
        assert_eq!(report.required_clusters, 1);
        assert_eq!(report.allocated_clusters, Some(1));
        assert!(report.chain_complete);
        assert!(report.has_enough_clusters);
        assert_eq!(fs.into_device().sectors[32], before);
    }

    #[test]
    fn file_chain_audit_reports_a_chain_too_short_for_file_size() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let report = fs.audit_file_chain(3, 513).unwrap();
        assert_eq!(report.required_clusters, 2);
        assert_eq!(report.allocated_clusters, Some(1));
        assert!(report.chain_complete);
        assert!(!report.has_enough_clusters);
    }

    #[test]
    fn file_chain_audit_reports_cycles_and_empty_files() {
        let mut disk = fixture();
        disk.sectors[32][16..20].copy_from_slice(&5u32.to_le_bytes());
        disk.sectors[32][20..24].copy_from_slice(&4u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let cyclic = fs.audit_file_chain(4, 1_024).unwrap();
        assert_eq!(cyclic.first_cluster, 4);
        assert_eq!(cyclic.allocated_clusters, None);
        assert!(!cyclic.chain_complete);
        assert!(!cyclic.has_enough_clusters);

        let empty = fs.audit_file_chain(0, 0).unwrap();
        assert_eq!(empty.required_clusters, 0);
        assert_eq!(empty.allocated_clusters, Some(0));
        assert!(empty.chain_complete);
        assert!(empty.has_enough_clusters);
        assert_eq!(fs.audit_file_chain(0, 1), Err(KernelError::InvalidArgument));
    }

    #[test]
    fn fat_mirror_inspection_detects_divergence_without_writing() {
        let mut disk = fixture();
        disk.sectors[32][16..20].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        let before = disk.sectors[544];
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.inspect_fat_mirrors().unwrap();
        assert_eq!(report.sectors_compared, 512);
        assert_eq!(report.mismatched_sectors, 1);
        assert_eq!(report.first_mismatch, Some(0));
        let disk = fs.into_device();
        assert_eq!(disk.sectors[544], before);
    }

    #[test]
    fn explicit_primary_to_secondary_repair_restores_mirror_equality() {
        let mut disk = fixture();
        disk.sectors[32][16..20].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.repair_secondary_fat_from_primary().unwrap();
        assert_eq!(report.sectors_examined, 512);
        assert_eq!(report.sectors_repaired, 1);
        let verification = fs.inspect_fat_mirrors().unwrap();
        assert_eq!(verification.mismatched_sectors, 0);
        assert_eq!(verification.first_mismatch, None);
    }

    #[test]
    fn interrupted_explicit_repair_can_leave_a_partially_copied_mirror() {
        let mut disk = fixture();
        disk.sectors[32][16..20].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        disk.sectors[33][0] = 0x5a;
        let crash = CrashDisk {
            inner: disk,
            writes_before_loss: 1,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(crash).unwrap();
        assert_eq!(fs.repair_secondary_fat_from_primary(), Err(KernelError::Io));
        let disk = fs.into_device().inner;
        assert_eq!(disk.sectors[544][16..20], 0x0fff_ffffu32.to_le_bytes());
        assert_eq!(disk.sectors[545][0], 0);
    }

    #[test]
    fn mount_does_not_repair_divergent_fat_copies() {
        let mut disk = fixture();
        disk.sectors[32][16..20].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        let fs = Fat32::mount(disk).unwrap();
        let disk = fs.into_device();
        assert_eq!(
            u32::from_le_bytes(disk.sectors[32][16..20].try_into().unwrap()),
            0x0fff_ffff
        );
        assert_eq!(
            u32::from_le_bytes(disk.sectors[544][16..20].try_into().unwrap()),
            0
        );
    }

    #[test]
    fn simulated_power_loss_during_fat_mirroring_exposes_divergence() {
        let crash = CrashDisk {
            inner: fixture(),
            writes_before_loss: 1,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(crash).unwrap();
        assert_eq!(fs.set_fat_entry(4, 0x0fff_ffff), Err(KernelError::Io));
        let disk = fs.into_device().inner;
        let mut primary = [0u8; SECTOR];
        let mut mirror = [0u8; SECTOR];
        let mut disk = disk;
        disk.read(32, &mut primary).unwrap();
        disk.read(544, &mut mirror).unwrap();
        assert_eq!(
            u32::from_le_bytes(primary[16..20].try_into().unwrap()),
            0x0fff_ffff
        );
        assert_eq!(u32::from_le_bytes(mirror[16..20].try_into().unwrap()), 0);

        // Current mount selects the primary FAT but deliberately does not repair
        // or reconcile the divergent secondary copy.
        let mut remounted = Fat32::mount(disk).unwrap();
        assert_eq!(remounted.fat_entry(4).unwrap(), 0x0fff_ffff);
        let mut disk = remounted.into_device();
        disk.read(544, &mut mirror).unwrap();
        assert_eq!(u32::from_le_bytes(mirror[16..20].try_into().unwrap()), 0);
    }

    #[test]
    fn simulated_power_loss_during_directory_batch_leaves_partial_metadata() {
        let crash = CrashDisk {
            inner: fixture(),
            writes_before_loss: 1,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(crash).unwrap();
        let mut first = [0u8; 32];
        first[0] = b'A';
        let mut second = [0u8; 32];
        second[0] = b'B';
        let entries = [(1000 * 16, first), (1001 * 16, second)];
        assert_eq!(fs.write_directory_entries(&entries), Err(KernelError::Io));

        let disk = fs.into_device().inner;
        assert_eq!(disk.sectors[1000][0], b'A');
        assert_eq!(disk.sectors[1001][0], 0);
        // A readable BPB is not evidence that the interrupted namespace batch
        // was completed or repaired.
        assert!(Fat32::mount(disk).is_ok());
    }

    #[test]
    fn directory_entry_batch_rolls_back_prior_and_failed_sector_writes() {
        let mut disk = fixture();
        disk.sectors[1000][..].fill(0x31);
        disk.sectors[1001][..].fill(0x72);
        let original_a = disk.sectors[1000];
        let original_b = disk.sectors[1001];
        let fault = FaultDisk {
            inner: disk,
            writes_before_failure: 1,
            failed: false,
        };
        let mut fs = Fat32::mount(fault).unwrap();
        let mut first = [0u8; 32];
        first[0] = b'A';
        let mut second = [0u8; 32];
        second[0] = b'B';
        let entries = [(1000 * 16, first), (1001 * 16, second)];
        assert_eq!(fs.write_directory_entries(&entries), Err(KernelError::Io));
        let disk = fs.into_device();
        assert!(disk.failed);
        assert_eq!(disk.inner.sectors[1000], original_a);
        assert_eq!(disk.inner.sectors[1001], original_b);
    }

    #[test]
    fn directory_entry_batch_coalesces_records_in_the_same_sector() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let mut first = [0u8; 32];
        first[0] = b'A';
        let mut second = [0u8; 32];
        second[0] = b'B';
        let entries = [(1000 * 16, first), (1000 * 16 + 1, second)];
        fs.write_directory_entries(&entries).unwrap();
        let disk = fs.into_device();
        assert_eq!(disk.sectors[1000][0], b'A');
        assert_eq!(disk.sectors[1000][32], b'B');
    }

    #[test]
    fn creates_and_reads_vfat_long_file_names_with_unique_aliases() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let first = fs.create("/Long filename.txt").unwrap();
        let second = fs.create("/Long filename 2.txt").unwrap();
        assert_ne!(
            &fs.directory_entry_at(first.entry).unwrap()[..11],
            &fs.directory_entry_at(second.entry).unwrap()[..11]
        );
        assert_eq!(fs.lookup("/Long filename.txt").unwrap().entry, first.entry);
        assert_eq!(
            fs.lookup("/Long filename 2.txt").unwrap().entry,
            second.entry
        );
        let mut cursor = 0;
        let root = Node {
            start: fs.geometry.root_cluster,
            size: 0,
            is_dir: true,
            entry: 0,
        };
        let mut found_first = false;
        let mut found_second = false;
        while let Some(entry) = fs.next_entry(&root, &mut cursor).unwrap() {
            found_first |= entry.name() == b"Long filename.txt";
            found_second |= entry.name() == b"Long filename 2.txt";
        }
        assert!(found_first && found_second);
    }

    #[test]
    fn creates_and_resolves_vfat_long_directory_names() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let directory = fs.mkdir("/Documents and Notes").unwrap();
        assert!(directory.is_dir);
        assert_eq!(
            fs.lookup("/Documents and Notes").unwrap().entry,
            directory.entry
        );
    }

    #[test]
    fn creates_and_removes_nested_directories() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let directory = fs.mkdir("/DOCS").unwrap();
        assert!(directory.is_dir);
        let nested = fs.mkdir("/DOCS/NOTES").unwrap();
        assert!(nested.is_dir);
        assert_eq!(fs.rmdir("/DOCS"), Err(KernelError::Busy));
        fs.rmdir("/DOCS/NOTES").unwrap();
        fs.rmdir("/DOCS").unwrap();
        assert_eq!(fs.lookup("/DOCS"), Err(KernelError::NotFound));
    }

    #[test]
    fn unlinks_files_and_reclaims_their_cluster_chain() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let mut file = fs.create("/REMOVE.BIN").unwrap();
        let payload = [0x6au8; 900];
        fs.write(&mut file, 0, &payload).unwrap();
        let first = file.start;
        fs.unlink("/REMOVE.BIN").unwrap();
        assert_eq!(fs.lookup("/REMOVE.BIN"), Err(KernelError::NotFound));
        assert_eq!(fs.fat_entry(first).unwrap(), 0);
    }

    #[test]
    fn renames_entries_and_moves_files_across_directories() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        fs.rename("/HELLO.TXT", "/GREET.TXT").unwrap();
        assert_eq!(fs.lookup("/HELLO.TXT"), Err(KernelError::NotFound));
        assert_eq!(fs.lookup("/greet.txt").unwrap().size, 5);
        fs.mkdir("/OTHER").unwrap();
        fs.rename("/GREET.TXT", "/OTHER/GREET.TXT").unwrap();
        assert_eq!(fs.lookup("/GREET.TXT"), Err(KernelError::NotFound));
        assert_eq!(fs.lookup("/OTHER/GREET.TXT").unwrap().size, 5);
    }

    #[test]
    fn vfs_rejects_unlink_and_rmdir_while_nodes_are_open() {
        use crate::fs::vfs::{O_RDONLY, O_RDWR};

        let mut mounted = crate::fs::NebulaVfs::mount(fixture()).unwrap();
        let file = mounted.open(7, "/HELLO.TXT", O_RDWR).unwrap();
        assert_eq!(mounted.unlink("/HELLO.TXT"), Err(KernelError::Busy));
        mounted.close(7, file).unwrap();
        mounted.unlink("/HELLO.TXT").unwrap();

        mounted.mkdir("/DOCS").unwrap();
        let directory = mounted.open(7, "/DOCS", O_RDONLY).unwrap();
        assert_eq!(mounted.rmdir("/DOCS"), Err(KernelError::Busy));
        mounted.close(7, directory).unwrap();
        mounted.rmdir("/DOCS").unwrap();
    }

    fn install_lfn_entry(disk: &mut MemDisk, name: &str, alias: &[u8; 11], corrupt: bool) {
        let data_start = 32 + 2 * 512;
        let (mut records, count) = fat32_lfn::encode(name, alias).unwrap();
        if corrupt {
            records[0][13] ^= 0x80;
        }
        for (index, record) in records.iter().take(count).enumerate() {
            let start = index * 32;
            disk.sectors[data_start][start..start + 32].copy_from_slice(record);
        }
        let mut short = [0u8; 32];
        short[..11].copy_from_slice(alias);
        short[11] = 0x20;
        short[26..28].copy_from_slice(&3u16.to_le_bytes());
        short[28..32].copy_from_slice(&5u32.to_le_bytes());
        let start = count * 32;
        disk.sectors[data_start][start..start + 32].copy_from_slice(&short);
    }

    #[test]
    fn resolves_and_lists_valid_vfat_long_names() {
        let mut disk = fixture();
        let alias = *b"LONGFI~1TXT";
        install_lfn_entry(&mut disk, "Long filename.txt", &alias, false);
        let mut fs = Fat32::mount(disk).unwrap();
        let node = fs.lookup("/long filename.txt").unwrap();
        assert_eq!(node.size, 5);
        let mut cursor = 0;
        let entry = fs
            .next_entry(
                &Node {
                    start: fs.geometry.root_cluster,
                    size: 0,
                    is_dir: true,
                    entry: 0,
                },
                &mut cursor,
            )
            .unwrap()
            .unwrap();
        assert_eq!(entry.name(), b"Long filename.txt");
    }

    #[test]
    fn malformed_vfat_sequence_falls_back_to_short_alias() {
        let mut disk = fixture();
        let alias = *b"LONGFI~1TXT";
        install_lfn_entry(&mut disk, "Long filename.txt", &alias, true);
        let mut fs = Fat32::mount(disk).unwrap();
        assert_eq!(fs.lookup("/Long filename.txt"), Err(KernelError::NotFound));
        assert_eq!(fs.lookup("/LONGFI~1.TXT").unwrap().size, 5);
        let mut cursor = 0;
        let entry = fs
            .next_entry(
                &Node {
                    start: fs.geometry.root_cluster,
                    size: 0,
                    is_dir: true,
                    entry: 0,
                },
                &mut cursor,
            )
            .unwrap()
            .unwrap();
        assert_eq!(entry.name(), b"LONGFI~1.TXT");
    }

    #[test]
    fn partition_table_audit_marks_superfloppy_as_not_partitioned() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let report = fs.audit_partition_table().unwrap();
        assert!(!report.partitioned_volume);
        assert_eq!(report.signature_valid, None);
        assert_eq!(report.mounted_volume_entry_matches, None);
    }

    #[test]
    fn partition_table_audit_matches_mounted_fat32_extent_without_writing() {
        let disk = partitioned_fixture();
        let before = disk.sectors.clone();
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_partition_table().unwrap();
        assert!(report.partitioned_volume);
        assert_eq!(report.signature_valid, Some(true));
        assert_eq!(report.non_empty_entries, 1);
        assert_eq!(report.invalid_boot_indicators, 0);
        assert_eq!(report.invalid_extents, 0);
        assert_eq!(report.overlapping_partition_pairs, 0);
        assert_eq!(report.matching_volume_entries, 1);
        assert_eq!(report.mounted_partition_entry, Some(0));
        assert_eq!(report.mounted_partition_type, Some(0x0c));
        assert_eq!(report.mounted_volume_entry_matches, Some(true));
        assert_eq!(fs.device.sectors, before);
    }

    #[test]
    fn partition_table_audit_reports_invalid_and_overlapping_entries() {
        let mut disk = partitioned_fixture();
        let first = 446;
        let second = first + 16;
        disk.sectors[0][first] = 0x7f;
        disk.sectors[0][second] = 0;
        disk.sectors[0][second + 4] = 0x83;
        disk.sectors[0][second + 8..second + 12].copy_from_slice(&20u32.to_le_bytes());
        disk.sectors[0][second + 12..second + 16].copy_from_slice(&100u32.to_le_bytes());
        let before = disk.sectors[0];
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_partition_table().unwrap();
        assert_eq!(report.invalid_boot_indicators, 1);
        assert_eq!(report.overlapping_partition_pairs, 1);
        assert_eq!(report.mounted_volume_entry_matches, Some(true));
        assert_eq!(fs.device.sectors[0], before);
    }

    #[test]
    fn partition_table_audit_reports_out_of_device_extents() {
        let mut disk = partitioned_fixture();
        let second = 446 + 16;
        disk.sectors[0][second + 4] = 0x83;
        disk.sectors[0][second + 8..second + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        disk.sectors[0][second + 12..second + 16].copy_from_slice(&2u32.to_le_bytes());
        let before = disk.sectors[0];
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_partition_table().unwrap();
        assert_eq!(report.invalid_extents, 1);
        assert_eq!(report.overlapping_partition_pairs, 0);
        assert_eq!(report.mounted_volume_entry_matches, Some(true));
        assert_eq!(fs.device.sectors[0], before);
    }

    #[test]
    fn partition_table_audit_walks_extended_partition_without_writing() {
        let (disk, _) = extended_partition_fixture();
        let before = disk.sectors.clone();
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_partition_table().unwrap();
        assert_eq!(report.extended_partition_entries, 1);
        assert_eq!(report.logical_partition_entries, 1);
        assert_eq!(report.invalid_ebr_sectors, 0);
        assert_eq!(report.ebr_chain_loops, 0);
        assert_eq!(report.ebr_chain_truncations, 0);
        assert_eq!(report.overlapping_logical_partition_pairs, 0);
        assert_eq!(report.mounted_volume_entry_matches, Some(true));
        assert_eq!(fs.device.sectors, before);
    }

    #[test]
    fn partition_table_audit_detects_ebr_chain_loop() {
        let (mut disk, extended_start) = extended_partition_fixture();
        let first_link = 446 + 16;
        disk.sectors[extended_start as usize][first_link + 4] = 0x0f;
        disk.sectors[extended_start as usize][first_link + 8..first_link + 12]
            .copy_from_slice(&5u32.to_le_bytes());
        disk.sectors[extended_start as usize][first_link + 12..first_link + 16]
            .copy_from_slice(&30u32.to_le_bytes());
        let second_ebr = extended_start + 5;
        disk.sectors[second_ebr as usize][510..512].copy_from_slice(&MBR_SIGNATURE);
        disk.sectors[second_ebr as usize][first_link + 4] = 0x0f;
        disk.sectors[second_ebr as usize][first_link + 8..first_link + 12]
            .copy_from_slice(&5u32.to_le_bytes());
        disk.sectors[second_ebr as usize][first_link + 12..first_link + 16]
            .copy_from_slice(&30u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_partition_table().unwrap();
        assert_eq!(report.logical_partition_entries, 1);
        assert_eq!(report.ebr_chain_loops, 1);
    }

    #[test]
    fn partition_table_audit_reports_invalid_ebr_signature() {
        let (mut disk, extended_start) = extended_partition_fixture();
        disk.sectors[extended_start as usize][510..512].fill(0);
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_partition_table().unwrap();
        assert_eq!(report.extended_partition_entries, 1);
        assert_eq!(report.logical_partition_entries, 0);
        assert_eq!(report.invalid_ebr_sectors, 1);
    }

    #[test]
    fn partition_table_audit_rejects_logical_extent_outside_container() {
        let (mut disk, extended_start) = extended_partition_fixture();
        let logical = 446;
        disk.sectors[extended_start as usize][logical + 12..logical + 16]
            .copy_from_slice(&u32::MAX.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_partition_table().unwrap();
        assert_eq!(report.logical_partition_entries, 0);
        assert_eq!(report.invalid_extents, 1);
    }

    #[test]
    fn partition_table_audit_reports_changed_mbr_signature() {
        let disk = partitioned_fixture();
        let mut fs = Fat32::mount(disk).unwrap();
        fs.device.sectors[0][510..512].fill(0);
        let report = fs.audit_partition_table().unwrap();
        assert_eq!(report.signature_valid, Some(false));
        assert_eq!(report.mounted_volume_entry_matches, Some(false));
    }

    #[test]
    fn partition_table_audit_detects_mounted_extent_mutation() {
        let disk = partitioned_fixture();
        let mut fs = Fat32::mount(disk).unwrap();
        let entry = 446;
        fs.device.sectors[0][entry + 12..entry + 16].copy_from_slice(&100u32.to_le_bytes());
        let report = fs.audit_partition_table().unwrap();
        assert_eq!(report.matching_volume_entries, 0);
        assert_eq!(report.mounted_volume_entry_matches, Some(false));
    }

    #[test]
    fn boot_sector_audit_reports_primary_geometry_matches_without_writing() {
        let disk = fixture();
        let before = disk.sectors.clone();
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_boot_sector().unwrap();
        assert!(report.bytes_per_sector_matches);
        assert!(report.sectors_per_cluster_matches);
        assert!(report.reserved_sector_count_matches);
        assert!(report.fat_count_matches);
        assert!(report.total_sector_count_matches);
        assert!(report.fat_size_matches);
        assert!(report.root_cluster_matches);
        assert!(report.fsinfo_sector_matches);
        assert!(report.backup_sector_matches);
        assert!(report.data_region_layout_matches);
        assert!(report.legacy_fat_fields_valid);
        assert_eq!(fs.device.sectors, before);
    }

    #[test]
    fn boot_sector_audit_detects_primary_geometry_changes_after_mount() {
        let disk = fixture();
        let mut fs = Fat32::mount(disk).unwrap();
        fs.device.sectors[0][13] = 2;
        fs.device.sectors[0][14..16].copy_from_slice(&31u16.to_le_bytes());
        fs.device.sectors[0][16] = 1;
        fs.device.sectors[0][32..36].copy_from_slice(&70_000u32.to_le_bytes());
        fs.device.sectors[0][36..40].copy_from_slice(&511u32.to_le_bytes());
        fs.device.sectors[0][44..48].copy_from_slice(&3u32.to_le_bytes());
        fs.device.sectors[0][42..44].copy_from_slice(&1u16.to_le_bytes());
        let report = fs.audit_boot_sector().unwrap();
        assert!(!report.sectors_per_cluster_matches);
        assert!(!report.reserved_sector_count_matches);
        assert!(!report.fat_count_matches);
        assert!(!report.total_sector_count_matches);
        assert!(!report.fat_size_matches);
        assert!(!report.root_cluster_matches);
        assert!(!report.data_region_layout_matches);
        assert!(!report.legacy_fat_fields_valid);
    }

    #[test]
    fn boot_sector_audit_detects_reserved_metadata_pointer_changes() {
        let mut disk = fixture();
        enable_fsinfo(&mut disk, 65_523, 5);
        let mut fs = Fat32::mount(disk).unwrap();
        fs.device.sectors[0][48..50].copy_from_slice(&2u16.to_le_bytes());
        fs.device.sectors[0][50..52].copy_from_slice(&7u16.to_le_bytes());
        let report = fs.audit_boot_sector().unwrap();
        assert!(!report.fsinfo_sector_matches);
        assert!(!report.backup_sector_matches);
    }

    #[test]
    fn boot_sector_audit_accepts_matching_backup_without_writing() {
        let mut disk = fixture();
        disk.sectors[0][50..52].copy_from_slice(&6u16.to_le_bytes());
        let primary = disk.sectors[0];
        disk.sectors[6] = primary;
        let before = disk.sectors.clone();
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_boot_sector().unwrap();
        assert!(report.primary_signature_valid);
        assert!(report.primary_jump_valid);
        assert!(report.hidden_sector_count_matches);
        assert_eq!(report.backup_sector, Some(6));
        assert_eq!(report.backup_sector_in_reserved_area, Some(true));
        assert_eq!(report.backup_signature_valid, Some(true));
        assert_eq!(report.backup_jump_valid, Some(true));
        assert_eq!(report.backup_hidden_sector_count_matches, Some(true));
        assert_eq!(report.backup_bpb_matches, Some(true));
        assert_eq!(fs.device.sectors, before);
    }

    #[test]
    fn boot_sector_audit_reports_backup_bpb_mismatch_without_writing() {
        let mut disk = fixture();
        disk.sectors[0][50..52].copy_from_slice(&6u16.to_le_bytes());
        disk.sectors[6] = disk.sectors[0];
        disk.sectors[6][40] ^= 0x01;
        let before = disk.sectors.clone();
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_boot_sector().unwrap();
        assert_eq!(report.backup_signature_valid, Some(true));
        assert_eq!(report.backup_jump_valid, Some(true));
        assert_eq!(report.backup_hidden_sector_count_matches, Some(true));
        assert_eq!(report.backup_bpb_matches, Some(false));
        assert_eq!(fs.device.sectors, before);
    }

    #[test]
    fn boot_sector_audit_reports_backup_jump_and_hidden_sector_defects() {
        let mut disk = fixture();
        disk.sectors[0][50..52].copy_from_slice(&6u16.to_le_bytes());
        disk.sectors[6] = disk.sectors[0];
        disk.sectors[6][0] = 0x00;
        disk.sectors[6][28..32].copy_from_slice(&1u32.to_le_bytes());
        let before = disk.sectors.clone();
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_boot_sector().unwrap();
        assert_eq!(report.backup_signature_valid, Some(true));
        assert_eq!(report.backup_jump_valid, Some(false));
        assert_eq!(report.backup_hidden_sector_count_matches, Some(false));
        assert_eq!(report.backup_bpb_matches, Some(false));
        assert_eq!(fs.device.sectors, before);
    }

    #[test]
    fn boot_sector_audit_does_not_read_backup_outside_reserved_region() {
        let mut disk = fixture();
        disk.sectors[0][50..52].copy_from_slice(&40u16.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_boot_sector().unwrap();
        assert_eq!(report.backup_sector, Some(40));
        assert_eq!(report.backup_sector_in_reserved_area, Some(false));
        assert_eq!(report.backup_signature_valid, None);
        assert_eq!(report.backup_jump_valid, None);
        assert_eq!(report.backup_hidden_sector_count_matches, None);
        assert_eq!(report.backup_bpb_matches, None);
    }

    #[test]
    fn volume_audit_includes_boot_sector_report() {
        let mut disk = fixture();
        disk.sectors[0][50..52].copy_from_slice(&6u16.to_le_bytes());
        disk.sectors[6] = disk.sectors[0];
        let mut fs = Fat32::mount(disk).unwrap();
        let mut ownership = [0u8; 8_192];
        let report = fs.audit_volume(&mut ownership).unwrap();
        assert_eq!(report.boot_sector.backup_sector, Some(6));
        assert_eq!(report.boot_sector.backup_bpb_matches, Some(true));
    }

    #[test]
    fn directory_audit_accepts_one_well_formed_root_volume_label() {
        let fs = Fat32::mount(fixture()).unwrap();
        let root_sector = fs.cluster_sector(fs.geometry.root_cluster).unwrap() as usize;
        let mut disk = fs.into_device();
        disk.sectors[root_sector][..11].copy_from_slice(b"NEBULA     ");
        disk.sectors[root_sector][11] = ATTR_VOLUME_ID;
        disk.sectors[root_sector][20..22].fill(0);
        disk.sectors[root_sector][26..32].fill(0);
        let before = disk.sectors[root_sector];

        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_directory(fs.geometry.root_cluster).unwrap();
        assert_eq!(report.volume_labels, 1);
        assert_eq!(report.invalid_entries, 0);
        let disk = fs.into_device();
        assert_eq!(disk.sectors[root_sector], before);
    }

    #[test]
    fn directory_audit_rejects_duplicate_and_malformed_volume_labels() {
        let fs = Fat32::mount(fixture()).unwrap();
        let root_sector = fs.cluster_sector(fs.geometry.root_cluster).unwrap() as usize;
        let mut disk = fs.into_device();

        disk.sectors[root_sector][..11].copy_from_slice(b"BADLABEL   ");
        disk.sectors[root_sector][11] = ATTR_VOLUME_ID | 0x20;
        disk.sectors[root_sector][26..28].copy_from_slice(&3u16.to_le_bytes());
        disk.sectors[root_sector][28..32].copy_from_slice(&1u32.to_le_bytes());

        let second = 32;
        disk.sectors[root_sector][second..second + 11].copy_from_slice(b"SECOND     ");
        disk.sectors[root_sector][second + 11] = ATTR_VOLUME_ID;
        let before = disk.sectors[root_sector];

        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_directory(fs.geometry.root_cluster).unwrap();
        assert_eq!(report.volume_labels, 2);
        assert_eq!(report.invalid_entries, 2);
        let disk = fs.into_device();
        assert_eq!(disk.sectors[root_sector], before);
    }

    #[test]
    fn directory_audit_rejects_volume_labels_outside_the_root() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let folder = fs.mkdir("/Folder").unwrap();
        let folder_sector = fs.cluster_sector(folder.start).unwrap() as usize;
        let mut disk = fs.into_device();

        let slot = 64;
        disk.sectors[folder_sector][slot..slot + 11].copy_from_slice(b"NOTROOT    ");
        disk.sectors[folder_sector][slot + 11] = ATTR_VOLUME_ID;
        let before = disk.sectors[folder_sector];

        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_directory(folder.start).unwrap();
        assert_eq!(report.volume_labels, 1);
        assert_eq!(report.invalid_entries, 1);
        let disk = fs.into_device();
        assert_eq!(disk.sectors[folder_sector], before);
    }

    #[test]
    fn directory_audit_reports_lfn_records_before_a_volume_label() {
        let fs = Fat32::mount(fixture()).unwrap();
        let root_sector = fs.cluster_sector(fs.geometry.root_cluster).unwrap() as usize;
        let mut disk = fs.into_device();

        disk.sectors[root_sector][0] = 0x41;
        disk.sectors[root_sector][11] = ATTR_LONG_NAME;
        let second = 32;
        disk.sectors[root_sector][second..second + 11].copy_from_slice(b"NEBULA     ");
        disk.sectors[root_sector][second + 11] = ATTR_VOLUME_ID;
        let before = disk.sectors[root_sector];

        let mut fs = Fat32::mount(disk).unwrap();
        let report = fs.audit_directory(fs.geometry.root_cluster).unwrap();
        assert_eq!(report.volume_labels, 1);
        assert_eq!(report.malformed_long_name_sequences, 1);
        assert_eq!(report.invalid_entries, 0);
        let disk = fs.into_device();
        assert_eq!(disk.sectors[root_sector], before);
    }

    #[test]
    fn directory_tree_audit_accepts_valid_dot_and_dotdot_entries() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        fs.mkdir("/Folder").unwrap();
        let report = fs.audit_directory_tree(fs.geometry.root_cluster).unwrap();
        assert_eq!(report.directories_scanned, 2);
        assert_eq!(report.directories_with_invalid_dot_entries, 0);
        assert_eq!(report.directories_with_invalid_dotdot_entries, 0);
    }

    #[test]
    fn directory_tree_audit_reports_wrong_dotdot_parent_without_writing() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let folder = fs.mkdir("/Folder").unwrap();
        let sector_no = fs.cluster_sector(folder.start).unwrap();
        let mut sector = [0u8; SECTOR];
        fs.device.read(sector_no, &mut sector).unwrap();
        sector[32 + 26..32 + 28].copy_from_slice(&3u16.to_le_bytes());
        fs.device.write(sector_no, &sector).unwrap();
        let before = sector;
        let report = fs.audit_directory_tree(fs.geometry.root_cluster).unwrap();
        assert_eq!(report.directories_with_invalid_dot_entries, 0);
        assert_eq!(report.directories_with_invalid_dotdot_entries, 1);
        let mut after = [0u8; SECTOR];
        fs.device.read(sector_no, &mut after).unwrap();
        assert_eq!(after, before);
    }

    #[test]
    fn directory_tree_audit_rejects_noncanonical_dot_entry_metadata() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let folder = fs.mkdir("/Folder").unwrap();
        let sector_no = fs.cluster_sector(folder.start).unwrap();
        let mut sector = [0u8; SECTOR];
        fs.device.read(sector_no, &mut sector).unwrap();
        sector[11] = ATTR_DIRECTORY | 0x20;
        sector[32 + 28..32 + 32].copy_from_slice(&1u32.to_le_bytes());
        fs.device.write(sector_no, &sector).unwrap();
        let before = sector;
        let report = fs.audit_directory_tree(fs.geometry.root_cluster).unwrap();
        assert_eq!(report.directories_with_invalid_dot_entries, 1);
        assert_eq!(report.directories_with_invalid_dotdot_entries, 1);
        let mut after = [0u8; SECTOR];
        fs.device.read(sector_no, &mut after).unwrap();
        assert_eq!(after, before);
    }

    #[test]
    fn directory_audits_reject_nonzero_directory_size_without_writing() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let folder = fs.mkdir("/Folder").unwrap();
        fs.create("/Folder/INNER.TXT").unwrap();

        let entry_id = folder.entry as usize;
        let sector_index = entry_id / (SECTOR / 32);
        let offset = (entry_id % (SECTOR / 32)) * 32;
        let mut disk = fs.into_device();
        disk.sectors[sector_index][offset + 28..offset + 32].copy_from_slice(&1u32.to_le_bytes());
        let before = disk.sectors[sector_index];

        let mut fs = Fat32::mount(disk).unwrap();
        let directory_report = fs.audit_directory(fs.geometry.root_cluster).unwrap();
        assert_eq!(directory_report.invalid_entries, 1);

        let tree_report = fs.audit_directory_tree(fs.geometry.root_cluster).unwrap();
        assert_eq!(tree_report.directories_scanned, 1);
        assert_eq!(tree_report.invalid_directory_entries, 1);

        let required = (fs.geometry.cluster_count as usize).div_ceil(8);
        let mut ownership = std::vec![0u8; required];
        let ownership_report = fs
            .audit_cluster_ownership(fs.geometry.root_cluster, &mut ownership)
            .unwrap();
        assert_eq!(ownership_report.incomplete_entries, 1);
        assert_eq!(ownership_report.orphaned_allocated_clusters, None);

        let disk = fs.into_device();
        assert_eq!(disk.sectors[sector_index], before);
    }

    #[test]
    fn volume_audit_combines_existing_read_only_checks() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let required = (fs.geometry.cluster_count as usize).div_ceil(8);
        let mut ownership = std::vec![0u8; required];
        let report = fs.audit_volume(&mut ownership).unwrap();

        let mirror = report.fat_mirror.unwrap();
        assert_eq!(mirror.mismatched_sectors, 0);
        assert_eq!(report.fat_table.invalid_entries, 0);
        assert_eq!(
            report.fsinfo.actual_free_clusters,
            report.fat_table.free_clusters
        );
        assert_eq!(report.directory_tree.directories_scanned, 1);
        assert_eq!(report.directory_tree.files_scanned, 1);
        assert_eq!(report.cluster_ownership.repeated_cluster_references, 0);
        assert_eq!(
            report.cluster_ownership.orphaned_allocated_clusters,
            Some(0)
        );
    }

    #[test]
    fn volume_audit_reports_fat_mirror_divergence_without_repairing() {
        let mut disk = fixture();
        disk.sectors[544][100] ^= 0x40;
        let mut fs = Fat32::mount(disk).unwrap();
        let required = (fs.geometry.cluster_count as usize).div_ceil(8);
        let mut ownership = std::vec![0u8; required];
        let report = fs.audit_volume(&mut ownership).unwrap();
        assert_eq!(report.fat_mirror.unwrap().mismatched_sectors, 1);
        let disk = fs.into_device();
        assert_eq!(disk.sectors[544][100], 0x40);
    }

    #[test]
    fn mounts_fat32_through_bounded_partition_view() {
        let mut disk = partitioned_fixture();
        let start = 10usize;
        // Boot-code bytes can resemble an MBR partition entry. A valid FAT32
        // BPB must take precedence when mounting a partition-relative view.
        disk.sectors[start][450] = 0x0c;
        disk.sectors[start][454..458].copy_from_slice(&3u32.to_le_bytes());
        disk.sectors[start][458..462].copy_from_slice(&100u32.to_le_bytes());

        let table = crate::partition::PartitionTable::discover(&mut disk).unwrap();
        assert_eq!(table.len(), 1);
        let view = table.open(disk, 0).unwrap();
        let mut fs = Fat32::mount(view).unwrap();
        let audit = fs.audit_boot_sector().unwrap();
        assert!(audit.hidden_sector_count_matches);
        let node = fs.lookup("/HELLO.TXT").unwrap();
        let mut output = [0u8; 5];
        assert_eq!(fs.read(&node, 0, &mut output).unwrap(), 5);
        assert_eq!(&output, b"hello");
    }

    #[test]
    fn mounts_fat32_and_reads_root_file() {
        let mut disk = fixture();
        let mut probe = [0u8; SECTOR];
        disk.read(0, &mut probe).unwrap();
        let mut fs = Fat32::mount(disk).unwrap();
        let node = fs.lookup("/hello.txt").unwrap();
        let mut out = [0u8; 8];
        let count = fs.read(&node, 0, &mut out).unwrap();
        assert_eq!(&out[..count], b"hello");
    }

    #[test]
    fn shared_vfs_mount_detects_fat32_and_lists_files() {
        use crate::fs::vfs::O_RDONLY;
        let mut mounted = crate::fs::NebulaVfs::mount(fixture()).unwrap();
        let fd = mounted.open(9, "/", O_RDONLY).unwrap();
        let entry = mounted.read_dir(9, fd).unwrap().unwrap();
        assert_eq!(entry.name(), b"HELLO.TXT");
        assert_eq!(entry.node.size, 5);
        assert!(mounted.read_dir(9, fd).unwrap().is_none());
        mounted.close(9, fd).unwrap();
    }

    #[test]
    fn rejects_non_fat32_and_never_formats_media() {
        let mut disk = fixture();
        disk.sectors[0][11] = 1;
        assert!(Fat32::mount(disk).is_err());
    }

    #[test]
    fn creates_files_and_grows_chains_across_cluster_boundaries() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let mut node = fs.create("/BIG.BIN").unwrap();
        let payload = [0x5au8; 700];
        assert_eq!(fs.write(&mut node, 0, &payload).unwrap(), payload.len());
        assert_eq!(node.size, 700);
        assert_ne!(node.start, 0);
        let disk = fs.into_device();
        let mut mounted = Fat32::mount(disk).unwrap();
        let node = mounted.lookup("/big.bin").unwrap();
        let mut output = [0u8; 700];
        assert_eq!(mounted.read(&node, 0, &mut output).unwrap(), 700);
        assert_eq!(output, payload);

        let disk = mounted.into_device();
        let mut probe = [0u8; SECTOR];
        let first_fat_sector = 32u64;
        let second_fat_sector = 544u64;
        let mut first = [0u8; SECTOR];
        let mut second = [0u8; SECTOR];
        let mut disk = disk;
        disk.read(first_fat_sector, &mut first).unwrap();
        disk.read(second_fat_sector, &mut second).unwrap();
        assert_eq!(&first[16..20], &second[16..20]);
        assert_eq!(&first[20..24], &second[20..24]);
        disk.read(0, &mut probe).unwrap();
    }

    #[test]
    fn resolves_existing_subdirectories_and_creates_nested_files() {
        let mut disk = fixture();
        let data_start = 32 + 2 * 512;
        let root = &mut disk.sectors[data_start];
        root[32..43].copy_from_slice(b"SUBDIR     ");
        root[43] = ATTR_DIRECTORY;
        root[32 + 26..32 + 28].copy_from_slice(&4u16.to_le_bytes());
        let first_fat = &mut disk.sectors[32];
        first_fat[16..20].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
        let second_fat = &mut disk.sectors[544];
        second_fat[16..20].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());

        let mut fs = Fat32::mount(disk).unwrap();
        let directory = fs.lookup("/subdir").unwrap();
        assert!(directory.is_dir);
        let mut file = fs.create("/SUBDIR/INNER.TXT").unwrap();
        assert_eq!(fs.write(&mut file, 0, b"nested data").unwrap(), 11);
        let nested = fs.lookup("/subdir/inner.txt").unwrap();
        let mut output = [0u8; 16];
        let count = fs.read(&nested, 0, &mut output).unwrap();
        assert_eq!(&output[..count], b"nested data");

        let mut cursor = 0;
        let entry = fs.next_entry(&directory, &mut cursor).unwrap().unwrap();
        assert_eq!(entry.name(), b"INNER.TXT");
        assert!(fs.next_entry(&directory, &mut cursor).unwrap().is_none());
    }

    #[test]
    fn extends_a_full_directory_cluster_and_links_both_fat_copies() {
        let mut disk = fixture();
        let data_start = 32 + 2 * 512;
        for slot in 1..16usize {
            let start = slot * 32;
            disk.sectors[data_start][start..start + 11].copy_from_slice(b"FILLER     ");
            disk.sectors[data_start][start + 11] = 0x20;
            disk.sectors[data_start][start..start + 8]
                .copy_from_slice(format!("F{slot:07}").as_bytes());
        }
        let mut fs = Fat32::mount(disk).unwrap();
        let node = fs.create("/AFTER.BIN").unwrap();
        assert_eq!(node.entry / 16, (data_start + 2) as u64);
        let mut mounted_disk = fs.into_device();
        let mut fat_a = [0u8; SECTOR];
        let mut fat_b = [0u8; SECTOR];
        mounted_disk.read(32, &mut fat_a).unwrap();
        mounted_disk.read(544, &mut fat_b).unwrap();
        assert_eq!(&fat_a[8..12], &4u32.to_le_bytes());
        assert_eq!(&fat_b[8..12], &4u32.to_le_bytes());
    }

    #[test]
    fn truncates_file_and_releases_every_fat_copy() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let mut node = fs.lookup("/HELLO.TXT").unwrap();
        fs.truncate(&mut node).unwrap();
        assert_eq!(node.start, 0);
        assert_eq!(node.size, 0);
        let disk = fs.into_device();
        let mut mounted = Fat32::mount(disk).unwrap();
        let node = mounted.lookup("/HELLO.TXT").unwrap();
        assert_eq!(node.size, 0);
        let mut output = [0u8; 8];
        assert_eq!(mounted.read(&node, 0, &mut output).unwrap(), 0);
        let mut disk = mounted.into_device();
        let mut first = [0u8; SECTOR];
        let mut second = [0u8; SECTOR];
        disk.read(32, &mut first).unwrap();
        disk.read(544, &mut second).unwrap();
        assert_eq!(&first[12..16], &[0; 4]);
        assert_eq!(&second[12..16], &[0; 4]);
    }

    #[test]
    fn rejects_sparse_writes_and_oversized_growth_without_allocating() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let mut node = fs.create("/EMPTY.BIN").unwrap();
        assert_eq!(
            fs.write(&mut node, 1, b"x"),
            Err(KernelError::InvalidArgument)
        );
        node.size = u32::MAX - 1;
        assert_eq!(
            fs.write(&mut node, u32::MAX - 1, b"x"),
            Err(KernelError::NoSpace)
        );
        let mut disk = fs.into_device();
        let mut first = [0u8; SECTOR];
        let mut second = [0u8; SECTOR];
        disk.read(32, &mut first).unwrap();
        disk.read(544, &mut second).unwrap();
        assert_eq!(&first[16..20], &[0; 4]);
        assert_eq!(&second[16..20], &[0; 4]);
    }

    #[test]
    fn rejects_cyclic_file_chains_before_following_repeated_clusters() {
        let mut disk = fixture();
        let first_fat = &mut disk.sectors[32];
        first_fat[12..16].copy_from_slice(&3u32.to_le_bytes());
        let second_fat = &mut disk.sectors[544];
        second_fat[12..16].copy_from_slice(&3u32.to_le_bytes());
        let mut fs = Fat32::mount(disk).unwrap();
        let mut node = fs.lookup("/HELLO.TXT").unwrap();
        node.size = 700;
        let mut output = [0u8; 700];
        assert_eq!(fs.read(&node, 0, &mut output), Err(KernelError::Corrupt));
    }

    #[test]
    fn rejects_non_mirrored_active_fat_mode() {
        let mut disk = fixture();
        disk.sectors[0][40..42].copy_from_slice(&0x0080u16.to_le_bytes());
        assert_eq!(Fat32::mount(disk).err(), Some(KernelError::BadFormat));
    }

    #[test]
    fn rejects_duplicate_names_and_read_only_file_mutation() {
        let mut disk = fixture();
        let data_start = 32 + 2 * 512;
        disk.sectors[data_start][11] |= ATTR_READ_ONLY;
        let mut fs = Fat32::mount(disk).unwrap();
        assert_eq!(fs.create("/HELLO.TXT"), Err(KernelError::AlreadyExists));
        // Multiple dots are valid in a VFAT long name; use a forbidden FAT
        // character to verify invalid path components are still rejected.
        assert_eq!(
            fs.create("/BAD:NAME.TXT"),
            Err(KernelError::InvalidArgument)
        );
        let mut node = fs.lookup("/hello.txt").unwrap();
        assert_eq!(
            fs.write(&mut node, 0, b"blocked"),
            Err(KernelError::PermissionDenied)
        );
    }

    #[test]
    fn renames_vfat_long_file_names_and_releases_old_slots() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let mut node = fs.create("/Old report name.txt").unwrap();
        fs.write(&mut node, 0, b"rename payload").unwrap();
        fs.rename("/Old report name.txt", "/New report name.txt")
            .unwrap();
        assert_eq!(
            fs.lookup("/Old report name.txt"),
            Err(KernelError::NotFound)
        );
        let renamed = fs.lookup("/New report name.txt").unwrap();
        let mut output = [0u8; 20];
        let count = fs.read(&renamed, 0, &mut output).unwrap();
        assert_eq!(&output[..count], b"rename payload");
        let mut cursor = 0;
        let root = Node {
            start: fs.geometry.root_cluster,
            size: 0,
            is_dir: true,
            entry: 0,
        };
        let mut names = 0;
        while let Some(entry) = fs.next_entry(&root, &mut cursor).unwrap() {
            if entry.name() == b"New report name.txt" {
                names += 1;
            }
            assert_ne!(entry.name(), b"Old report name.txt");
        }
        assert_eq!(names, 1);
    }

    #[test]
    fn moves_vfat_long_files_between_directories_without_copying_data() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        fs.mkdir("/Archive").unwrap();
        let mut node = fs.create("/Annual report.txt").unwrap();
        fs.write(&mut node, 0, b"move payload").unwrap();
        fs.rename("/Annual report.txt", "/Archive/Moved report.txt")
            .unwrap();
        assert_eq!(fs.lookup("/Annual report.txt"), Err(KernelError::NotFound));
        let moved = fs.lookup("/Archive/Moved report.txt").unwrap();
        let mut output = [0u8; 16];
        let count = fs.read(&moved, 0, &mut output).unwrap();
        assert_eq!(&output[..count], b"move payload");
    }

    #[test]
    fn rename_rejects_existing_targets_and_cross_directory_directory_moves() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        fs.create("/Source report.txt").unwrap();
        fs.create("/Target report.txt").unwrap();
        assert_eq!(
            fs.rename("/Source report.txt", "/Target report.txt"),
            Err(KernelError::AlreadyExists)
        );
        fs.mkdir("/Folder long name").unwrap();
        fs.mkdir("/Other folder").unwrap();
        assert_eq!(
            fs.rename("/Folder long name", "/Other folder/Folder moved"),
            Err(KernelError::Unsupported)
        );
    }

    #[test]
    fn existing_file_write_can_extend_the_file_within_its_cluster() {
        let mut fs = Fat32::mount(fixture()).unwrap();
        let mut node = fs.lookup("/HELLO.TXT").unwrap();
        assert_eq!(fs.write(&mut node, 0, b"HELLO").unwrap(), 5);
        assert_eq!(fs.write(&mut node, 0, b"toolong").unwrap(), 7);
        assert_eq!(node.size, 7);
    }

    #[test]
    fn power_cut_during_rename_preserves_both_names_until_source_retirement() {
        let crash = CrashDisk {
            inner: fixture(),
            writes_before_loss: 1,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(crash).unwrap();
        assert_eq!(fs.rename("/HELLO.TXT", "/GREET.TXT"), Err(KernelError::Io));

        let disk = fs.into_device().inner;
        let mut remounted = Fat32::mount(disk).unwrap();
        // Rename publishes the destination before retiring the source. A cut
        // between those writes may leave two directory links to one chain.
        let source = remounted.lookup("/HELLO.TXT").unwrap();
        let destination = remounted.lookup("/GREET.TXT").unwrap();
        assert_eq!(source.start, destination.start);
        assert_eq!(source.size, 5);
        assert_eq!(destination.size, 5);
    }

    #[test]
    fn power_cut_during_unlink_detaches_name_before_releasing_clusters() {
        let crash = CrashDisk {
            inner: fixture(),
            writes_before_loss: 1,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(crash).unwrap();
        assert_eq!(fs.unlink("/HELLO.TXT"), Err(KernelError::Io));

        let disk = fs.into_device().inner;
        let mut remounted = Fat32::mount(disk).unwrap();
        assert_eq!(remounted.lookup("/HELLO.TXT"), Err(KernelError::NotFound));
        // The primary FAT still owns the old cluster: interruption leaks space
        // rather than leaving a visible file that points to a freed cluster.
        assert_eq!(remounted.fat_entry(3).unwrap(), 0x0fff_ffff);
    }

    #[test]
    fn power_cut_during_truncate_leaves_detached_chain_allocated() {
        let crash = CrashDisk {
            inner: fixture(),
            writes_before_loss: 1,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(crash).unwrap();
        let mut node = fs.lookup("/HELLO.TXT").unwrap();
        assert_eq!(fs.truncate(&mut node), Err(KernelError::Io));

        let disk = fs.into_device().inner;
        let mut remounted = Fat32::mount(disk).unwrap();
        let empty = remounted.lookup("/HELLO.TXT").unwrap();
        assert_eq!(empty.start, 0);
        assert_eq!(empty.size, 0);
        assert_eq!(remounted.fat_entry(3).unwrap(), 0x0fff_ffff);
    }

    #[test]
    fn power_cut_during_directory_creation_leaves_no_published_partial_directory() {
        let crash = CrashDisk {
            inner: fixture(),
            // Two mirrored FAT writes and the initialized directory cluster
            // reach the device; publishing the parent entry is interrupted.
            writes_before_loss: 3,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(crash).unwrap();
        assert_eq!(fs.mkdir("/CUT"), Err(KernelError::Io));

        let disk = fs.into_device().inner;
        let mut remounted = Fat32::mount(disk).unwrap();
        assert_eq!(remounted.lookup("/CUT"), Err(KernelError::NotFound));
        // The allocation is an orphan, but no namespace entry exposes it.
        assert_eq!(remounted.fat_entry(4).unwrap(), 0x0fff_ffff);
    }

    #[test]
    fn power_cut_during_file_growth_keeps_old_length_and_prefix_readable() {
        let crash = CrashDisk {
            inner: fixture(),
            // Allocate and link the second cluster in both FATs, then write the
            // first data sector. The next data-sector write is cut off.
            writes_before_loss: 5,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(crash).unwrap();
        let mut node = fs.lookup("/HELLO.TXT").unwrap();
        let payload = [0x5au8; 695];
        assert_eq!(fs.write(&mut node, 5, &payload), Err(KernelError::Io));

        let disk = fs.into_device().inner;
        let mut remounted = Fat32::mount(disk).unwrap();
        let file = remounted.lookup("/HELLO.TXT").unwrap();
        assert_eq!(file.size, 5);
        let mut prefix = [0u8; 5];
        assert_eq!(remounted.read(&file, 0, &mut prefix).unwrap(), 5);
        assert_eq!(&prefix, b"hello");
        // The extra linked cluster is retained beyond EOF. It is not reclaimed
        // automatically because recovery cannot infer the intended write.
        assert_eq!(remounted.fat_entry(3).unwrap(), 4);
        assert_eq!(remounted.fat_entry(4).unwrap(), 0x0fff_ffff);
    }

    #[test]
    fn file_growth_survives_every_sector_write_cut_point() {
        // First run without a cut to discover the exact number of successful
        // sector writes in this operation. The fixture and payload are then
        // replayed from clean media for every possible cut boundary.
        let baseline = CrashDisk {
            inner: fixture(),
            writes_before_loss: usize::MAX,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(baseline).unwrap();
        let mut node = fs.lookup("/HELLO.TXT").unwrap();
        let payload = [0x5au8; 695];
        assert_eq!(fs.write(&mut node, 5, &payload), Ok(payload.len()));
        let total_writes = fs.into_device().writes_completed;
        assert!(total_writes > 0, "growth must issue sector writes");

        for cut_after in 0..=total_writes {
            let crash = CrashDisk {
                inner: fixture(),
                writes_before_loss: cut_after,
                power_lost: false,
                writes_completed: 0,
            };
            let mut fs = Fat32::mount(crash).unwrap();
            let mut node = fs.lookup("/HELLO.TXT").unwrap();
            let result = fs.write(&mut node, 5, &payload);
            let disk = fs.into_device().inner;

            let mut recovered = Fat32::mount(disk)
                .unwrap_or_else(|_| panic!("remount failed after cut at write {cut_after}"));
            let file = recovered
                .lookup("/HELLO.TXT")
                .unwrap_or_else(|_| panic!("file missing after cut at write {cut_after}"));
            let mut prefix = [0u8; 5];
            assert_eq!(recovered.read(&file, 0, &mut prefix).unwrap(), 5);
            assert_eq!(&prefix, b"hello");

            if cut_after < total_writes {
                assert_eq!(result, Err(KernelError::Io), "cut at write {cut_after}");
                assert_eq!(file.size, 5, "partial growth published at cut {cut_after}");
            } else {
                assert_eq!(result, Ok(payload.len()));
                assert_eq!(file.size, 700);
                let mut grown = [0u8; 695];
                assert_eq!(recovered.read(&file, 5, &mut grown).unwrap(), grown.len());
                assert!(grown.iter().all(|byte| *byte == 0x5a));
            }
        }
    }

    #[test]
    fn rename_survives_every_sector_write_cut_point() {
        let baseline = CrashDisk {
            inner: fixture(),
            writes_before_loss: usize::MAX,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(baseline).unwrap();
        fs.rename("/HELLO.TXT", "/GREET.TXT").unwrap();
        let total_writes = fs.into_device().writes_completed;
        assert!(total_writes > 0);

        for cut_after in 0..=total_writes {
            let crash = CrashDisk {
                inner: fixture(),
                writes_before_loss: cut_after,
                power_lost: false,
                writes_completed: 0,
            };
            let mut fs = Fat32::mount(crash).unwrap();
            let result = fs.rename("/HELLO.TXT", "/GREET.TXT");
            let disk = fs.into_device().inner;
            let mut recovered = Fat32::mount(disk)
                .unwrap_or_else(|_| panic!("rename remount failed at write {cut_after}"));
            let source = recovered.lookup("/HELLO.TXT");
            let destination = recovered.lookup("/GREET.TXT");

            if cut_after < total_writes {
                assert_eq!(result, Err(KernelError::Io), "cut at write {cut_after}");
            } else {
                assert_eq!(result, Ok(()));
            }
            assert!(
                source.is_ok() || destination.is_ok(),
                "both names lost at cut {cut_after}"
            );
            for node in [&source, &destination]
                .into_iter()
                .filter_map(|entry| entry.as_ref().ok())
            {
                assert_eq!(node.start, 3);
                assert_eq!(node.size, 5);
                let mut prefix = [0u8; 5];
                assert_eq!(recovered.read(node, 0, &mut prefix).unwrap(), 5);
                assert_eq!(&prefix, b"hello");
            }
            if cut_after == total_writes {
                assert!(source.is_err());
                assert!(destination.is_ok());
            }
        }
    }

    #[test]
    fn unlink_survives_every_sector_write_cut_point() {
        let baseline = CrashDisk {
            inner: fixture(),
            writes_before_loss: usize::MAX,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(baseline).unwrap();
        fs.unlink("/HELLO.TXT").unwrap();
        let total_writes = fs.into_device().writes_completed;
        assert!(total_writes > 0);

        for cut_after in 0..=total_writes {
            let crash = CrashDisk {
                inner: fixture(),
                writes_before_loss: cut_after,
                power_lost: false,
                writes_completed: 0,
            };
            let mut fs = Fat32::mount(crash).unwrap();
            let result = fs.unlink("/HELLO.TXT");
            let disk = fs.into_device().inner;
            let mut recovered = Fat32::mount(disk)
                .unwrap_or_else(|_| panic!("unlink remount failed at write {cut_after}"));
            if cut_after == 0 {
                let original = recovered.lookup("/HELLO.TXT").unwrap();
                assert_eq!(original.start, 3);
                assert_eq!(original.size, 5);
            } else {
                assert_eq!(recovered.lookup("/HELLO.TXT"), Err(KernelError::NotFound));
            }
            if cut_after < total_writes {
                assert_eq!(result, Err(KernelError::Io), "cut at write {cut_after}");
            } else {
                assert_eq!(result, Ok(()));
            }
        }
    }

    #[test]
    fn truncate_survives_every_sector_write_cut_point() {
        let baseline = CrashDisk {
            inner: fixture(),
            writes_before_loss: usize::MAX,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(baseline).unwrap();
        let mut node = fs.lookup("/HELLO.TXT").unwrap();
        fs.truncate(&mut node).unwrap();
        let total_writes = fs.into_device().writes_completed;
        assert!(total_writes > 0);

        for cut_after in 0..=total_writes {
            let crash = CrashDisk {
                inner: fixture(),
                writes_before_loss: cut_after,
                power_lost: false,
                writes_completed: 0,
            };
            let mut fs = Fat32::mount(crash).unwrap();
            let mut node = fs.lookup("/HELLO.TXT").unwrap();
            let result = fs.truncate(&mut node);
            let disk = fs.into_device().inner;
            let mut recovered = Fat32::mount(disk)
                .unwrap_or_else(|_| panic!("truncate remount failed at write {cut_after}"));
            let recovered_file = recovered.lookup("/HELLO.TXT").unwrap();
            if cut_after == 0 {
                assert_eq!(recovered_file.start, 3);
                assert_eq!(recovered_file.size, 5);
            } else {
                assert_eq!(
                    recovered_file.start, 0,
                    "cluster still visible at cut {cut_after}"
                );
                assert_eq!(
                    recovered_file.size, 0,
                    "old length visible at cut {cut_after}"
                );
            }
            if cut_after < total_writes {
                assert_eq!(result, Err(KernelError::Io), "cut at write {cut_after}");
            } else {
                assert_eq!(result, Ok(()));
                assert_eq!(recovered.fat_entry(3).unwrap(), 0);
            }
        }
    }

    #[test]
    fn directory_creation_survives_every_sector_write_cut_point() {
        let baseline = CrashDisk {
            inner: fixture(),
            writes_before_loss: usize::MAX,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(baseline).unwrap();
        fs.mkdir("/CUT").unwrap();
        let total_writes = fs.into_device().writes_completed;
        assert!(total_writes > 0);

        for cut_after in 0..=total_writes {
            let crash = CrashDisk {
                inner: fixture(),
                writes_before_loss: cut_after,
                power_lost: false,
                writes_completed: 0,
            };
            let mut fs = Fat32::mount(crash).unwrap();
            let result = fs.mkdir("/CUT");
            let disk = fs.into_device().inner;
            let mut recovered = Fat32::mount(disk)
                .unwrap_or_else(|_| panic!("mkdir remount failed at write {cut_after}"));
            let directory = recovered.lookup("/CUT");
            if cut_after < total_writes {
                assert_eq!(result, Err(KernelError::Io), "cut at write {cut_after}");
            } else {
                assert!(result.is_ok());
                assert!(directory.is_ok());
            }
            if let Ok(directory) = directory {
                assert!(directory.is_dir);
                // next_entry intentionally filters the special "." and ".."
                // records from callers. Inspect the on-disk directory slots
                // directly so this recovery check verifies the actual metadata.
                let base = recovered.cluster_sector(directory.start).unwrap();
                let mut sector = [0u8; SECTOR];
                recovered.device.read(base, &mut sector).unwrap();
                assert_eq!(
                    &sector[..11],
                    b".          ",
                    "missing dot entry at cut {cut_after}"
                );
                assert_eq!(
                    &sector[32..43],
                    b"..         ",
                    "missing dot-dot entry at cut {cut_after}"
                );
                assert_eq!(
                    sector[11], ATTR_DIRECTORY,
                    "dot entry is not a directory at cut {cut_after}"
                );
                assert_eq!(
                    sector[43], ATTR_DIRECTORY,
                    "dot-dot entry is not a directory at cut {cut_after}"
                );
            }
        }
    }

    #[test]
    fn flush_failure_is_reported_without_claiming_durability() {
        struct FlushFailureDisk(MemDisk);
        impl BlockDevice for FlushFailureDisk {
            fn sector_count(&self) -> u64 {
                self.0.sector_count()
            }
            fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
                self.0.read(sector, out)
            }
            fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
                self.0.write(sector, data)
            }
            fn flush(&mut self) -> Result<()> {
                Err(KernelError::Io)
            }
        }

        let mut fs = Fat32::mount(FlushFailureDisk(fixture())).unwrap();
        assert_eq!(fs.sync(), Err(KernelError::Io));
    }

    #[test]
    fn vfat_cross_directory_move_survives_every_sector_write_cut_point() {
        const SOURCE: &str = "/Yearly report.txt";
        const DESTINATION: &str = "/Archive/Archived report.txt";
        const PAYLOAD: &[u8] = b"vfat move recovery payload";

        let prepare = |fs: &mut Fat32<MemDisk>| {
            fs.mkdir("/Archive").unwrap();
            let mut file = fs.create(SOURCE).unwrap();
            fs.write(&mut file, 0, PAYLOAD).unwrap();
        };

        let baseline = CrashDisk {
            inner: {
                let mut disk = fixture();
                // Setup is completed before measuring the move's own writes.
                let mut fs = Fat32::mount(disk).unwrap();
                prepare(&mut fs);
                disk = fs.into_device();
                disk
            },
            writes_before_loss: usize::MAX,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(baseline).unwrap();
        fs.rename(SOURCE, DESTINATION).unwrap();
        let total_writes = fs.into_device().writes_completed;
        assert!(total_writes > 0, "VFAT move must issue sector writes");

        for cut_after in 0..=total_writes {
            let mut setup = Fat32::mount(fixture()).unwrap();
            prepare(&mut setup);
            let disk = setup.into_device();
            let crash = CrashDisk {
                inner: disk,
                writes_before_loss: cut_after,
                power_lost: false,
                writes_completed: 0,
            };
            let mut fs = Fat32::mount(crash).unwrap();
            let result = fs.rename(SOURCE, DESTINATION);
            let disk = fs.into_device().inner;
            let mut recovered = Fat32::mount(disk)
                .unwrap_or_else(|_| panic!("VFAT move remount failed at write {cut_after}"));
            let source = recovered.lookup(SOURCE);
            let destination = recovered.lookup(DESTINATION);

            if cut_after < total_writes {
                assert_eq!(result, Err(KernelError::Io), "cut at write {cut_after}");
            } else {
                assert_eq!(result, Ok(()));
            }
            assert!(
                source.is_ok() || destination.is_ok(),
                "both VFAT names lost at cut {cut_after}"
            );

            for node in [&source, &destination]
                .into_iter()
                .filter_map(|entry| entry.as_ref().ok())
            {
                assert!(!node.is_dir);
                assert_eq!(node.size, PAYLOAD.len() as u32);
                let mut bytes = [0u8; 32];
                let count = recovered.read(node, 0, &mut bytes).unwrap();
                assert_eq!(&bytes[..count], PAYLOAD);
            }

            if cut_after == 0 {
                assert!(source.is_ok());
                assert!(destination.is_err());
            }
            if cut_after == total_writes {
                assert!(source.is_err());
                assert!(destination.is_ok());
            }
        }
    }

    #[test]
    fn directory_chain_expansion_survives_every_sector_write_cut_point() {
        const PATH: &str = "/Expansion test.txt";

        let prepare = || {
            let fs = Fat32::mount(fixture()).unwrap();
            let root_sector = fs.cluster_sector(fs.geometry.root_cluster).unwrap() as usize;
            let mut disk = fs.into_device();
            // Occupy every slot in the root cluster so creation must allocate
            // and link another directory cluster before publishing the LFN.
            for slot in 1..16usize {
                let mut raw = [0u8; 32];
                raw[..8].copy_from_slice(b"FILL0001");
                raw[4] = b'0' + (slot / 10) as u8;
                raw[5] = b'0' + (slot % 10) as u8;
                raw[8..11].copy_from_slice(b"TXT");
                raw[11] = 0x20;
                let start = slot * 32;
                disk.sectors[root_sector][start..start + 32].copy_from_slice(&raw);
            }
            disk
        };

        let baseline = CrashDisk {
            inner: prepare(),
            writes_before_loss: usize::MAX,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(baseline).unwrap();
        fs.create(PATH).unwrap();
        let total_writes = fs.into_device().writes_completed;
        assert!(
            total_writes >= 6,
            "expansion must allocate, link and publish"
        );

        for cut_after in 0..=total_writes {
            let crash = CrashDisk {
                inner: prepare(),
                writes_before_loss: cut_after,
                power_lost: false,
                writes_completed: 0,
            };
            let mut fs = Fat32::mount(crash).unwrap();
            let result = fs.create(PATH);
            let disk = fs.into_device().inner;
            let mut recovered = Fat32::mount(disk)
                .unwrap_or_else(|_| panic!("directory remount failed at write {cut_after}"));

            assert!(
                recovered.lookup("/HELLO.TXT").is_ok(),
                "pre-existing root entry lost at cut {cut_after}"
            );
            let created = recovered.lookup(PATH);
            if cut_after < total_writes {
                assert_eq!(result, Err(KernelError::Io), "cut at write {cut_after}");
            } else {
                assert!(result.is_ok(), "uncut expansion must complete");
                assert!(created.is_ok(), "new entry missing after full operation");
            }

            if let Ok(node) = created {
                assert!(!node.is_dir);
                assert_eq!(node.size, 0);
            }
            if cut_after == 0 {
                assert!(created.is_err());
            }
            if cut_after == total_writes {
                assert!(created.is_ok());
            }
        }
    }

    #[test]
    fn fsinfo_write_cut_points_never_reuse_a_cluster_marked_allocated_in_primary_fat() {
        let prepare = || {
            let mut disk = fixture();
            enable_fsinfo(&mut disk, 65_523, 5);
            disk
        };

        let baseline = CrashDisk {
            inner: prepare(),
            writes_before_loss: usize::MAX,
            power_lost: false,
            writes_completed: 0,
        };
        let mut fs = Fat32::mount(baseline).unwrap();
        assert_eq!(fs.allocate_cluster().unwrap(), 5);
        let total_writes = fs.into_device().writes_completed;
        assert_eq!(total_writes, 4, "zero, two FAT copies, then FSInfo");

        for cut_after in 0..=total_writes {
            let crash = CrashDisk {
                inner: prepare(),
                writes_before_loss: cut_after,
                power_lost: false,
                writes_completed: 0,
            };
            let mut fs = Fat32::mount(crash).unwrap();
            let result = fs.allocate_cluster();
            let disk = fs.into_device().inner;
            let mut recovered = Fat32::mount(disk)
                .unwrap_or_else(|_| panic!("FSInfo remount failed at write {cut_after}"));
            let primary_allocated = recovered.fat_entry(5).unwrap() != 0;

            if cut_after < 3 {
                assert_eq!(result, Err(KernelError::Io), "cut at write {cut_after}");
            } else {
                assert_eq!(result, Ok(5), "allocation result at write {cut_after}");
            }

            let audit = recovered.audit_fsinfo().unwrap();
            if cut_after == 2 || cut_after == 3 {
                assert!(primary_allocated);
                assert_eq!(audit.free_count_matches, Some(false));
                assert_eq!(audit.next_free_is_free, Some(false));
            } else {
                assert_eq!(audit.free_count_matches, Some(true));
                assert_eq!(audit.next_free_is_free, Some(true));
            }

            // FSInfo is only a hint. Even when its next-free value is stale,
            // allocation must consult the primary FAT and skip allocated clusters.
            let next = recovered.allocate_cluster().unwrap();
            assert_eq!(next, if primary_allocated { 6 } else { 5 });
        }
    }
}
