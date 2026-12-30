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
pub const SYS_GETPPID: u64 = 30;
pub const SYS_MMAP: u64 = 11;
pub const SYS_MUNMAP: u64 = 12;
pub const SYS_BLOCK_READ_SECTOR: u64 = 13;
pub const SYS_BLOCK_WRITE_SECTOR: u64 = 14;
pub const SYS_FILE_OPEN: u64 = 16;
pub const SYS_FILE_READ: u64 = 17;
pub const SYS_FILE_WRITE: u64 = 18;
pub const SYS_FILE_SEEK: u64 = 19;
pub const SYS_FILE_CLOSE: u64 = 20;
pub const SYS_FILE_READ_DIR: u64 = 21;
pub const SYS_CAP_ENUM: u64 = 22;
pub const SYS_CAP_INFO: u64 = 23;
pub const SYS_CAP_CLOSE: u64 = 24;
pub const SYS_CAP_TRANSFER: u64 = 25;
pub const SYS_CAP_DEVICE_CLASS: u64 = 32;
pub const SYS_CAP_DUPLICATE: u64 = 33;
pub const SYS_TERMINATE_CHILD: u64 = 34;
pub const SYS_WAIT_NONBLOCK: u64 = 35;
pub const SYS_RECV_NONBLOCK: u64 = 36;
pub const SYS_EXEC_FILE: u64 = 37;
pub const SYS_NET_CONFIG_UPDATE: u64 = 38;
pub const DEVICE_CLASS_BLOCK: u32 = 1;
pub const DEVICE_CLASS_NETWORK: u32 = 2;
pub const DEVICE_CLASS_INPUT: u32 = 3;
pub const DEVICE_CLASS_GPU: u32 = 4;
pub const SYS_NET_CONFIG: u64 = 26;
pub const SYS_INPUT_READ: u64 = 27;
pub const SYS_NET_SEND: u64 = 28;
pub const SYS_NET_RECV: u64 = 29;
pub const SYS_GPU_PRESENT: u64 = 31;
pub const GPU_LOGICAL_WIDTH: usize = 320;
pub const GPU_LOGICAL_HEIGHT: usize = 240;
pub const GPU_FRAME_PIXELS: usize = GPU_LOGICAL_WIDTH * GPU_LOGICAL_HEIGHT;
pub const GPU_FRAME_BYTES: usize = GPU_FRAME_PIXELS * @sizeOf(u32);
pub const MAX_NETWORK_FRAME_BYTES: usize = 1518;
pub const MAX_PATH: usize = 128;
pub const MAX_FILE_BYTES: usize = 2048;
pub const MAX_FILE_NAME: usize = 24;
pub const O_RDONLY: u32 = 0;
pub const O_WRONLY: u32 = 1;
pub const O_RDWR: u32 = 2;
pub const O_CREAT: u32 = 0x40;
pub const O_TRUNC: u32 = 0x200;
pub const O_APPEND: u32 = 0x400;

pub const CAP_RIGHT_READ: u32 = 1 << 0;
pub const CAP_RIGHT_WRITE: u32 = 1 << 1;
pub const CAP_RIGHT_TRANSFER: u32 = 1 << 2;
pub const CAP_RIGHT_CONTROL: u32 = 1 << 3;
pub const CAP_OBJECT_CHANNEL: u32 = 1;
pub const CAP_OBJECT_EVENT: u32 = 2;
pub const CAP_OBJECT_FILE: u32 = 3;
pub const CAP_OBJECT_DEVICE: u32 = 4;
pub const CAP_OBJECT_PROCESS: u32 = 5;

pub const FileIoRequest = extern struct { buffer: u64, length: u64 };
pub const CapabilityInfo = extern struct { handle: u64, rights: u32, object_type: u32 };
pub const CapabilityTransfer = extern struct { target_pid: u64, rights: u32, reserved: u32 };
pub const NetworkConfig = extern struct { address: [4]u8, prefix: u8, reserved: [3]u8, gateway: [4]u8, dns: [4]u8, mac: [6]u8, reserved_tail: [2]u8, lease_seconds: u32, server: [4]u8 };
pub const InputEvent = extern struct { device_id: u32, event_type: u16, code: u16, value: u32 };
pub const DirectoryEntry = extern struct { name: [MAX_FILE_NAME]u8, name_len: u8, reserved: [3]u8, size: u32 };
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
    try std.testing.expectEqual(@as(u64, 30), SYS_GETPPID);
    try std.testing.expectEqual(@as(u64, 11), SYS_MMAP);
    try std.testing.expectEqual(@as(u64, 12), SYS_MUNMAP);
    try std.testing.expectEqual(@as(u64, 13), SYS_BLOCK_READ_SECTOR);
    try std.testing.expectEqual(@as(u64, 14), SYS_BLOCK_WRITE_SECTOR);
    try std.testing.expectEqual(@as(u64, 16), SYS_FILE_OPEN);
    try std.testing.expectEqual(@as(u64, 17), SYS_FILE_READ);
    try std.testing.expectEqual(@as(u64, 18), SYS_FILE_WRITE);
    try std.testing.expectEqual(@as(u64, 19), SYS_FILE_SEEK);
    try std.testing.expectEqual(@as(u64, 20), SYS_FILE_CLOSE);
    try std.testing.expectEqual(@as(u64, 21), SYS_FILE_READ_DIR);
    try std.testing.expectEqual(@as(u64, 22), SYS_CAP_ENUM);
    try std.testing.expectEqual(@as(u64, 23), SYS_CAP_INFO);
    try std.testing.expectEqual(@as(u64, 24), SYS_CAP_CLOSE);
    try std.testing.expectEqual(@as(u64, 25), SYS_CAP_TRANSFER);
    try std.testing.expectEqual(@as(u64, 32), SYS_CAP_DEVICE_CLASS);
    try std.testing.expectEqual(@as(u64, 33), SYS_CAP_DUPLICATE);
    try std.testing.expectEqual(@as(u64, 34), SYS_TERMINATE_CHILD);
    try std.testing.expectEqual(@as(u64, 35), SYS_WAIT_NONBLOCK);
    try std.testing.expectEqual(@as(u64, 36), SYS_RECV_NONBLOCK);
    try std.testing.expectEqual(@as(u64, 37), SYS_EXEC_FILE);
    try std.testing.expectEqual(@as(u64, 38), SYS_NET_CONFIG_UPDATE);
    try std.testing.expectEqual(@as(u64, 26), SYS_NET_CONFIG);
    try std.testing.expectEqual(@as(u64, 27), SYS_INPUT_READ);
    try std.testing.expectEqual(@as(u64, 28), SYS_NET_SEND);
    try std.testing.expectEqual(@as(u64, 29), SYS_NET_RECV);
    try std.testing.expectEqual(@as(u64, 31), SYS_GPU_PRESENT);
    try std.testing.expectEqual(@as(usize, 320), GPU_LOGICAL_WIDTH);
    try std.testing.expectEqual(@as(usize, 240), GPU_LOGICAL_HEIGHT);
    try std.testing.expectEqual(@as(usize, 307200), GPU_FRAME_BYTES);
    try std.testing.expectEqual(@as(usize, 1518), MAX_NETWORK_FRAME_BYTES);
    try std.testing.expectEqual(@as(usize, 16), @sizeOf(FileIoRequest));
    try std.testing.expectEqual(@as(usize, 16), @sizeOf(CapabilityInfo));
    try std.testing.expectEqual(@as(usize, 16), @sizeOf(CapabilityTransfer));
    try std.testing.expectEqual(@as(usize, 32), @sizeOf(NetworkConfig));
    try std.testing.expectEqual(@as(usize, 12), @sizeOf(InputEvent));
    try std.testing.expectEqual(@as(usize, 32), @sizeOf(DirectoryEntry));
    try std.testing.expectEqual(@as(usize, 512), BLOCK_SECTOR_BYTES);
    try std.testing.expectEqual(@as(usize, 128), MAX_WRITE);
}

test "kernel error sentinel is decoded" {
    const std = @import("std");
    try std.testing.expectError(error.KernelRejected, decode(ERR));
    try std.testing.expectEqual(@as(u64, 7), try decode(7));
}
