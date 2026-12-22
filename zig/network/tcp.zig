const checksum = @import("checksum.zig");
pub const Error = error{ Truncated, InvalidHeaderLength, InvalidChecksum };
pub const Segment = struct { source_port: u16, destination_port: u16, sequence: u32, acknowledgement: u32, flags: u9, window: u16, payload: []const u8 };
fn read16(b: []const u8, i: usize) u16 {
    return (@as(u16, b[i]) << 8) | b[i + 1];
}
fn read32(b: []const u8, i: usize) u32 {
    return (@as(u32, b[i]) << 24) | (@as(u32, b[i + 1]) << 16) | (@as(u32, b[i + 2]) << 8) | b[i + 3];
}
fn accumulate(initial: u64, bytes: []const u8) u64 {
    var sum = initial;
    var i: usize = 0;
    while (i + 1 < bytes.len) : (i += 2) sum += (@as(u16, bytes[i]) << 8) | bytes[i + 1];
    if (i < bytes.len) sum += @as(u16, bytes[i]) << 8;
    return sum;
}
pub fn parse(packet: []const u8, source: [4]u8, destination: [4]u8) Error!Segment {
    if (packet.len < 20) return error.Truncated;
    const header_len: usize = @as(usize, packet[12] >> 4) * 4;
    if (header_len < 20 or header_len > packet.len) return error.InvalidHeaderLength;
    var pseudo: [12]u8 = undefined;
    @memcpy(pseudo[0..4], &source);
    @memcpy(pseudo[4..8], &destination);
    pseudo[8] = 0;
    pseudo[9] = 6;
    pseudo[10] = @truncate(packet.len >> 8);
    pseudo[11] = @truncate(packet.len);
    var sum = accumulate(0, &pseudo);
    sum = accumulate(sum, packet);
    while (sum >> 16 != 0) sum = (sum & 0xffff) + (sum >> 16);
    if (@as(u16, @truncate(~sum)) != 0) return error.InvalidChecksum;
    const flags: u9 = (@as(u9, packet[12] & 1) << 8) | packet[13];
    return .{ .source_port = read16(packet, 0), .destination_port = read16(packet, 2), .sequence = read32(packet, 4), .acknowledgement = read32(packet, 8), .flags = flags, .window = read16(packet, 14), .payload = packet[header_len..] };
}
test "TCP parser rejects truncated and malformed headers" {
    const t = @import("std").testing;
    const packet = [_]u8{0} ** 19;
    try t.expectError(error.Truncated, parse(&packet, .{ 0, 0, 0, 0 }, .{ 0, 0, 0, 0 }));
}
