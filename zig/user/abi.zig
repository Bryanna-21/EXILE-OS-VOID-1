/// ABI currently implemented by the Rust kernel (src/kernel.rs).
/// Keep these values synchronized with the kernel's SYS_* constants.
pub const version: u32 = 1;
pub const SYS_ABI_VERSION: u64 = 0;
pub const SYS_YIELD: u64 = 1;
pub const SYS_SLEEP: u64 = 2;
pub const SYS_EXIT: u64 = 3;
pub const SYS_TICKS: u64 = 4;
pub const SYS_WRITE: u64 = 5;
pub const SYS_SPAWN: u64 = 6;
pub const SYS_WAIT: u64 = 7;
pub const SYS_SEND: u64 = 8;
pub const SYS_RECV: u64 = 9;
pub const SYS_GETPID: u64 = 10;
pub const SYS_MMAP: u64 = 11;
pub const SYS_MUNMAP: u64 = 12;
pub const SYS_BLOCK_READ_SECTOR: u64 = 13;
pub const SYS_BLOCK_WRITE_SECTOR: u64 = 14;
pub const BLOCK_SECTOR_BYTES: usize = 512;
pub const ERR: u64 = 0xffff_ffff_ffff_ffff;
pub const MAX_WRITE: usize = 128;

pub const IpcMessage = extern struct {
    len: u32,
    bytes: [64]u8,
};

pub const Error = error{
    InvalidLength,
    KernelRejected,
};

pub fn decode(result: u64) Error!u64 {
    if (result == ERR) return error.KernelRejected;
    return result;
}

test "kernel ABI syscall numbers remain stable" {
    const std = @import("std");
    try std.testing.expectEqual(@as(u64, 1), SYS_YIELD);
    try std.testing.expectEqual(@as(u64, 2), SYS_SLEEP);
    try std.testing.expectEqual(@as(u64, 3), SYS_EXIT);
    try std.testing.expectEqual(@as(u64, 4), SYS_TICKS);
    try std.testing.expectEqual(@as(u64, 5), SYS_WRITE);
    try std.testing.expectEqual(@as(u64, 0), SYS_ABI_VERSION);
    try std.testing.expectEqual(@as(u64, 6), SYS_SPAWN);
    try std.testing.expectEqual(@as(u64, 7), SYS_WAIT);
    try std.testing.expectEqual(@as(u64, 8), SYS_SEND);
    try std.testing.expectEqual(@as(u64, 9), SYS_RECV);
    try std.testing.expectEqual(@as(u64, 10), SYS_GETPID);
    try std.testing.expectEqual(@as(u64, 11), SYS_MMAP);
    try std.testing.expectEqual(@as(u64, 12), SYS_MUNMAP);
    try std.testing.expectEqual(@as(u64, 13), SYS_BLOCK_READ_SECTOR);
    try std.testing.expectEqual(@as(u64, 14), SYS_BLOCK_WRITE_SECTOR);
    try std.testing.expectEqual(@as(usize, 512), BLOCK_SECTOR_BYTES);
    try std.testing.expectEqual(@as(usize, 128), MAX_WRITE);
}

test "kernel error sentinel is decoded" {
    const std = @import("std");
    try std.testing.expectError(error.KernelRejected, decode(ERR));
    try std.testing.expectEqual(@as(u64, 7), try decode(7));
}
