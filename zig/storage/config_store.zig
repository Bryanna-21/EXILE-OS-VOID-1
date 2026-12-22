const std = @import("std");
const block = @import("block.zig");

pub const Error = block.IoError || error{
    InvalidStore,
    Corrupt,
    BufferTooSmall,
    DataTooLarge,
};

const magic: u32 = 0x4e434647;
const header_bytes: usize = 16;

/// Two-slot configuration journal. Each slot occupies one device sector.
/// Atomicity requires the backend to provide atomic single-sector writes.
pub const Store = struct {
    device: *const block.Device,
    first_sector: u64,

    pub fn init(device: *const block.Device, first_sector: u64) Error!Store {
        if (device.sector_size < header_bytes + 1 or first_sector > device.sector_count or
            device.sector_count - first_sector < 2)
        {
            return error.InvalidStore;
        }
        return .{ .device = device, .first_sector = first_sector };
    }

    pub fn load(self: Store, output: []u8, scratch: []u8) Error![]const u8 {
        try self.checkScratch(scratch);
        var chosen: ?Header = null;
        var chosen_slot: u64 = 0;
        for (0..2) |slot| {
            try self.device.read(self.first_sector + @as(u64, slot), 1, scratch);
            const header = decodeHeader(scratch) orelse continue;
            const length: usize = header.length;
            if (length > scratch.len - header_bytes) continue;
            const payload = scratch[header_bytes .. header_bytes + length];
            if (crc32(payload) != header.checksum) continue;
            if (chosen == null or newer(header.generation, chosen.?.generation)) {
                chosen = header;
                chosen_slot = slot;
            }
        }
        const active = chosen orelse return error.Corrupt;
        const length: usize = active.length;
        if (length > output.len) return error.BufferTooSmall;
        try self.device.read(self.first_sector + chosen_slot, 1, scratch);
        @memcpy(output[0..length], scratch[header_bytes .. header_bytes + length]);
        return output[0..length];
    }

    pub fn save(self: Store, data: []const u8, scratch: []u8) Error!void {
        try self.checkScratch(scratch);
        if (data.len > scratch.len - header_bytes) return error.DataTooLarge;

        var current_generation: u32 = 0;
        var current_slot: ?u64 = null;
        for (0..2) |slot| {
            try self.device.read(self.first_sector + @as(u64, slot), 1, scratch);
            const header = decodeHeader(scratch) orelse continue;
            const length: usize = header.length;
            if (length > scratch.len - header_bytes) continue;
            if (crc32(scratch[header_bytes .. header_bytes + length]) != header.checksum) continue;
            if (current_slot == null or newer(header.generation, current_generation)) {
                current_generation = header.generation;
                current_slot = slot;
            }
        }

        const target: u64 = if (current_slot) |slot| 1 - slot else 0;
        @memset(scratch, 0);
        @memcpy(scratch[header_bytes .. header_bytes + data.len], data);
        encodeHeader(scratch, .{
            .generation = current_generation +% 1,
            .length = @intCast(data.len),
            .checksum = crc32(data),
        });
        try self.device.write(self.first_sector + target, 1, scratch);
    }

    fn checkScratch(self: Store, scratch: []u8) Error!void {
        if (scratch.len != @as(usize, self.device.sector_size)) return error.BufferTooSmall;
    }
};

const Header = struct {
    generation: u32,
    length: u32,
    checksum: u32,
};

fn read32(bytes: []const u8, offset: usize) u32 {
    return @as(u32, bytes[offset]) |
        (@as(u32, bytes[offset + 1]) << 8) |
        (@as(u32, bytes[offset + 2]) << 16) |
        (@as(u32, bytes[offset + 3]) << 24);
}

fn write32(bytes: []u8, offset: usize, value: u32) void {
    bytes[offset] = @truncate(value);
    bytes[offset + 1] = @truncate(value >> 8);
    bytes[offset + 2] = @truncate(value >> 16);
    bytes[offset + 3] = @truncate(value >> 24);
}

fn decodeHeader(bytes: []const u8) ?Header {
    if (bytes.len < header_bytes or read32(bytes, 0) != magic) return null;
    return .{
        .generation = read32(bytes, 4),
        .length = read32(bytes, 8),
        .checksum = read32(bytes, 12),
    };
}

fn encodeHeader(bytes: []u8, header: Header) void {
    write32(bytes, 0, magic);
    write32(bytes, 4, header.generation);
    write32(bytes, 8, header.length);
    write32(bytes, 12, header.checksum);
}

fn newer(a: u32, b: u32) bool {
    return @as(i32, @bitCast(a -% b)) > 0;
}

fn crc32(data: []const u8) u32 {
    var crc: u32 = 0xffff_ffff;
    for (data) |byte| {
        crc ^= byte;
        for (0..8) |_| {
            const mask = @as(u32, 0) -% (crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    return ~crc;
}

test "configuration journal persists and recovers the previous valid slot" {
    const testing = std.testing;
    const Fixture = struct {
        bytes: [4 * 64]u8 = [_]u8{0} ** (4 * 64),

        fn read(ctx: *anyopaque, first: u64, count: u64, output: []u8) block.IoError!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            const start: usize = @intCast(first * 64);
            const len: usize = @intCast(count * 64);
            @memcpy(output, self.bytes[start .. start + len]);
        }

        fn write(ctx: *anyopaque, first: u64, count: u64, input: []const u8) block.IoError!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            const start: usize = @intCast(first * 64);
            const len: usize = @intCast(count * 64);
            @memcpy(self.bytes[start .. start + len], input);
        }
    };

    var fixture = Fixture{};
    const device = block.Device{
        .context = &fixture,
        .sector_count = 4,
        .sector_size = 64,
        .read_fn = Fixture.read,
        .write_fn = Fixture.write,
    };
    const store = try Store.init(&device, 0);
    var scratch: [64]u8 = undefined;
    var output: [48]u8 = undefined;
    try store.save("first", &scratch);
    try store.save("second", &scratch);
    const loaded = try store.load(&output, &scratch);
    try testing.expectEqualStrings("second", loaded);

    // The newest slot is sector 1; corrupt it and retain the earlier valid generation.
    fixture.bytes[64] ^= 0xff;
    const recovered = try store.load(&output, &scratch);
    try testing.expectEqualStrings("first", recovered);
}

test "configuration journal rejects invalid geometry" {
    const testing = std.testing;
    const Fixture = struct {
        bytes: [64]u8 = [_]u8{0} ** 64,
        fn read(_: *anyopaque, _: u64, _: u64, _: []u8) block.IoError!void {
            return error.Io;
        }
        fn write(_: *anyopaque, _: u64, _: u64, _: []const u8) block.IoError!void {
            return error.Io;
        }
    };
    var fixture = Fixture{};
    const device = block.Device{
        .context = &fixture,
        .sector_count = 1,
        .sector_size = 64,
        .read_fn = Fixture.read,
        .write_fn = Fixture.write,
    };
    try testing.expectError(error.InvalidStore, Store.init(&device, 0));
}
