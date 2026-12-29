//! Bounded redo journal for sector metadata transactions.
//!
//! The journal is explicit and is not automatically attached to FAT32 or VFS.
//! It requires a device whose flush operation provides a real persistence barrier.
use crate::drivers::storage::{FlushableBlockDevice, SECTOR};
use crate::error::{KernelError, Result};

const MAGIC: &[u8; 8] = b"NEBJRNL1";
const VERSION: u32 = 1;
const HEADER_CRC_OFFSET: usize = SECTOR - 4;
const RECORDS_OFFSET: usize = 28;
const RECORD_SIZE: usize = 16;
pub const MAX_JOURNAL_RECORDS: usize = (HEADER_CRC_OFFSET - RECORDS_OFFSET) / RECORD_SIZE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecoveryReport {
    pub replayed_sectors: usize,
    pub was_committed: bool,
    pub generation: u64,
}

#[derive(Clone, Copy)]
struct Header {
    generation: u64,
    committed: bool,
    count: usize,
    targets: [u64; MAX_JOURNAL_RECORDS],
    checksums: [u32; MAX_JOURNAL_RECORDS],
}

impl Header {
    const fn clean(generation: u64) -> Self {
        Self {
            generation,
            committed: false,
            count: 0,
            targets: [0; MAX_JOURNAL_RECORDS],
            checksums: [0; MAX_JOURNAL_RECORDS],
        }
    }

    fn encode(self) -> [u8; SECTOR] {
        let mut sector = [0u8; SECTOR];
        sector[..8].copy_from_slice(MAGIC);
        sector[8..12].copy_from_slice(&VERSION.to_le_bytes());
        sector[12..16].copy_from_slice(&(self.count as u32).to_le_bytes());
        sector[16..24].copy_from_slice(&self.generation.to_le_bytes());
        for index in 0..self.count {
            let offset = RECORDS_OFFSET + index * RECORD_SIZE;
            sector[offset..offset + 8].copy_from_slice(&self.targets[index].to_le_bytes());
            sector[offset + 8..offset + 12].copy_from_slice(&self.checksums[index].to_le_bytes());
            sector[offset + 12..offset + 16].copy_from_slice(&(index as u32).to_le_bytes());
        }
        sector[24] = u8::from(self.committed);
        let checksum = crc32(&sector[..HEADER_CRC_OFFSET]);
        sector[HEADER_CRC_OFFSET..].copy_from_slice(&checksum.to_le_bytes());
        sector
    }

    fn decode(sector: &[u8; SECTOR], slots: usize) -> Result<Option<Self>> {
        if sector.iter().all(|byte| *byte == 0) {
            return Ok(None);
        }
        if &sector[..8] != MAGIC
            || u32::from_le_bytes(sector[8..12].try_into().map_err(|_| KernelError::Corrupt)?)
                != VERSION
        {
            return Err(KernelError::Corrupt);
        }
        let expected = u32::from_le_bytes(
            sector[HEADER_CRC_OFFSET..]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        if crc32(&sector[..HEADER_CRC_OFFSET]) != expected {
            return Err(KernelError::Corrupt);
        }
        let count = u32::from_le_bytes(
            sector[12..16]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        ) as usize;
        if count > slots
            || count > MAX_JOURNAL_RECORDS
            || sector[25..RECORDS_OFFSET].iter().any(|byte| *byte != 0)
        {
            return Err(KernelError::Corrupt);
        }
        let generation = u64::from_le_bytes(
            sector[16..24]
                .try_into()
                .map_err(|_| KernelError::Corrupt)?,
        );
        let committed = match sector[24] {
            0 => false,
            1 => true,
            _ => return Err(KernelError::Corrupt),
        };
        if (!committed && count != 0) || (committed && count == 0) {
            return Err(KernelError::Corrupt);
        }
        let mut header = Self::clean(generation);
        header.committed = committed;
        header.count = count;
        for index in 0..count {
            let offset = RECORDS_OFFSET + index * RECORD_SIZE;
            header.targets[index] = u64::from_le_bytes(
                sector[offset..offset + 8]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            );
            header.checksums[index] = u32::from_le_bytes(
                sector[offset + 8..offset + 12]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            );
            let slot = u32::from_le_bytes(
                sector[offset + 12..offset + 16]
                    .try_into()
                    .map_err(|_| KernelError::Corrupt)?,
            ) as usize;
            if slot != index {
                return Err(KernelError::Corrupt);
            }
        }
        let used_end = RECORDS_OFFSET + count * RECORD_SIZE;
        if sector[used_end..HEADER_CRC_OFFSET]
            .iter()
            .any(|byte| *byte != 0)
        {
            return Err(KernelError::Corrupt);
        }
        Ok(Some(header))
    }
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

/// Two-header redo journal. Two alternating checksummed headers ensure that a
/// torn header update leaves the previous valid generation available for recovery.
/// The region layout is: header A, header B, then one payload sector per record.
pub struct RedoJournal<D: FlushableBlockDevice> {
    device: D,
    start_lba: u64,
    slots: usize,
}

impl<D: FlushableBlockDevice> RedoJournal<D> {
    pub fn new(device: D, start_lba: u64, journal_sectors: u64) -> Result<Self> {
        if journal_sectors < 3
            || start_lba.checked_add(journal_sectors).is_none()
            || start_lba + journal_sectors > device.sector_count()
        {
            return Err(KernelError::InvalidArgument);
        }
        let slots =
            usize::try_from(journal_sectors - 2).map_err(|_| KernelError::InvalidArgument)?;
        if slots > MAX_JOURNAL_RECORDS {
            return Err(KernelError::InvalidArgument);
        }
        Ok(Self {
            device,
            start_lba,
            slots,
        })
    }

    pub fn into_device(self) -> D {
        self.device
    }

    fn read_headers(&mut self) -> Result<(Option<Header>, usize)> {
        let mut sectors = [[0u8; SECTOR]; 2];
        self.device.read(self.start_lba, &mut sectors[0])?;
        self.device.read(self.start_lba + 1, &mut sectors[1])?;
        let decoded = [
            Header::decode(&sectors[0], self.slots),
            Header::decode(&sectors[1], self.slots),
        ];
        match decoded {
            [Ok(None), Ok(None)] => Ok((None, 1)),
            [Ok(Some(a)), Ok(None)] => Ok((Some(a), 0)),
            [Ok(None), Ok(Some(b))] => Ok((Some(b), 1)),
            [Ok(Some(a)), Ok(Some(b))] => {
                if a.generation == b.generation {
                    if sectors[0] != sectors[1] {
                        return Err(KernelError::Corrupt);
                    }
                    Ok((Some(a), 1))
                } else if a.generation > b.generation {
                    Ok((Some(a), 0))
                } else {
                    Ok((Some(b), 1))
                }
            }
            [Err(_), Ok(Some(b))] => Ok((Some(b), 1)),
            [Ok(Some(a)), Err(_)] => Ok((Some(a), 0)),
            [Err(_), Ok(None)] | [Ok(None), Err(_)] | [Err(_), Err(_)] => Err(KernelError::Corrupt),
        }
    }

    fn validate_targets(&self, targets: &[u64]) -> Result<()> {
        let journal_end = self.start_lba + 2 + self.slots as u64;
        for (index, target) in targets.iter().enumerate() {
            if *target >= self.device.sector_count()
                || (*target >= self.start_lba && *target < journal_end)
                || targets[..index].contains(target)
            {
                return Err(KernelError::InvalidArgument);
            }
        }
        Ok(())
    }

    fn write_header(&mut self, index: usize, header: Header) -> Result<()> {
        let sector = header.encode();
        self.device.write(self.start_lba + index as u64, &sector)
    }

    /// Replay a committed transaction. All payload checksums and target bounds are
    /// verified before the first target sector is modified.
    pub fn recover(&mut self) -> Result<RecoveryReport> {
        let (header, active) = self.read_headers()?;
        let Some(header) = header else {
            return Ok(RecoveryReport {
                replayed_sectors: 0,
                was_committed: false,
                generation: 0,
            });
        };
        if !header.committed {
            return Ok(RecoveryReport {
                replayed_sectors: 0,
                was_committed: false,
                generation: header.generation,
            });
        }
        self.validate_targets(&header.targets[..header.count])?;
        let mut payload = [0u8; SECTOR];
        for index in 0..header.count {
            self.device
                .read(self.start_lba + 2 + index as u64, &mut payload)?;
            if crc32(&payload) != header.checksums[index] {
                return Err(KernelError::Corrupt);
            }
        }
        self.device.flush_barrier()?;
        for index in 0..header.count {
            self.device
                .read(self.start_lba + 2 + index as u64, &mut payload)?;
            self.device.write(header.targets[index], &payload)?;
        }
        self.device.flush_barrier()?;
        let clean = Header::clean(
            header
                .generation
                .checked_add(1)
                .ok_or(KernelError::NoSpace)?,
        );
        self.write_header(1 - active, clean)?;
        self.device.flush_barrier()?;
        Ok(RecoveryReport {
            replayed_sectors: header.count,
            was_committed: true,
            generation: clean.generation,
        })
    }

    /// Commit a bounded redo transaction. A valid commit header is persisted only
    /// after all payload sectors have been flushed. Replay is idempotent; if a target
    /// write or later flush fails, the committed header remains for the next recovery.
    pub fn commit(&mut self, writes: &[(u64, [u8; SECTOR])]) -> Result<u64> {
        if writes.is_empty() || writes.len() > self.slots || writes.len() > MAX_JOURNAL_RECORDS {
            return Err(KernelError::InvalidArgument);
        }
        let mut targets = [0u64; MAX_JOURNAL_RECORDS];
        for (index, (target, _)) in writes.iter().enumerate() {
            targets[index] = *target;
        }
        self.validate_targets(&targets[..writes.len()])?;
        let (previous, active) = self.read_headers()?;
        if previous.is_some_and(|header| header.committed) {
            return Err(KernelError::Busy);
        }
        let generation = previous
            .map(|header| header.generation)
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(KernelError::NoSpace)?;

        // Check flush support before writing any journal or target sector.
        self.device.flush_barrier()?;
        let mut checksums = [0u32; MAX_JOURNAL_RECORDS];
        for (index, (_, data)) in writes.iter().enumerate() {
            checksums[index] = crc32(data);
            self.device.write(self.start_lba + 2 + index as u64, data)?;
        }
        self.device.flush_barrier()?;

        let mut committed = Header::clean(generation);
        committed.committed = true;
        committed.count = writes.len();
        committed.targets[..writes.len()].copy_from_slice(&targets[..writes.len()]);
        committed.checksums[..writes.len()].copy_from_slice(&checksums[..writes.len()]);
        let commit_header = 1 - active;
        self.write_header(commit_header, committed)?;
        self.device.flush_barrier()?;

        for (index, (target, data)) in writes.iter().enumerate() {
            let mut verify = [0u8; SECTOR];
            self.device
                .read(self.start_lba + 2 + index as u64, &mut verify)?;
            if crc32(&verify) != checksums[index] {
                return Err(KernelError::Corrupt);
            }
            self.device.write(*target, data)?;
        }
        self.device.flush_barrier()?;

        let clean_generation = generation.checked_add(1).ok_or(KernelError::NoSpace)?;
        self.write_header(active, Header::clean(clean_generation))?;
        self.device.flush_barrier()?;
        Ok(clean_generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::storage::{BlockDevice, FlushableBlockDevice, RamDisk};

    #[test]
    fn commit_writes_all_targets_and_leaves_clean_generation() {
        let mut image = [0u8; SECTOR * 12];
        let disk = RamDisk::new(&mut image).unwrap();
        let mut journal = RedoJournal::new(disk, 2, 6).unwrap();
        let mut first = [0u8; SECTOR];
        let mut second = [0u8; SECTOR];
        first[0] = 0xa1;
        second[SECTOR - 1] = 0xb2;
        let writes = [(0, first), (1, second)];
        let generation = journal.commit(&writes).unwrap();
        assert_eq!(generation, 2);
        let report = journal.recover().unwrap();
        assert!(!report.was_committed);
        assert_eq!(report.replayed_sectors, 0);
        let mut device = journal.into_device();
        let mut out = [0u8; SECTOR];
        device.read(0, &mut out).unwrap();
        assert_eq!(out[0], 0xa1);
        device.read(1, &mut out).unwrap();
        assert_eq!(out[SECTOR - 1], 0xb2);
    }

    struct FailOnceDisk<'a> {
        inner: RamDisk<'a>,
        writes: usize,
        fail_at: usize,
    }

    impl BlockDevice for FailOnceDisk<'_> {
        fn sector_count(&self) -> u64 {
            self.inner.sector_count()
        }

        fn read(&mut self, sector: u64, out: &mut [u8; SECTOR]) -> Result<()> {
            self.inner.read(sector, out)
        }

        fn write(&mut self, sector: u64, data: &[u8; SECTOR]) -> Result<()> {
            if self.writes == self.fail_at {
                self.writes += 1;
                self.fail_at = usize::MAX;
                return Err(KernelError::Io);
            }
            self.writes += 1;
            self.inner.write(sector, data)
        }

        fn flush(&mut self) -> Result<()> {
            self.inner.flush()
        }
    }

    impl FlushableBlockDevice for FailOnceDisk<'_> {
        fn flush_barrier(&mut self) -> Result<()> {
            self.inner.flush_barrier()
        }
    }

    #[test]
    fn recovery_replays_committed_transaction_after_target_write_failure() {
        let mut image = [0u8; SECTOR * 12];
        {
            let disk = RamDisk::new(&mut image).unwrap();
            let failing = FailOnceDisk {
                inner: disk,
                writes: 0,
                fail_at: 2,
            };
            let mut journal = RedoJournal::new(failing, 2, 6).unwrap();
            let data = [0x6d; SECTOR];
            assert_eq!(journal.commit(&[(0, data)]), Err(KernelError::Io));
            let disk = journal.into_device();
            assert_eq!(disk.fail_at, usize::MAX);
            let mut recovered = RedoJournal::new(disk, 2, 6).unwrap();
            let report = recovered.recover().unwrap();
            assert!(report.was_committed);
            assert_eq!(report.replayed_sectors, 1);
            assert!(!recovered.recover().unwrap().was_committed);
            let mut disk = recovered.into_device();
            let mut actual = [0u8; SECTOR];
            disk.read(0, &mut actual).unwrap();
            assert_eq!(actual, data);
        }
    }

    #[test]
    fn rejects_targets_inside_journal_and_duplicate_targets() {
        let mut image = [0u8; SECTOR * 12];
        let disk = RamDisk::new(&mut image).unwrap();
        let mut journal = RedoJournal::new(disk, 2, 6).unwrap();
        let data = [0x5a; SECTOR];
        assert_eq!(
            journal.commit(&[(3, data)]),
            Err(KernelError::InvalidArgument)
        );
        assert_eq!(
            journal.commit(&[(0, data), (0, data)]),
            Err(KernelError::InvalidArgument)
        );
    }

    #[test]
    fn corrupt_payload_is_rejected_before_target_replay() {
        let mut image = [0u8; SECTOR * 12];
        {
            let disk = RamDisk::new(&mut image).unwrap();
            let mut journal = RedoJournal::new(disk, 2, 6).unwrap();
            let data = [0x77; SECTOR];
            // Construct the durable journal state directly to model a committed
            // transaction whose payload sector was subsequently damaged.
            let mut header = Header::clean(1);
            header.committed = true;
            header.count = 1;
            header.targets[0] = 0;
            header.checksums[0] = crc32(&data);
            let encoded = header.encode();
            journal.device.write(2, &encoded).unwrap();
            journal.device.write(4, &data).unwrap();
            let damaged = [0x88; SECTOR];
            journal.device.write(4, &damaged).unwrap();
            assert_eq!(journal.recover(), Err(KernelError::Corrupt));
        }
        assert!(image[..SECTOR].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn rejects_invalid_geometry_and_capacity() {
        let mut image = [0u8; SECTOR * 8];
        let disk = RamDisk::new(&mut image).unwrap();
        assert!(RedoJournal::new(disk, 7, 2).is_err());
    }
}
