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
