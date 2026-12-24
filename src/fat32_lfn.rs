//! Bounded VFAT long-filename record codec.
//!
//! This module is deliberately independent of disk I/O. It validates the complete
//! VFAT sequence and short-name checksum before exposing a UTF-8 name. The VFS
//! currently caps names at MAX_NAME bytes, so the codec rejects longer names.
//! Directory integration is performed by the FAT32 directory scanner/writer.
use crate::error::{KernelError, Result};
use crate::fs::vfs::MAX_NAME;

pub const LFN_ATTR: u8 = 0x0f;
const LFN_TYPE: usize = 12;
const LFN_CHECKSUM: usize = 13;
const LFN_CLUSTER: usize = 26;
const MAX_UTF16_UNITS: usize = 13 * 2;

pub fn short_name_checksum(alias: &[u8; 11]) -> u8 {
    alias
        .iter()
        .fold(0u8, |sum, byte| sum.rotate_right(1).wrapping_add(*byte))
}

/// Decode records in on-disk order (highest ordinal first), checking the alias checksum.
pub fn decode(records: &[[u8; 32]], alias: &[u8; 11]) -> Result<([u8; MAX_NAME], u8)> {
    if records.is_empty() || records.len() > 2 {
        return Err(KernelError::Corrupt);
    }
    let count = records.len();
    let checksum = short_name_checksum(alias);
    let mut units = [0xffffu16; MAX_UTF16_UNITS];
    for (index, record) in records.iter().enumerate() {
        let ordinal = (count - index) as u8;
        let expected = ordinal | if index == 0 { 0x40 } else { 0 };
        if record[0] != expected
            || record[11] != LFN_ATTR
            || record[LFN_TYPE] != 0
            || record[LFN_CHECKSUM] != checksum
            || record[LFN_CLUSTER] != 0
        {
            return Err(KernelError::Corrupt);
        }
        let base = (ordinal as usize - 1) * 13;
        for (slot, offset) in [1usize, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30]
            .into_iter()
            .enumerate()
        {
            units[base + slot] = u16::from_le_bytes([record[offset], record[offset + 1]]);
        }
    }
    let mut output = [0u8; MAX_NAME];
    let mut out_len = 0usize;
    let mut terminated = false;
    let mut padding = false;
    let mut index = 0usize;
    while index < count * 13 {
        let unit = units[index];
        if unit == 0 {
            terminated = true;
            index += 1;
            continue;
        }
        if unit == 0xffff {
            if !terminated {
                return Err(KernelError::Corrupt);
            }
            padding = true;
            index += 1;
            continue;
        }
        if terminated || padding {
            return Err(KernelError::Corrupt);
        }
        let codepoint = if (0xd800..=0xdbff).contains(&unit) {
            let low = *units.get(index + 1).ok_or(KernelError::Corrupt)?;
            if !(0xdc00..=0xdfff).contains(&low) {
                return Err(KernelError::Corrupt);
            }
            index += 1;
            0x10000 + (((unit as u32 - 0xd800) << 10) | (low as u32 - 0xdc00))
        } else if (0xdc00..=0xdfff).contains(&unit) {
            return Err(KernelError::Corrupt);
        } else {
            unit as u32
        };
        let ch = char::from_u32(codepoint).ok_or(KernelError::Corrupt)?;
        let mut encoded = [0u8; 4];
        let bytes = ch.encode_utf8(&mut encoded).as_bytes();
        if out_len + bytes.len() > MAX_NAME {
            return Err(KernelError::InvalidArgument);
        }
        output[out_len..out_len + bytes.len()].copy_from_slice(bytes);
        out_len += bytes.len();
        index += 1;
    }
    if out_len == 0 {
        return Err(KernelError::Corrupt);
    }
    Ok((output, out_len as u8))
}

/// Encode a bounded UTF-8 name into directory-order VFAT records.
pub fn encode(name: &str, alias: &[u8; 11]) -> Result<([[u8; 32]; 2], usize)> {
    if name.is_empty() || name.len() > MAX_NAME || name == "." || name == ".." {
        return Err(KernelError::InvalidArgument);
    }
    let mut units = [0xffffu16; MAX_UTF16_UNITS];
    let mut count = 0usize;
    for ch in name.chars() {
        let mut pair = [0u16; 2];
        for unit in ch.encode_utf16(&mut pair) {
            if count >= MAX_UTF16_UNITS {
                return Err(KernelError::InvalidArgument);
            }
            units[count] = *unit;
            count += 1;
        }
    }
    if count == 0 {
        return Err(KernelError::InvalidArgument);
    }
    let records_count = count.div_ceil(13);
    if records_count > 2 {
        return Err(KernelError::InvalidArgument);
    }
    if count % 13 != 0 {
        units[count] = 0;
    }
    let checksum = short_name_checksum(alias);
    let mut records = [[0u8; 32]; 2];
    for (index, record) in records.iter_mut().enumerate().take(records_count) {
        let ordinal = (records_count - index) as u8;
        record.fill(0xff);
        record[0] = ordinal | if index == 0 { 0x40 } else { 0 };
        record[11] = LFN_ATTR;
        record[12] = 0;
        record[13] = checksum;
        record[26..28].copy_from_slice(&0u16.to_le_bytes());
        let base = (ordinal as usize - 1) * 13;
        for (slot, offset) in [1usize, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30]
            .into_iter()
            .enumerate()
        {
            record[offset..offset + 2].copy_from_slice(&units[base + slot].to_le_bytes());
        }
    }
    Ok((records, records_count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_ascii_and_unicode_names() {
        let alias = *b"LONGNA~1TXT";
        for name in ["Long filename.txt", "café notes", "資料ファイル"] {
            let (records, count) = encode(name, &alias).unwrap();
            let (decoded, len) = decode(&records[..count], &alias).unwrap();
            assert_eq!(&decoded[..len as usize], name.as_bytes());
        }
    }

    #[test]
    fn round_trips_full_and_partial_lfn_slots_within_vfs_limit() {
        let alias = *b"LONGNA~1TXT";
        for name in ["1234567890123", "123456789012345678901234"] {
            let (records, count) = encode(name, &alias).unwrap();
            let (decoded, len) = decode(&records[..count], &alias).unwrap();
            assert_eq!(&decoded[..len as usize], name.as_bytes());
        }
        assert_eq!(
            encode("12345678901234567890123456", &alias),
            Err(KernelError::InvalidArgument)
        );
    }

    #[test]
    fn rejects_wrong_checksum_and_malformed_sequence() {
        let alias = *b"LONGNA~1TXT";
        let (mut records, count) = encode("Long filename", &alias).unwrap();
        let other = *b"OTHER~1 TXT";
        assert_eq!(decode(&records[..count], &other), Err(KernelError::Corrupt));
        records[0][0] ^= 1;
        assert_eq!(decode(&records[..count], &alias), Err(KernelError::Corrupt));
    }

    #[test]
    fn rejects_names_outside_bounded_vfs_capacity() {
        let alias = *b"LONGNA~1TXT";
        assert_eq!(
            encode("this filename is definitely too long", &alias),
            Err(KernelError::InvalidArgument)
        );
    }
}
