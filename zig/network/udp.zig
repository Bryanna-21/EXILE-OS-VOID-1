const checksum = @import("checksum.zig");
pub const Error = error{ Truncated, InvalidLength, BadChecksum };
pub const Datagram = struct { source_port: u16, destination_port: u16, payload: []const u8 };
fn read16(b: []const u8, i: usize) u16 {
    return (@as(u16, b[i]) << 8) | b[i + 1];
}

pub fn parse(packet: []const u8, source: [4]u8, destination: [4]u8) Error!Datagram {
    if (packet.len < 8) return error.Truncated;
    const length: usize = read16(packet, 4);
    if (length < 8 or length > packet.len) return error.InvalidLength;
    const supplied = read16(packet, 6);
    if (supplied != 0) {
        var pseudo: [12]u8 = undefined;
        @memcpy(pseudo[0..4], &source);
        @memcpy(pseudo[4..8], &destination);
        pseudo[8] = 0;
        pseudo[9] = 17;
        pseudo[10] = @truncate(length >> 8);
        pseudo[11] = @truncate(length);
        var sum: u64 = 0;
        sum = accumulate(sum, &pseudo);
        sum = accumulate(sum, packet[0..length]);
        while (sum >> 16 != 0) sum = (sum & 0xffff) + (sum >> 16);
        if (@as(u16, @truncate(~sum)) != 0) return error.BadChecksum;
    }
    return .{ .source_port = read16(packet, 0), .destination_port = read16(packet, 2), .payload = packet[8..length] };
}

fn accumulate(initial: u64, bytes: []const u8) u64 {
    var sum = initial;
    var i: usize = 0;
    while (i + 1 < bytes.len) : (i += 2) sum += (@as(u16, bytes[i]) << 8) | bytes[i + 1];
    if (i < bytes.len) sum += @as(u16, bytes[i]) << 8;
    return sum;
}

test "UDP validates lengths and accepts IPv4 zero-checksum datagrams" {
    const t = @import("std").testing;
    var packet = [_]u8{ 0x04, 0xd2, 0x00, 0x35, 0, 11, 0, 0, 'd', 'n', 's' };
    const d = try parse(&packet, .{ 192, 0, 2, 1 }, .{ 192, 0, 2, 53 });
    try t.expectEqual(@as(u16, 1234), d.source_port);
    try t.expectEqualStrings("dns", d.payload);
    packet[5] = 7;
    try t.expectError(error.InvalidLength, parse(&packet, .{ 0, 0, 0, 0 }, .{ 0, 0, 0, 0 }));
}
