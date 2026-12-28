const checksum = @import("checksum.zig");

pub const Error = error{
    Truncated,
    InvalidVersion,
    InvalidHeaderLength,
    InvalidTotalLength,
    BadChecksum,
    FragmentUnsupported,
    OutputTooSmall,
    PayloadTooLarge,
};

pub const Header = struct {
    header_length: usize,
    total_length: usize,
    identification: u16,
    flags_fragment: u16,
    ttl: u8,
    protocol: u8,
    source: [4]u8,
    destination: [4]u8,
    payload: []const u8,
};

fn read16(bytes: []const u8, index: usize) u16 {
    return (@as(u16, bytes[index]) << 8) | bytes[index + 1];
}

fn write16(bytes: []u8, index: usize, value: u16) void {
    bytes[index] = @truncate(value >> 8);
    bytes[index + 1] = @truncate(value);
}

pub fn encode(
    source: [4]u8,
    destination: [4]u8,
    protocol: u8,
    payload: []const u8,
    identification: u16,
    output: []u8,
) Error![]const u8 {
    const total = 20 + payload.len;
    if (total > 65535) return error.PayloadTooLarge;
    if (output.len < total) return error.OutputTooSmall;

    @memset(output[0..20], 0);
    output[0] = 0x45;
    write16(output, 2, @intCast(total));
    write16(output, 4, identification);
    write16(output, 6, 0x4000);
    output[8] = 64;
    output[9] = protocol;
    @memcpy(output[12..16], &source);
    @memcpy(output[16..20], &destination);
    write16(output, 10, checksum.internet(output[0..20]));
    @memcpy(output[20..total], payload);
    return output[0..total];
}

pub fn parse(packet: []const u8) Error!Header {
    if (packet.len < 20) return error.Truncated;
    if (packet[0] >> 4 != 4) return error.InvalidVersion;
    const ihl = @as(usize, packet[0] & 0x0f) * 4;
    if (ihl < 20 or ihl > packet.len) return error.InvalidHeaderLength;
    const total = read16(packet, 2);
    if (total < ihl or total > packet.len) return error.InvalidTotalLength;
    if (!checksum.valid(packet[0..ihl])) return error.BadChecksum;

    const frag = read16(packet, 6);
    if ((frag & 0x3fff) != 0) return error.FragmentUnsupported;
    var src: [4]u8 = undefined;
    var dst: [4]u8 = undefined;
    @memcpy(&src, packet[12..16]);
    @memcpy(&dst, packet[16..20]);
    return .{
        .header_length = ihl,
        .total_length = total,
        .identification = read16(packet, 4),
        .flags_fragment = frag,
        .ttl = packet[8],
        .protocol = packet[9],
        .source = src,
        .destination = dst,
        .payload = packet[ihl..total],
    };
}

test "IPv4 encode and parse roundtrip UDP payload" {
    const t = @import("std").testing;
    const src = [4]u8{ 192, 0, 2, 1 };
    const dst = [4]u8{ 192, 0, 2, 53 };
    var bytes: [64]u8 = undefined;
    const encoded = try encode(src, dst, 17, "datagram", 0x1234, &bytes);
    const parsed = try parse(encoded);
    try t.expectEqual(@as(u8, 17), parsed.protocol);
    try t.expectEqual(@as(u16, 0x1234), parsed.identification);
    try t.expectEqualSlices(u8, src[0..], parsed.source[0..]);
    try t.expectEqualStrings("datagram", parsed.payload);
}

test "IPv4 parser validates lengths checksum and fragmentation policy" {
    const t = @import("std").testing;
    var packet = [_]u8{ 0x45, 0, 0, 20, 0, 1, 0, 0, 64, 17, 0, 0, 192, 0, 2, 1, 198, 51, 100, 2 };
    const sum = checksum.internet(&packet);
    packet[10] = @truncate(sum >> 8);
    packet[11] = @truncate(sum);
    const parsed = try parse(&packet);
    try t.expectEqual(@as(u8, 17), parsed.protocol);
    try t.expectError(error.Truncated, parse(packet[0..10]));
    packet[6] = 0x20;
    packet[10] = 0;
    packet[11] = 0;
    const fragment_sum = checksum.internet(&packet);
    packet[10] = @truncate(fragment_sum >> 8);
    packet[11] = @truncate(fragment_sum);
    try t.expectError(error.FragmentUnsupported, parse(&packet));
}
