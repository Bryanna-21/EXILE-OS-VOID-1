pub const Error = error{ Truncated, InvalidVersion, InvalidPayloadLength, ExtensionHeadersUnsupported };
pub const Header = struct { traffic_class: u8, flow_label: u20, payload_length: u16, next_header: u8, hop_limit: u8, source: [16]u8, destination: [16]u8, payload: []const u8 };
fn read16(b: []const u8, i: usize) u16 {
    return (@as(u16, b[i]) << 8) | b[i + 1];
}
pub fn parse(packet: []const u8) Error!Header {
    if (packet.len < 40) return error.Truncated;
    if (packet[0] >> 4 != 6) return error.InvalidVersion;
    const length = read16(packet, 4);
    if (40 + @as(usize, length) > packet.len) return error.InvalidPayloadLength;
    const next = packet[6];
    if (next == 0 or next == 43 or next == 44 or next == 50 or next == 51 or next == 60) return error.ExtensionHeadersUnsupported;
    var source: [16]u8 = undefined;
    var destination: [16]u8 = undefined;
    @memcpy(&source, packet[8..24]);
    @memcpy(&destination, packet[24..40]);
    const first = (@as(u32, packet[0] & 0x0f) << 16) | (@as(u32, packet[1]) << 8) | packet[2];
    return .{ .traffic_class = (@as(u8, packet[0] & 0x0f) << 4) | (packet[1] >> 4), .flow_label = @truncate(first), .payload_length = length, .next_header = next, .hop_limit = packet[7], .source = source, .destination = destination, .payload = packet[40 .. 40 + length] };
}
test "IPv6 base header validates version and payload bounds" {
    const t = @import("std").testing;
    var packet = [_]u8{0} ** 43;
    packet[0] = 0x60;
    packet[4] = 0;
    packet[5] = 3;
    packet[6] = 17;
    packet[7] = 64;
    try t.expectEqual(@as(u8, 17), (try parse(&packet)).next_header);
    packet[0] = 0x40;
    try t.expectError(error.InvalidVersion, parse(&packet));
}
