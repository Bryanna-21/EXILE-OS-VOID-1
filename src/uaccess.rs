//! Validation of user-supplied buffers. A buffer is accepted only if it lies entirely
//! inside one of the ranges the calling thread is allowed to read.

pub const MAX_WRITE: u64 = 128;

pub fn range_ok(ptr: u64, len: u64, allowed: &[(u64, u64)]) -> bool {
    if len == 0 || len > MAX_WRITE {
        return false;
    }
    match ptr.checked_add(len) {
        Some(end) => allowed.iter().any(|&(lo, hi)| ptr >= lo && end <= hi),
        None => false,
    }
}
