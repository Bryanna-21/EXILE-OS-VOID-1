const std = @import("std");

pub const Error = error{
    Truncated,
    InvalidHeader,
    InvalidName,
    CompressionLoop,
    UnsupportedRecord,
    CapacityExceeded,
    OutputTooSmall,
    InvalidLabel,
};

pub const max_answers: usize = 16;

pub const Answer = struct {
    name: []const u8,
    address: [4]u8,
    ttl: u32,
};

pub const Response = struct {
    id: u16,
    flags: u16,
    answers: [max_answers]Answer,
    answer_count: usize,
};

fn read16(bytes: []const u8, index: usize) u16 {
    return (@as(u16, bytes[index]) << 8) | bytes[index + 1];
}

fn read32(bytes: []const u8, index: usize) u32 {
    return (@as(u32, bytes[index]) << 24) |
        (@as(u32, bytes[index + 1]) << 16) |
        (@as(u32, bytes[index + 2]) << 8) |
        bytes[index + 3];
}

fn write16(bytes: []u8, index: usize, value: u16) void {
    bytes[index] = @truncate(value >> 8);
    bytes[index + 1] = @truncate(value);
}

pub fn buildAQuery(id: u16, hostname: []const u8, output: []u8) Error![]const u8 {
    if (output.len < 17) return error.OutputTooSmall;
    write16(output, 0, id);
    write16(output, 2, 0x0100);
    write16(output, 4, 1);
    write16(output, 6, 0);
    write16(output, 8, 0);
    write16(output, 10, 0);

    var pos: usize = 12;
    var start: usize = 0;
    while (start < hostname.len) {
        const end = std.mem.indexOfScalarPos(u8, hostname, start, '.') orelse hostname.len;
        const length = end - start;
        if (length == 0 or length > 63 or pos + length + 1 > output.len) {
            return error.InvalidLabel;
        }
        output[pos] = @intCast(length);
        pos += 1;
        @memcpy(output[pos .. pos + length], hostname[start..end]);
        pos += length;
        start = end + 1;
    }
    if (hostname.len == 0 or hostname[hostname.len - 1] == '.') return error.InvalidName;
    if (pos + 5 > output.len) return error.OutputTooSmall;
    output[pos] = 0;
    pos += 1;
    write16(output, pos, 1);
    pos += 2;
    write16(output, pos, 1);
    pos += 2;
    return output[0..pos];
}

fn skipName(packet: []const u8, start: usize) Error!usize {
    var pos = start;
    var jumps: usize = 0;
    while (true) {
        if (pos >= packet.len) return error.Truncated;
        const n = packet[pos];
        if (n == 0) return pos + 1;
        if ((n & 0xc0) == 0xc0) {
            if (pos + 1 >= packet.len) return error.Truncated;
            const target = (@as(usize, n & 0x3f) << 8) | packet[pos + 1];
            if (target >= packet.len or target >= pos or jumps == 16) return error.CompressionLoop;
            return pos + 2;
        }
        if ((n & 0xc0) != 0 or n > 63) return error.InvalidName;
        pos += 1;
        if (n > packet.len - pos) return error.Truncated;
        pos += n;
        jumps += 1;
        if (jumps > 127) return error.InvalidName;
    }
}

pub fn parseAResponse(packet: []const u8, expected_id: u16) Error!Response {
    if (packet.len < 12) return error.Truncated;
    const id = read16(packet, 0);
    const flags = read16(packet, 2);
    const questions = read16(packet, 4);
    const answers_count = read16(packet, 6);
    if (id != expected_id or (flags & 0x8000) == 0 or (flags & 0x0200) != 0 or
        (flags & 0x7800) != 0 or (flags & 0x000f) != 0 or questions != 1)
    {
        return error.InvalidHeader;
    }

    var pos = try skipName(packet, 12);
    if (pos + 4 > packet.len) return error.Truncated;
    pos += 4;
    var response = Response{
        .id = id,
        .flags = flags,
        .answers = undefined,
        .answer_count = 0,
    };
    var i: usize = 0;
    while (i < answers_count) : (i += 1) {
        pos = try skipName(packet, pos);
        if (pos + 10 > packet.len) return error.Truncated;
        const kind = read16(packet, pos);
        const class = read16(packet, pos + 2);
        const ttl = read32(packet, pos + 4);
        const length = read16(packet, pos + 8);
        pos += 10;
        if (length > packet.len - pos) return error.Truncated;
        if (kind == 1 and class == 1 and length == 4) {
            if (response.answer_count == max_answers) return error.CapacityExceeded;
            var address: [4]u8 = undefined;
            @memcpy(&address, packet[pos .. pos + 4]);
            response.answers[response.answer_count] = .{
                .name = "",
                .address = address,
                .ttl = ttl,
            };
            response.answer_count += 1;
        }
        pos += length;
    }
    return response;
}

test "DNS query builder encodes one A question" {
    const t = @import("std").testing;
    var bytes: [128]u8 = undefined;
    const query = try buildAQuery(0x1234, "example.com", &bytes);
    try t.expectEqual(@as(u16, 0x1234), read16(query, 0));
    try t.expectEqual(@as(u16, 1), read16(query, 4));
    const expected = [_]u8{ 7, 'e', 'x', 'a', 'm', 'p', 'l', 'e', 3, 'c', 'o', 'm', 0, 0, 1, 0, 1 };
    try t.expectEqualSlices(u8, &expected, query[12..]);
    try t.expectError(error.InvalidLabel, buildAQuery(1, "bad..name", &bytes));
}

test "DNS parser accepts bounded A answers and rejects mismatched IDs" {
    const t = @import("std").testing;
    const packet = [_]u8{
        0x12, 0x34, 0x81, 0x80, 0,  1, 0, 1,    0,    0,   0, 0,
        1,    'a',  0,    0,    1,  0, 1, 0xc0, 0x0c, 0,   1, 0,
        1,    0,    0,    0,    60, 0, 4, 203,  0,    113, 7,
    };
    const result = try parseAResponse(&packet, 0x1234);
    try t.expectEqual(@as(usize, 1), result.answer_count);
    try t.expectEqualSlices(u8, &.{ 203, 0, 113, 7 }, &result.answers[0].address);
    try t.expectError(error.InvalidHeader, parseAResponse(&packet, 0x9999));
}
