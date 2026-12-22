//! Validation of user-supplied buffers. A buffer is accepted only if it lies entirely
//! inside one of the ranges the calling thread is allowed to read.

pub const MAX_WRITE: u64 = 128;

pub fn range_ok(ptr: u64, len: u64, allowed: &[(u64, u64)]) -> bool {
    range_ok_limit(ptr, len, allowed, MAX_WRITE)
}

/// Validate a user buffer against one permitted mapping with an explicit operation limit.
pub fn range_ok_limit(ptr: u64, len: u64, allowed: &[(u64, u64)], limit: u64) -> bool {
    if len == 0 || len > limit {
        return false;
    }
    match ptr.checked_add(len) {
        Some(end) => allowed.iter().any(|&(lo, hi)| ptr >= lo && end <= hi),
        None => false,
    }
}
