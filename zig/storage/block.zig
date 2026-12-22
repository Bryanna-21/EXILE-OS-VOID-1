const std = @import("std");

/// Checked block-device contract shared by storage drivers and filesystem code.
/// The current kernel has no block-device syscall; this contract is for in-process
/// driver adapters and deterministic host fixtures until that kernel boundary exists.
pub const IoError = error{
    DeviceUnavailable,
    InvalidGeometry,
    OutOfRange,
    ReadOnly,
    BufferSize,
    Io,
};

pub const ReadFn = *const fn (context: *anyopaque, first: u64, count: u64, output: []u8) IoError!void;
pub const WriteFn = *const fn (context: *anyopaque, first: u64, count: u64, input: []const u8) IoError!void;

pub const Device = struct {
    context: *anyopaque,
    sector_count: u64,
    sector_size: u32,
    available: bool = true,
    read_only: bool = false,
    read_fn: ReadFn,
    write_fn: ?WriteFn,

    pub fn read(self: *const Device, first: u64, count: u64, output: []u8) IoError!void {
        _ = try self.validate(first, count, output.len);
        if (count == 0) return;
        if (!self.available) return error.DeviceUnavailable;
        try self.read_fn(self.context, first, count, output);
    }

    pub fn write(self: *const Device, first: u64, count: u64, input: []const u8) IoError!void {
        _ = try self.validate(first, count, input.len);
        if (count == 0) return;
        if (!self.available) return error.DeviceUnavailable;
        if (self.read_only) return error.ReadOnly;
        const writer = self.write_fn orelse return error.ReadOnly;
        try writer(self.context, first, count, input);
    }

    fn validate(self: *const Device, first: u64, count: u64, buffer_len: usize) IoError!usize {
        if (self.sector_size == 0) return error.InvalidGeometry;
        if (count == 0) {
            if (buffer_len != 0) return error.BufferSize;
            return 0;
        }
        if (first > self.sector_count or count > self.sector_count - first) {
            return error.OutOfRange;
        }
        if (count > @as(u64, std.math.maxInt(usize))) return error.InvalidGeometry;
        const bytes = std.math.mul(usize, @intCast(count), @as(usize, self.sector_size)) catch return error.InvalidGeometry;
        if (buffer_len != bytes) return error.BufferSize;
        return bytes;
    }
};

test "block device validates geometry, bounds and availability" {
    const testing = std.testing;
    const Fixture = struct {
        bytes: [4 * 16]u8 = [_]u8{0} ** (4 * 16),

        fn read(ctx: *anyopaque, first: u64, count: u64, out: []u8) IoError!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            const start: usize = @intCast(first * 16);
            const len: usize = @intCast(count * 16);
            @memcpy(out, self.bytes[start .. start + len]);
        }

        fn write(ctx: *anyopaque, first: u64, count: u64, input: []const u8) IoError!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            const start: usize = @intCast(first * 16);
            const len: usize = @intCast(count * 16);
            @memcpy(self.bytes[start .. start + len], input);
        }
    };

    var fixture = Fixture{};
    var device = Device{
        .context = &fixture,
        .sector_count = 4,
        .sector_size = 16,
        .read_fn = Fixture.read,
        .write_fn = Fixture.write,
    };
    const sector: [16]u8 = [_]u8{0x5a} ** 16;
    try device.write(2, 1, &sector);
    var output: [16]u8 = undefined;
    try device.read(2, 1, &output);
    try testing.expectEqualSlices(u8, &sector, &output);
    try testing.expectError(error.OutOfRange, device.read(4, 1, &output));
    try testing.expectError(error.BufferSize, device.read(0, 1, output[0..8]));
    device.available = false;
    try testing.expectError(error.DeviceUnavailable, device.read(0, 1, &output));
}
