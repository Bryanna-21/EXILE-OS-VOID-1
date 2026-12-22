const manifest_mod = @import("manifest.zig");
pub const Error = error{ Truncated, BadMagic, UnsupportedVersion, InvalidLengths, ChecksumMismatch, InvalidManifest };
pub const header_size: usize = 16;
pub const Package = struct { manifest: manifest_mod.Manifest, payload: []const u8 };
fn read16(b: []const u8, i: usize) u16 {
    return (@as(u16, b[i]) << 8) | b[i + 1];
}
fn read32(b: []const u8, i: usize) u32 {
    return (@as(u32, b[i]) << 24) | (@as(u32, b[i + 1]) << 16) | (@as(u32, b[i + 2]) << 8) | b[i + 3];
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
pub fn validate(bytes: []const u8) Error!Package {
    if (bytes.len < header_size) return error.Truncated;
    if (!@import("std").mem.eql(u8, bytes[0..8], "NBLPKG1\x00")) return error.BadMagic;
    if (read16(bytes, 8) != 1) return error.UnsupportedVersion;
    const manifest_len: usize = read16(bytes, 10);
    const payload_len: usize = read32(bytes, 12);
    if (manifest_len == 0 or manifest_len > 1024 or payload_len > 16 * 1024 * 1024) return error.InvalidLengths;
    const payload_start = header_size + manifest_len;
    if (payload_start > bytes.len or payload_len != bytes.len - payload_start) return error.InvalidLengths;
    const manifest = manifest_mod.parse(bytes[header_size..payload_start]) catch return error.InvalidManifest;
    const payload = bytes[payload_start..];
    // Payload CRC is stored in a trailer so lengths remain independently checkable.
    if (payload.len < 4) return error.Truncated;
    const content = payload[0 .. payload.len - 4];
    const supplied = read32(payload, payload.len - 4);
    if (crc32(content) != supplied) return error.ChecksumMismatch;
    return .{ .manifest = manifest, .payload = content };
}
test "package validation checks header, metadata and payload checksum" {
    const t = @import("std").testing;
    const manifest = "id=org.nebula.demo\nname=Demo\nversion=1.0.0\nexecutable=/apps/demo.elf\n";
    var bytes: [16 + manifest.len + 7]u8 = undefined;
    @memcpy(bytes[0..8], "NBLPKG1\x00");
    bytes[8] = 0;
    bytes[9] = 1;
    bytes[10] = 0;
    bytes[11] = manifest.len;
    bytes[12] = 0;
    bytes[13] = 0;
    bytes[14] = 0;
    bytes[15] = 7;
    @memcpy(bytes[16 .. 16 + manifest.len], manifest);
    @memcpy(bytes[16 + manifest.len ..][0..3], "ELF");
    const sum = crc32("ELF");
    const trailer = bytes.len - 4;
    bytes[trailer] = @truncate(sum >> 24);
    bytes[trailer + 1] = @truncate(sum >> 16);
    bytes[trailer + 2] = @truncate(sum >> 8);
    bytes[trailer + 3] = @truncate(sum);
    const parsed = try validate(&bytes);
    try t.expectEqualStrings("ELF", parsed.payload);
    bytes[trailer] ^= 1;
    try t.expectError(error.ChecksumMismatch, validate(&bytes));
}
