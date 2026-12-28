pub const Error = error{ Truncated, InvalidLength, BadChecksum, OutputTooSmall, PayloadTooLarge };

pub const Datagram = struct {
    source_port: u16,
    destination_port: u16,
    payload: []const u8,
};

fn read16(bytes: []const u8, index: usize) u16 {
    return (@as(u16, bytes[index]) << 8) | bytes[index + 1];
}

fn write16(bytes: []u8, index: usize, value: u16) void {
    bytes[index] = @truncate(value >> 8);
    bytes[index + 1] = @truncate(value);
}

fn accumulate(initial: u64, bytes: []const u8) u64 {
    var sum = initial;
    var index: usize = 0;
    while (index + 1 < bytes.len) : (index += 2) {
        sum += (@as(u16, bytes[index]) << 8) | bytes[index + 1];
    }
    if (index < bytes.len) {
        sum += @as(u16, bytes[index]) << 8;
    }
    return sum;
}

fn checksum(source: [4]u8, destination: [4]u8, datagram: []const u8) u16 {
    var pseudo: [12]u8 = undefined;
    @memcpy(pseudo[0..4], &source);
    @memcpy(pseudo[4..8], &destination);
    pseudo[8] = 0;
    pseudo[9] = 17;
    pseudo[10] = @truncate(datagram.len >> 8);
    pseudo[11] = @truncate(datagram.len);

    var sum = accumulate(0, &pseudo);
    sum = accumulate(sum, datagram);
    while (sum >> 16 != 0) {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    return ~@as(u16, @truncate(sum));
}

pub fn encode(
    source_port: u16,
    destination_port: u16,
    payload: []const u8,
    source: [4]u8,
    destination: [4]u8,
    output: []u8,
) Error![]const u8 {
    const length = 8 + payload.len;
    if (length > 65535) return error.PayloadTooLarge;
    if (output.len < length) return error.OutputTooSmall;

    write16(output, 0, source_port);
    write16(output, 2, destination_port);
    write16(output, 4, @intCast(length));
    write16(output, 6, 0);
    @memcpy(output[8..length], payload);

    var sum = checksum(source, destination, output[0..length]);
    if (sum == 0) sum = 0xffff;
    write16(output, 6, sum);
    return output[0..length];
}

/// Encode an IPv4 UDP datagram with the checksum field set to zero.
/// A zero UDP checksum is permitted by IPv4 and is useful as a bounded retry fallback.
pub fn encodeNoChecksum(
    source_port: u16,
    destination_port: u16,
    payload: []const u8,
    output: []u8,
) Error![]const u8 {
    const length = 8 + payload.len;
    if (length > 65535) return error.PayloadTooLarge;
    if (output.len < length) return error.OutputTooSmall;

    write16(output, 0, source_port);
    write16(output, 2, destination_port);
    write16(output, 4, @intCast(length));
    write16(output, 6, 0);
    @memcpy(output[8..length], payload);
    return output[0..length];
}

pub fn parse(packet: []const u8, source: [4]u8, destination: [4]u8) Error!Datagram {
    if (packet.len < 8) return error.Truncated;
    const length: usize = read16(packet, 4);
    if (length < 8 or length > packet.len) return error.InvalidLength;

    const supplied = read16(packet, 6);
    if (supplied != 0 and checksum(source, destination, packet[0..length]) != 0) {
        return error.BadChecksum;
    }
    return .{
        .source_port = read16(packet, 0),
        .destination_port = read16(packet, 2),
        .payload = packet[8..length],
    };
}

test "UDP encode and parse preserve ports and payload with checksum" {
    const t = @import("std").testing;
    const src = [4]u8{ 192, 0, 2, 1 };
    const dst = [4]u8{ 192, 0, 2, 53 };
    var bytes: [64]u8 = undefined;
    const encoded = try encode(53000, 53, "dns", src, dst, &bytes);
    const parsed = try parse(encoded, src, dst);
    try t.expectEqual(@as(u16, 53000), parsed.source_port);
    try t.expectEqual(@as(u16, 53), parsed.destination_port);
    try t.expectEqualStrings("dns", parsed.payload);
    bytes[8] ^= 1;
    try t.expectError(error.BadChecksum, parse(encoded, src, dst));
}

test "UDP encoder can explicitly produce an IPv4 zero-checksum datagram" {
    const t = @import("std").testing;
    var bytes: [64]u8 = undefined;
    const encoded = try encodeNoChecksum(53000, 53, "dns", &bytes);
    try t.expectEqual(@as(u16, 0), read16(encoded, 6));
    const parsed = try parse(encoded, .{ 192, 0, 2, 1 }, .{ 192, 0, 2, 53 });
    try t.expectEqualStrings("dns", parsed.payload);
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
