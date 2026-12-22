const abi = @import("abi.zig");
const syscall = @import("syscall.zig");

pub const Error = abi.Error;

/// Bounded arena over memory explicitly supplied by a process loader.
/// The current Rust kernel does not provide a heap or mmap syscall, so this
/// allocator never requests memory from the kernel and cannot grow its region.
pub const Arena = struct {
    storage: []u8,
    used: usize = 0,

    pub fn init(storage: []u8) Arena {
        return .{ .storage = storage };
    }

    pub fn allocate(self: *Arena, size: usize, alignment: usize) ?[]u8 {
        if (alignment == 0 or !std.math.isPowerOfTwo(alignment)) return null;
        const base = @intFromPtr(self.storage.ptr);
        const current = std.math.add(usize, base, self.used) catch return null;
        const aligned = std.math.add(usize, current, alignment - 1) catch return null;
        const start_addr = aligned & ~(alignment - 1);
        const start = start_addr - base;
        const end = std.math.add(usize, start, size) catch return null;
        if (end > self.storage.len) return null;
        self.used = end;
        return self.storage[start..end];
    }

    pub fn reset(self: *Arena) void {
        self.used = 0;
    }
};

const std = @import("std");

pub const Runtime = struct {
    arena: ?*Arena = null,

    pub fn init(arena: ?*Arena) Runtime {
        return .{ .arena = arena };
    }

    pub fn log(_: *Runtime, bytes: []const u8) Error!usize {
        return syscall.write(bytes);
    }

    pub fn currentTicks(_: *const Runtime) u64 {
        return syscall.ticks();
    }

    pub fn pause(_: *Runtime, ticks: u64) void {
        syscall.sleep(ticks);
    }

    pub fn cooperativeYield(_: *Runtime) void {
        syscall.yield();
    }

    pub fn allocate(self: *Runtime, size: usize, alignment: usize) ?[]u8 {
        const arena = self.arena orelse return null;
        return arena.allocate(size, alignment);
    }
};

test "arena aligns allocations and refuses exhaustion" {
    const testing = std.testing;
    var bytes: [64]u8 align(16) = undefined;
    var arena = Arena.init(&bytes);
    const first = arena.allocate(7, 8).?;
    try testing.expectEqual(@as(usize, 0), @intFromPtr(first.ptr) % 8);
    const second = arena.allocate(16, 16).?;
    try testing.expectEqual(@as(usize, 0), @intFromPtr(second.ptr) % 16);
    try testing.expect(arena.allocate(128, 8) == null);
    arena.reset();
    try testing.expect(arena.allocate(64, 1) != null);
}

test "arena rejects invalid alignment" {
    var bytes: [16]u8 = undefined;
    var arena = Arena.init(&bytes);
    try std.testing.expect(arena.allocate(1, 3) == null);
}
