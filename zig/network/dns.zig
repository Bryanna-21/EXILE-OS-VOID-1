pub const Error = error{ Truncated, InvalidHeader, InvalidName, CompressionLoop, UnsupportedRecord, CapacityExceeded };
pub const max_answers: usize = 16;
pub const Answer = struct { name: []const u8, address: [4]u8, ttl: u32 };
pub const Response = struct { id: u16, flags: u16, answers: [max_answers]Answer, answer_count: usize };
fn read16(b: []const u8, i: usize) u16 {
    return (@as(u16, b[i]) << 8) | b[i + 1];
}
fn read32(b: []const u8, i: usize) u32 {
    return (@as(u32, b[i]) << 24) | (@as(u32, b[i + 1]) << 16) | (@as(u32, b[i + 2]) << 8) | b[i + 3];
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
    if (id != expected_id or (flags & 0x8000) == 0 or (flags & 0x0200) != 0 or questions != 1) return error.InvalidHeader;
    var pos = try skipName(packet, 12);
    if (pos + 4 > packet.len) return error.Truncated;
    pos += 4;
    var response = Response{ .id = id, .flags = flags, .answers = undefined, .answer_count = 0 };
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
            response.answers[response.answer_count] = .{ .name = "", .address = address, .ttl = ttl };
            response.answer_count += 1;
        }
        pos += length;
    }
    return response;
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
