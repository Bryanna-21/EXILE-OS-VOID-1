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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_limit_accepts_sector_sized_user_buffers() {
        let allowed = [(0x1000u64, 0x2000u64)];
        assert!(range_ok_limit(0x1000, 512, &allowed, 512));
        assert!(!range_ok_limit(0x1000, 513, &allowed, 512));
        assert!(!range_ok_limit(0x1f00, 512, &allowed, 512));
        assert!(!range_ok(0x1000, 512, &allowed));
    }
}
