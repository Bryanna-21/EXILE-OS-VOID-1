//! NebulaFS v1: bounded, sector-backed root directory for early userspace.
//!
//! The format is deliberately small and allocation-free: 32 root entries, 24-byte
//! names, and four 512-byte data sectors per file. Metadata is checksummed and every
//! sector address is derived from a validated slot, never from on-disk pointers.
use core::convert::TryInto;

pub const SECTOR_SIZE: usize = 512;
pub const MAX_FILES: usize = 32;
pub const NAME_BYTES: usize = 24;
pub const MAX_FILE_BYTES: usize = SECTOR_SIZE * 4;
const SUPER_SECTOR: u64 = 0;
const INODE_START: u64 = 1;
const INODE_SECTORS: u64 = 4;
const DATA_START: u64 = INODE_START + INODE_SECTORS;
const MAGIC: &[u8; 8] = b"NEBFS001";
const VERSION: u32 = 1;
const RECORD_BYTES: usize = 64;
const RECORDS_PER_SECTOR: usize = SECTOR_SIZE / RECORD_BYTES;
const USED: u8 = 1;

pub trait BlockDevice {
    type Error;
    fn sector_count(&self) -> u64;
    fn read_sector(&mut self, sector: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error>;
    fn write_sector(&mut self, sector: u64, data: &[u8; SECTOR_SIZE]) -> Result<(), Self::Error>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsError<E> {
    Device(E),
    NotFormatted,
    UnsupportedVersion,
    CorruptMetadata,
    NoSpace,
    InvalidName,
    NotFound,
    AlreadyExists,
    FileTooLarge,
    BufferTooSmall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: [u8; NAME_BYTES],
    pub size: u32,
}

pub struct NebulaFs<D> {
    device: D,
}

impl<D: BlockDevice> NebulaFs<D> {
    pub fn format(mut device: D) -> Result<Self, FsError<D::Error>> {
        if device.sector_count() < DATA_START + (MAX_FILES as u64 * 4) {
            return Err(FsError::NoSpace);
        }
        let mut superblock = [0u8; SECTOR_SIZE];
        superblock[..8].copy_from_slice(MAGIC);
        superblock[8..12].copy_from_slice(&VERSION.to_le_bytes());
        superblock[12..16].copy_from_slice(&(MAX_FILES as u32).to_le_bytes());
        superblock[16..24].copy_from_slice(&device.sector_count().to_le_bytes());
        let sum = checksum(&superblock[..24]);
        superblock[24..28].copy_from_slice(&sum.to_le_bytes());
        device
            .write_sector(SUPER_SECTOR, &superblock)
            .map_err(FsError::Device)?;
        let empty = [0u8; SECTOR_SIZE];
        for s in INODE_START..DATA_START {
            device.write_sector(s, &empty).map_err(FsError::Device)?;
        }
        Ok(Self { device })
    }

    pub fn mount(mut device: D) -> Result<Self, FsError<D::Error>> {
        let mut sb = [0u8; SECTOR_SIZE];
        device
            .read_sector(SUPER_SECTOR, &mut sb)
            .map_err(FsError::Device)?;
        if &sb[..8] != MAGIC {
            return Err(FsError::NotFormatted);
        }
        if u32::from_le_bytes(sb[8..12].try_into().unwrap()) != VERSION {
            return Err(FsError::UnsupportedVersion);
        }
        let count = u32::from_le_bytes(sb[12..16].try_into().unwrap()) as usize;
        let recorded_sectors = u64::from_le_bytes(sb[16..24].try_into().unwrap());
        let expected = u32::from_le_bytes(sb[24..28].try_into().unwrap());
        if count != MAX_FILES
            || expected != checksum(&sb[..24])
            || recorded_sectors != device.sector_count()
            || recorded_sectors < DATA_START + (MAX_FILES as u64 * 4)
        {
            return Err(FsError::CorruptMetadata);
        }
        let mut fs = Self { device };
        for slot in 0..MAX_FILES {
            let _ = fs.read_record(slot)?;
        }
        Ok(fs)
    }

    pub fn into_device(self) -> D {
        self.device
    }

    pub fn create(&mut self, name: &[u8]) -> Result<(), FsError<D::Error>> {
        validate_name(name)?;
        if self.find_slot(name)?.is_some() {
            return Err(FsError::AlreadyExists);
        }
        let mut free = None;
        for i in 0..MAX_FILES {
            if self.read_record(i)?[0] == 0 {
                free = Some(i);
                break;
            }
        }
        let slot = free.ok_or(FsError::NoSpace)?;
        let mut r = [0u8; RECORD_BYTES];
        r[0] = USED;
        r[4..4 + name.len()].copy_from_slice(name);
        self.write_file_data(slot, &[0u8; MAX_FILE_BYTES])?;
        self.write_record(slot, &r)
    }

    pub fn write_file(
        &mut self,
        name: &[u8],
        offset: usize,
        data: &[u8],
    ) -> Result<usize, FsError<D::Error>> {
        validate_name(name)?;
        let slot = self.find_slot(name)?.ok_or(FsError::NotFound)?;
        let end = offset
            .checked_add(data.len())
            .ok_or(FsError::FileTooLarge)?;
        if end > MAX_FILE_BYTES {
            return Err(FsError::FileTooLarge);
        }
        let mut r = self.read_record(slot)?;
        let mut file = [0u8; MAX_FILE_BYTES];
        self.read_file_slot(slot, &mut file)?;
        file[offset..end].copy_from_slice(data);
        self.write_file_data(slot, &file)?;
        let size = end.max(u32::from_le_bytes(r[28..32].try_into().unwrap()) as usize) as u32;
        r[28..32].copy_from_slice(&size.to_le_bytes());
        self.write_record(slot, &r)?;
        Ok(data.len())
    }

    pub fn read_file(
        &mut self,
        name: &[u8],
        offset: usize,
        out: &mut [u8],
    ) -> Result<usize, FsError<D::Error>> {
        validate_name(name)?;
        let slot = self.find_slot(name)?.ok_or(FsError::NotFound)?;
        let r = self.read_record(slot)?;
        let size = u32::from_le_bytes(r[28..32].try_into().unwrap()) as usize;
        if offset >= size {
            return Ok(0);
        }
        let count = out.len().min(size - offset);
        let mut file = [0u8; MAX_FILE_BYTES];
        self.read_file_slot(slot, &mut file)?;
        out[..count].copy_from_slice(&file[offset..offset + count]);
        Ok(count)
    }

    pub fn remove(&mut self, name: &[u8]) -> Result<(), FsError<D::Error>> {
        let slot = self.find_slot(name)?.ok_or(FsError::NotFound)?;
        self.write_record(slot, &[0u8; RECORD_BYTES])
    }

    pub fn list(&mut self, output: &mut [DirEntry]) -> Result<usize, FsError<D::Error>> {
        let mut count = 0;
        for slot in 0..MAX_FILES {
            let r = self.read_record(slot)?;
            if r[0] == USED {
                if count == output.len() {
                    return Err(FsError::BufferTooSmall);
                }
                let mut name = [0u8; NAME_BYTES];
                name.copy_from_slice(&r[4..28]);
                output[count] = DirEntry {
                    name,
                    size: u32::from_le_bytes(r[28..32].try_into().unwrap()),
                };
                count += 1;
            }
        }
        Ok(count)
    }

    fn find_slot(&mut self, name: &[u8]) -> Result<Option<usize>, FsError<D::Error>> {
        for slot in 0..MAX_FILES {
            let r = self.read_record(slot)?;
            if r[0] == USED && r[4..28] == padded_name(name) {
                return Ok(Some(slot));
            }
        }
        Ok(None)
    }

    fn read_record(&mut self, slot: usize) -> Result<[u8; RECORD_BYTES], FsError<D::Error>> {
        let mut sector = [0u8; SECTOR_SIZE];
        self.device
            .read_sector(
                INODE_START + (slot / RECORDS_PER_SECTOR) as u64,
                &mut sector,
            )
            .map_err(FsError::Device)?;
        let start = (slot % RECORDS_PER_SECTOR) * RECORD_BYTES;
        let mut record = [0u8; RECORD_BYTES];
        record.copy_from_slice(&sector[start..start + RECORD_BYTES]);
        if record[0] == USED {
            if record[1..4].iter().any(|b| *b != 0)
                || record[32..36] != checksum(&record[..32]).to_le_bytes()
                || record[4..28].iter().all(|b| *b == 0)
                || u32::from_le_bytes(record[28..32].try_into().unwrap()) as usize > MAX_FILE_BYTES
            {
                return Err(FsError::CorruptMetadata);
            }
        } else if record.iter().any(|b| *b != 0) {
            return Err(FsError::CorruptMetadata);
        }
        Ok(record)
    }

    fn write_record(
        &mut self,
        slot: usize,
        record: &[u8; RECORD_BYTES],
    ) -> Result<(), FsError<D::Error>> {
        let mut value = *record;
        if value[0] == USED {
            let record_checksum = checksum(&value[..32]);
            value[32..36].copy_from_slice(&record_checksum.to_le_bytes());
        }
        let sector_no = INODE_START + (slot / RECORDS_PER_SECTOR) as u64;
        let mut sector = [0u8; SECTOR_SIZE];
        self.device
            .read_sector(sector_no, &mut sector)
            .map_err(FsError::Device)?;
        let start = (slot % RECORDS_PER_SECTOR) * RECORD_BYTES;
        sector[start..start + RECORD_BYTES].copy_from_slice(&value);
        self.device
            .write_sector(sector_no, &sector)
            .map_err(FsError::Device)
    }

    fn read_file_slot(
        &mut self,
        slot: usize,
        output: &mut [u8; MAX_FILE_BYTES],
    ) -> Result<(), FsError<D::Error>> {
        for i in 0..4 {
            let mut sector = [0u8; SECTOR_SIZE];
            self.device
                .read_sector(DATA_START + slot as u64 * 4 + i as u64, &mut sector)
                .map_err(FsError::Device)?;
            output[i * SECTOR_SIZE..(i + 1) * SECTOR_SIZE].copy_from_slice(&sector);
        }
        Ok(())
    }

    fn write_file_data(
        &mut self,
        slot: usize,
        input: &[u8; MAX_FILE_BYTES],
    ) -> Result<(), FsError<D::Error>> {
        for i in 0..4 {
            let mut sector = [0u8; SECTOR_SIZE];
            sector.copy_from_slice(&input[i * SECTOR_SIZE..(i + 1) * SECTOR_SIZE]);
            self.device
                .write_sector(DATA_START + slot as u64 * 4 + i as u64, &sector)
                .map_err(FsError::Device)?;
        }
        Ok(())
    }
}

fn validate_name<E>(name: &[u8]) -> Result<(), FsError<E>> {
    if name.is_empty()
        || name.len() > NAME_BYTES
        || name
            .iter()
            .any(|b| !matches!(*b, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
    {
        return Err(FsError::InvalidName);
    }
    Ok(())
}

fn padded_name(name: &[u8]) -> [u8; NAME_BYTES] {
    let mut out = [0u8; NAME_BYTES];
    out[..name.len()].copy_from_slice(name);
    out
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MemDisk {
        sectors: std::vec::Vec<[u8; SECTOR_SIZE]>,
    }

    impl BlockDevice for MemDisk {
        type Error = ();

        fn sector_count(&self) -> u64 {
            self.sectors.len() as u64
        }

        fn read_sector(&mut self, s: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), ()> {
            let src = self.sectors.get(s as usize).ok_or(())?;
            out.copy_from_slice(src);
            Ok(())
        }

        fn write_sector(&mut self, s: u64, data: &[u8; SECTOR_SIZE]) -> Result<(), ()> {
            let dst = self.sectors.get_mut(s as usize).ok_or(())?;
            dst.copy_from_slice(data);
            Ok(())
        }
    }

    fn disk() -> MemDisk {
        MemDisk {
            sectors: std::vec![[0; SECTOR_SIZE]; 512],
        }
    }

    /// A sector device that simulates power loss after a fixed number of
    /// successful sector writes. The failed write is not applied.
    struct PowerCutDisk {
        sectors: std::vec::Vec<[u8; SECTOR_SIZE]>,
        writes_before_cut: usize,
    }

    impl BlockDevice for PowerCutDisk {
        type Error = ();

        fn sector_count(&self) -> u64 {
            self.sectors.len() as u64
        }

        fn read_sector(&mut self, s: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), ()> {
            let src = self.sectors.get(s as usize).ok_or(())?;
            out.copy_from_slice(src);
            Ok(())
        }

        fn write_sector(&mut self, s: u64, data: &[u8; SECTOR_SIZE]) -> Result<(), ()> {
            if self.writes_before_cut == 0 {
                return Err(());
            }
            self.writes_before_cut -= 1;
            let dst = self.sectors.get_mut(s as usize).ok_or(())?;
            dst.copy_from_slice(data);
            Ok(())
        }
    }

    #[test]
    fn data_survives_unmount_and_remount() {
        let mut fs = NebulaFs::format(disk()).unwrap();
        fs.create(b"hello.txt").unwrap();
        assert_eq!(
            fs.write_file(b"hello.txt", 0, b"persistent data").unwrap(),
            15
        );
        let mut fs = NebulaFs::mount(fs.into_device()).unwrap();
        let mut out = [0; 32];
        let n = fs.read_file(b"hello.txt", 0, &mut out).unwrap();
        assert_eq!(&out[..n], b"persistent data");
    }

    #[test]
    fn power_cut_matrix_documents_in_place_write_visibility_after_remount() {
        let mut formatted = NebulaFs::format(disk()).unwrap();
        formatted.create(b"power.bin").unwrap();
        let old = [0x35u8; MAX_FILE_BYTES];
        assert_eq!(
            formatted.write_file(b"power.bin", 0, &old).unwrap(),
            old.len()
        );
        let baseline = formatted.into_device().sectors;

        // Four data sectors are overwritten before the inode record is updated.
        // A cut after N successful writes therefore leaves N new sectors and
        // the remaining old sectors. This is an explicit non-atomicity test,
        // not a claim that NebulaFS v1 is crash-consistent.
        for writes_before_cut in 0..=4 {
            let faulted = PowerCutDisk {
                sectors: baseline.clone(),
                writes_before_cut,
            };
            let mut fs = NebulaFs::mount(faulted).unwrap();
            let new = [0xA7u8; MAX_FILE_BYTES];
            assert_eq!(
                fs.write_file(b"power.bin", 0, &new),
                Err(FsError::Device(()))
            );
            let interrupted = fs.into_device().sectors;
            let mut recovered = NebulaFs::mount(MemDisk {
                sectors: interrupted,
            })
            .expect("metadata remains mountable after a data-write interruption");
            let mut observed = [0u8; MAX_FILE_BYTES];
            assert_eq!(
                recovered.read_file(b"power.bin", 0, &mut observed).unwrap(),
                MAX_FILE_BYTES
            );
            for sector in 0..4 {
                let start = sector * SECTOR_SIZE;
                let expected = if sector < writes_before_cut {
                    0xA7
                } else {
                    0x35
                };
                assert!(
                    observed[start..start + SECTOR_SIZE]
                        .iter()
                        .all(|byte| *byte == expected),
                    "unexpected recovered contents after {writes_before_cut} successful writes in sector {sector}"
                );
            }
        }
    }

    #[test]
    fn directories_and_removal_are_bounded() {
        let mut fs = NebulaFs::format(disk()).unwrap();
        fs.create(b"a").unwrap();
        fs.create(b"b").unwrap();
        let mut entries = [DirEntry {
            name: [0; NAME_BYTES],
            size: 0,
        }; 2];
        assert_eq!(fs.list(&mut entries).unwrap(), 2);
        fs.remove(b"a").unwrap();
        assert_eq!(fs.read_file(b"a", 0, &mut [0; 1]), Err(FsError::NotFound));
    }

    #[test]
    fn rejects_traversal_and_corrupt_superblock() {
        assert_eq!(
            NebulaFs::format(disk()).unwrap().create(b"../etc"),
            Err(FsError::InvalidName)
        );
        let mut d = disk();
        d.sectors[0][0] = 1;
        assert!(matches!(NebulaFs::mount(d), Err(FsError::NotFormatted)));
    }
}

// The mounted-filesystem descriptor layer is separate from NebulaFS v1.
pub mod vfs;

// K6.2: bridge the existing on-disk NebulaFS to the shared storage and VFS contracts.
use crate::drivers::storage::{BlockDevice as SectorDevice, SECTOR};
use crate::error::KernelError;
use crate::fs::vfs::{FileSystem, Node};

struct StorageAdapter<D>(D);

impl<D: SectorDevice> BlockDevice for StorageAdapter<D> {
    type Error = KernelError;

    fn sector_count(&self) -> u64 {
        self.0.sector_count()
    }

    fn read_sector(
        &mut self,
        sector: u64,
        output: &mut [u8; SECTOR_SIZE],
    ) -> Result<(), Self::Error> {
        let output: &mut [u8; SECTOR] = output;
        self.0.read(sector, output)
    }

    fn write_sector(&mut self, sector: u64, input: &[u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        let input: &[u8; SECTOR] = input;
        self.0.write(sector, input)
    }
}

fn map_fs_error(error: FsError<KernelError>) -> KernelError {
    match error {
        FsError::Device(error) => error,
        FsError::NotFormatted | FsError::CorruptMetadata => KernelError::Corrupt,
        FsError::UnsupportedVersion => KernelError::Unsupported,
        FsError::NoSpace | FsError::FileTooLarge | FsError::BufferTooSmall => KernelError::NoSpace,
        FsError::InvalidName => KernelError::InvalidArgument,
        FsError::NotFound => KernelError::NotFound,
        FsError::AlreadyExists => KernelError::AlreadyExists,
    }
}

fn root_name(path: &str) -> Result<&[u8], KernelError> {
    if path == "/" {
        return Ok(&[]);
    }
    let name = path.strip_prefix('/').ok_or(KernelError::InvalidArgument)?;
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.len() > NAME_BYTES
    {
        return Err(KernelError::InvalidArgument);
    }
    if !name
        .as_bytes()
        .iter()
        .all(|b| matches!(*b, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
    {
        return Err(KernelError::InvalidArgument);
    }
    Ok(name.as_bytes())
}

impl<D: SectorDevice> NebulaFs<StorageAdapter<D>> {
    fn node_for_slot(&mut self, slot: usize) -> Result<Node, KernelError> {
        if slot >= MAX_FILES {
            return Err(KernelError::Corrupt);
        }
        let record = self.read_record(slot).map_err(map_fs_error)?;
        if record[0] != USED {
            return Err(KernelError::NotFound);
        }
        let size = u32::from_le_bytes(
            record[28..32]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        Ok(Node {
            start: slot as u32,
            size,
            is_dir: false,
            entry: slot as u64 + 1,
        })
    }

    fn check_node(&mut self, node: &Node) -> Result<usize, KernelError> {
        if node.is_dir || node.entry == 0 || node.entry > MAX_FILES as u64 {
            return Err(if node.is_dir {
                KernelError::IsDirectory
            } else {
                KernelError::Corrupt
            });
        }
        let slot = node.entry as usize - 1;
        let record = self.read_record(slot).map_err(map_fs_error)?;
        if record[0] != USED || node.start as usize != slot {
            return Err(KernelError::NotFound);
        }
        Ok(slot)
    }
}

impl<D: SectorDevice> FileSystem for NebulaFs<StorageAdapter<D>> {
    fn lookup(&mut self, path: &str) -> crate::error::Result<Node> {
        let name = root_name(path)?;
        if name.is_empty() {
            return Ok(Node {
                start: 0,
                size: 0,
                is_dir: true,
                entry: 0,
            });
        }
        let slot = self
            .find_slot(name)
            .map_err(map_fs_error)?
            .ok_or(KernelError::NotFound)?;
        self.node_for_slot(slot)
    }

    fn create(&mut self, path: &str) -> crate::error::Result<Node> {
        let name = root_name(path)?;
        if name.is_empty() {
            return Err(KernelError::AlreadyExists);
        }
        self.create(name).map_err(map_fs_error)?;
        self.lookup(path)
    }

    fn read(&mut self, node: &Node, offset: u32, buffer: &mut [u8]) -> crate::error::Result<usize> {
        let slot = self.check_node(node)?;
        let record = self.read_record(slot).map_err(map_fs_error)?;
        let size = u32::from_le_bytes(
            record[28..32]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        ) as usize;
        let offset = offset as usize;
        if offset >= size || buffer.is_empty() {
            return Ok(0);
        }
        let count = buffer.len().min(size - offset);
        let mut data = [0u8; MAX_FILE_BYTES];
        self.read_file_slot(slot, &mut data).map_err(map_fs_error)?;
        buffer[..count].copy_from_slice(&data[offset..offset + count]);
        Ok(count)
    }

    fn write(&mut self, node: &mut Node, offset: u32, input: &[u8]) -> crate::error::Result<usize> {
        let slot = self.check_node(node)?;
        let start = offset as usize;
        let end = start.checked_add(input.len()).ok_or(KernelError::NoSpace)?;
        if end > MAX_FILE_BYTES {
            return Err(KernelError::NoSpace);
        }
        let mut record = self.read_record(slot).map_err(map_fs_error)?;
        let mut data = [0u8; MAX_FILE_BYTES];
        self.read_file_slot(slot, &mut data).map_err(map_fs_error)?;
        data[start..end].copy_from_slice(input);
        self.write_file_data(slot, &data).map_err(map_fs_error)?;
        let old_size = u32::from_le_bytes(
            record[28..32]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let size = old_size.max(u32::try_from(end).map_err(|_| KernelError::NoSpace)?);
        record[28..32].copy_from_slice(&size.to_le_bytes());
        self.write_record(slot, &record).map_err(map_fs_error)?;
        node.size = size;
        Ok(input.len())
    }

    fn truncate(&mut self, node: &mut Node) -> crate::error::Result<()> {
        let slot = self.check_node(node)?;
        self.write_file_data(slot, &[0u8; MAX_FILE_BYTES])
            .map_err(map_fs_error)?;
        let mut record = self.read_record(slot).map_err(map_fs_error)?;
        record[28..32].copy_from_slice(&0u32.to_le_bytes());
        self.write_record(slot, &record).map_err(map_fs_error)?;
        node.size = 0;
        Ok(())
    }

    fn next_entry(
        &mut self,
        node: &Node,
        cursor: &mut u32,
    ) -> crate::error::Result<Option<vfs::DirEntry>> {
        if !node.is_dir || node.entry != 0 {
            return Err(KernelError::NotDirectory);
        }
        while (*cursor as usize) < MAX_FILES {
            let slot = *cursor as usize;
            *cursor = cursor.checked_add(1).ok_or(KernelError::Corrupt)?;
            let record = self.read_record(slot).map_err(map_fs_error)?;
            if record[0] != USED {
                continue;
            }
            let name_end = record[4..28]
                .iter()
                .position(|b| *b == 0)
                .unwrap_or(NAME_BYTES);
            if name_end == 0 || name_end > vfs::MAX_NAME {
                return Err(KernelError::Corrupt);
            }
            let mut name = [0u8; vfs::MAX_NAME];
            name[..name_end].copy_from_slice(&record[4..4 + name_end]);
            let child = self.node_for_slot(slot)?;
            return Ok(Some(vfs::DirEntry {
                name,
                name_len: name_end as u8,
                node: child,
            }));
        }
        Ok(None)
    }

    fn sync(&mut self) -> crate::error::Result<()> {
        self.device.0.flush()
    }
}

/// A VFS mounted on the repository's bounded NebulaFS v1 format.
enum MountedVfs<D: SectorDevice> {
    Nebula(vfs::Vfs<NebulaFs<StorageAdapter<D>>>),
    Fat32(vfs::Vfs<crate::fat32::Fat32<D>>),
}

pub struct NebulaVfs<D: SectorDevice> {
    inner: MountedVfs<D>,
}

impl<D: SectorDevice> NebulaVfs<D> {
    pub fn format(device: D) -> crate::error::Result<Self> {
        let fs = NebulaFs::format(StorageAdapter(device)).map_err(map_fs_error)?;
        Ok(Self {
            inner: MountedVfs::Nebula(vfs::Vfs::new(fs)),
        })
    }

    /// Detect and mount NebulaFS v1 or FAT32 without modifying the medium.
    pub fn mount(mut device: D) -> crate::error::Result<Self> {
        let mut first = [0u8; SECTOR];
        device.read(0, &mut first)?;
        if &first[..8] == MAGIC {
            let fs = NebulaFs::mount(StorageAdapter(device)).map_err(map_fs_error)?;
            Ok(Self {
                inner: MountedVfs::Nebula(vfs::Vfs::new(fs)),
            })
        } else {
            let fs = crate::fat32::Fat32::mount(device)?;
            Ok(Self {
                inner: MountedVfs::Fat32(vfs::Vfs::new(fs)),
            })
        }
    }

    pub fn open(&mut self, owner: usize, path: &str, flags: u32) -> crate::error::Result<usize> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.open(owner, path, flags),
            MountedVfs::Fat32(vfs) => vfs.open(owner, path, flags),
        }
    }

    pub fn read(
        &mut self,
        owner: usize,
        fd: usize,
        output: &mut [u8],
    ) -> crate::error::Result<usize> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.read(owner, fd, output),
            MountedVfs::Fat32(vfs) => vfs.read(owner, fd, output),
        }
    }

    pub fn write(&mut self, owner: usize, fd: usize, input: &[u8]) -> crate::error::Result<usize> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.write(owner, fd, input),
            MountedVfs::Fat32(vfs) => vfs.write(owner, fd, input),
        }
    }

    pub fn seek(&mut self, owner: usize, fd: usize, offset: u32) -> crate::error::Result<u32> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.seek(owner, fd, offset),
            MountedVfs::Fat32(vfs) => vfs.seek(owner, fd, offset),
        }
    }

    pub fn read_dir(
        &mut self,
        owner: usize,
        fd: usize,
    ) -> crate::error::Result<Option<vfs::DirEntry>> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.read_dir(owner, fd),
            MountedVfs::Fat32(vfs) => vfs.read_dir(owner, fd),
        }
    }

    /// Closing a dirty descriptor requests a sync. Read-only closes do not flush;
    /// unsupported device flush is tolerated by this VFS adapter.
    pub fn close(&mut self, owner: usize, fd: usize) -> crate::error::Result<()> {
        let result = match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.close(owner, fd),
            MountedVfs::Fat32(vfs) => vfs.close(owner, fd),
        };
        match result {
            Err(KernelError::Unsupported) => Ok(()),
            result => result,
        }
    }

    pub fn close_owner(&mut self, owner: usize) -> crate::error::Result<()> {
        let result = match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.close_owner(owner),
            MountedVfs::Fat32(vfs) => vfs.close_owner(owner),
        };
        match result {
            Err(KernelError::Unsupported) => Ok(()),
            result => result,
        }
    }

    pub fn mkdir(&mut self, path: &str) -> crate::error::Result<vfs::Node> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.mkdir(path),
            MountedVfs::Fat32(vfs) => vfs.mkdir(path),
        }
    }

    pub fn unlink(&mut self, path: &str) -> crate::error::Result<()> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.unlink(path),
            MountedVfs::Fat32(vfs) => vfs.unlink(path),
        }
    }

    pub fn rmdir(&mut self, path: &str) -> crate::error::Result<()> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.rmdir(path),
            MountedVfs::Fat32(vfs) => vfs.rmdir(path),
        }
    }

    pub fn rename(&mut self, from: &str, to: &str) -> crate::error::Result<()> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.rename(from, to),
            MountedVfs::Fat32(vfs) => vfs.rename(from, to),
        }
    }

    pub fn sync(&mut self) -> crate::error::Result<()> {
        match &mut self.inner {
            MountedVfs::Nebula(vfs) => vfs.sync(),
            MountedVfs::Fat32(vfs) => vfs.sync(),
        }
    }
}

#[cfg(test)]
mod vfs_adapter_tests {
    use super::*;
    use crate::drivers::storage::{BlockDevice as SectorBlockDevice, RamDisk, SECTOR};
    use crate::fs::vfs::{O_CREAT, O_RDONLY, O_RDWR};

    #[test]
    fn vfs_file_lifecycle_directory_and_owner_isolation() {
        let mut image = [0u8; SECTOR * (5 + MAX_FILES * 4)];
        {
            let disk = RamDisk::new(&mut image).unwrap();
            let mut mounted = NebulaVfs::format(disk).unwrap();
            let fd = mounted.open(41, "/notes.txt", O_CREAT | O_RDWR).unwrap();
            assert_eq!(mounted.write(41, fd, b"persistent notes").unwrap(), 16);
            assert_eq!(
                mounted.read(42, fd, &mut [0u8; 4]),
                Err(KernelError::BadDescriptor)
            );
            assert_eq!(mounted.seek(41, fd, 11).unwrap(), 11);
            let mut tail = [0u8; 5];
            assert_eq!(mounted.read(41, fd, &mut tail).unwrap(), 5);
            assert_eq!(&tail, b"notes");

            let dir = mounted.open(41, "/", O_RDONLY).unwrap();
            let entry = mounted.read_dir(41, dir).unwrap().unwrap();
            assert_eq!(entry.name(), b"notes.txt");
            assert_eq!(entry.node.size, 16);
            assert!(mounted.read_dir(41, dir).unwrap().is_none());
            mounted.close(41, dir).unwrap();
            mounted.close(41, fd).unwrap();
            mounted.sync().unwrap();
        }

        let disk = RamDisk::new(&mut image).unwrap();
        let mut mounted = NebulaVfs::mount(disk).unwrap();
        let fd = mounted.open(41, "/notes.txt", O_RDONLY).unwrap();
        let mut contents = [0u8; 32];
        let count = mounted.read(41, fd, &mut contents).unwrap();
        assert_eq!(&contents[..count], b"persistent notes");
    }

    #[test]
    fn vfs_truncate_and_path_validation_are_enforced() {
        let mut image = [0u8; SECTOR * (5 + MAX_FILES * 4)];
        let disk = RamDisk::new(&mut image).unwrap();
        let mut mounted = NebulaVfs::format(disk).unwrap();
        let fd = mounted.open(1, "/a", O_CREAT | O_RDWR).unwrap();
        mounted.write(1, fd, b"data").unwrap();
        mounted.close(1, fd).unwrap();
        let fd = mounted.open(1, "/a", O_RDWR | vfs::O_TRUNC).unwrap();
        assert_eq!(mounted.read(1, fd, &mut [0u8; 8]).unwrap(), 0);
        assert_eq!(
            mounted.open(1, "/../escape", O_CREAT | O_RDWR),
            Err(KernelError::InvalidArgument)
        );
        assert_eq!(
            mounted.open(1, "/nested/name", O_CREAT | O_RDWR),
            Err(KernelError::InvalidArgument)
        );
        assert_eq!(
            mounted.open(1, "/..", O_CREAT | O_RDWR),
            Err(KernelError::InvalidArgument)
        );
        assert_eq!(
            mounted.open(1, "/.", O_CREAT | O_RDWR),
            Err(KernelError::InvalidArgument)
        );
    }

    struct NoFlushDisk<'a>(RamDisk<'a>);

    impl SectorBlockDevice for NoFlushDisk<'_> {
        fn sector_count(&self) -> u64 {
            self.0.sector_count()
        }

        fn read(&mut self, sector: u64, output: &mut [u8; SECTOR]) -> crate::error::Result<()> {
            self.0.read(sector, output)
        }

        fn write(&mut self, sector: u64, input: &[u8; SECTOR]) -> crate::error::Result<()> {
            self.0.write(sector, input)
        }

        fn flush(&mut self) -> crate::error::Result<()> {
            Err(KernelError::Unsupported)
        }
    }

    #[test]
    fn descriptor_close_and_owner_teardown_do_not_require_flush_support() {
        let mut image = [0u8; SECTOR * (5 + MAX_FILES * 4)];
        let disk = NoFlushDisk(RamDisk::new(&mut image).unwrap());
        let mut mounted = NebulaVfs::format(disk).unwrap();
        let fd = mounted.open(7, "/session", O_CREAT | O_RDWR).unwrap();
        mounted.write(7, fd, b"state").unwrap();
        mounted.close(7, fd).unwrap();
        assert_eq!(
            mounted.read(7, fd, &mut [0u8; 8]),
            Err(KernelError::BadDescriptor)
        );

        let fd = mounted.open(7, "/session", O_RDWR).unwrap();
        mounted.close_owner(7).unwrap();
        assert_eq!(
            mounted.read(7, fd, &mut [0u8; 8]),
            Err(KernelError::BadDescriptor)
        );
    }
}
