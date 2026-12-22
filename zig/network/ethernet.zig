const types = @import("types.zig");
pub const Error = error{ Truncated, InvalidAddress, UnsupportedEtherType, FrameTooLarge };
pub const header_len: usize = 14;
pub const max_frame: usize = 9014;
pub const Frame = struct { destination: types.MacAddress, source: types.MacAddress, ether_type: u16, payload: []const u8 };

fn read16(bytes: []const u8, at: usize) u16 {
    return (@as(u16, bytes[at]) << 8) | bytes[at + 1];
}
fn write16(bytes: []u8, at: usize, value: u16) void {
    bytes[at] = @truncate(value >> 8);
    bytes[at + 1] = @truncate(value);
}

pub fn parse(bytes: []const u8) Error!Frame {
    if (bytes.len < header_len) return error.Truncated;
    if (bytes.len > max_frame) return error.FrameTooLarge;
    var dst: [6]u8 = undefined;
    var src: [6]u8 = undefined;
    @memcpy(&dst, bytes[0..6]);
    @memcpy(&src, bytes[6..12]);
    const kind = read16(bytes, 12);
    if (kind < 0x0600) return error.UnsupportedEtherType;
    return .{ .destination = .{ .octets = dst }, .source = .{ .octets = src }, .ether_type = kind, .payload = bytes[header_len..] };
}

pub fn encode(dst: types.MacAddress, src: types.MacAddress, ether_type: u16, payload: []const u8, output: []u8) Error![]const u8 {
    if (output.len < header_len + payload.len) return error.Truncated;
    if (header_len + payload.len > max_frame) return error.FrameTooLarge;
    @memcpy(output[0..6], &dst.octets);
    @memcpy(output[6..12], &src.octets);
    write16(output, 12, ether_type);
    @memcpy(output[header_len .. header_len + payload.len], payload);
    return output[0 .. header_len + payload.len];
}

test "ethernet roundtrip and malformed frame rejection" {
    const t = @import("std").testing;
    const mac1 = types.MacAddress{ .octets = .{ 2, 1, 2, 3, 4, 5 } };
    const mac2 = types.MacAddress{ .octets = .{ 2, 6, 7, 8, 9, 10 } };
    var bytes: [64]u8 = undefined;
    const encoded = try encode(mac1, mac2, 0x0800, "payload", &bytes);
    const frame = try parse(encoded);
    try t.expect(types.MacAddress.eql(mac1, frame.destination));
    try t.expectEqual(@as(u16, 0x0800), frame.ether_type);
    try t.expectEqualStrings("payload", frame.payload);
    try t.expectError(error.Truncated, parse(bytes[0..8]));
}
