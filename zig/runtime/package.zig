const std = @import("std");
const manifest_mod = @import("manifest.zig");
const Ed25519 = std.crypto.sign.Ed25519;
pub const Error = error{ Truncated, BadMagic, UnsupportedVersion, InvalidLengths, ChecksumMismatch, InvalidManifest, InvalidPublicKey, InvalidSignature, InvalidExecutable };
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

fn read16le(bytes: []const u8, index: usize) u16 {
    return @as(u16, bytes[index]) | (@as(u16, bytes[index + 1]) << 8);
}

fn read32le(bytes: []const u8, index: usize) u32 {
    return @as(u32, bytes[index]) |
        (@as(u32, bytes[index + 1]) << 8) |
        (@as(u32, bytes[index + 2]) << 16) |
        (@as(u32, bytes[index + 3]) << 24);
}

pub const signature_size: usize = 64;
const signed_magic = "NBLPKG2\x00";
pub const signature_domain = "NEBULA-PACKAGE-V2\x00";

fn validateElf(payload: []const u8, expected_machine: u16) Error!void {
    if (payload.len < 24 or !std.mem.eql(u8, payload[0..4], "\x7fELF") or
        payload[5] != 1 or payload[6] != 1 or read16le(payload, 16) != 2 or
        read32le(payload, 20) != 1)
    {
        return error.InvalidExecutable;
    }
    const class = payload[4];
    const machine = read16le(payload, 18);
    if ((class != 1 and class != 2) or machine != expected_machine or
        (class == 2 and expected_machine != 183) or
        (class == 1 and expected_machine != 40))
    {
        return error.InvalidExecutable;
    }
}

/// Validate a version-2 package with an Ed25519 publisher signature.
/// The caller supplies a public key from its trusted release-key policy.
/// The signature covers the domain separator, complete header, manifest,
/// executable bytes and payload CRC; CRC is corruption detection, not trust.
pub fn validateSigned(
    bytes: []const u8,
    trusted_public_key: [32]u8,
    expected_machine: u16,
) Error!Package {
    if (bytes.len < header_size + signature_size + 4) return error.Truncated;
    if (!std.mem.eql(u8, bytes[0..8], signed_magic)) return error.BadMagic;
    if (read16(bytes, 8) != 2) return error.UnsupportedVersion;
    const manifest_len: usize = read16(bytes, 10);
    const executable_len: usize = read32(bytes, 12);
    if (manifest_len == 0 or manifest_len > 1024 or executable_len == 0 or
        executable_len > 16 * 1024 * 1024)
    {
        return error.InvalidLengths;
    }
    const manifest_start = header_size;
    const executable_start = manifest_start + manifest_len;
    const crc_offset = executable_start + executable_len;
    const signature_offset = crc_offset + 4;
    const expected_total = signature_offset + signature_size;
    if (expected_total != bytes.len or executable_start > bytes.len or
        crc_offset > bytes.len or signature_offset > bytes.len)
    {
        return error.InvalidLengths;
    }

    const manifest = manifest_mod.parse(bytes[manifest_start..executable_start]) catch
        return error.InvalidManifest;
    const executable = bytes[executable_start..crc_offset];
    if (crc32(executable) != read32(bytes, crc_offset)) return error.ChecksumMismatch;
    try validateElf(executable, expected_machine);

    const public_key = Ed25519.PublicKey.fromBytes(trusted_public_key) catch
        return error.InvalidPublicKey;
    var signature_bytes: [signature_size]u8 = undefined;
    @memcpy(&signature_bytes, bytes[signature_offset..]);
    const signature = Ed25519.Signature.fromBytes(signature_bytes);
    var verifier = signature.verifier(public_key) catch return error.InvalidSignature;
    verifier.update(signature_domain);
    verifier.update(bytes[0..signature_offset]);
    verifier.verify() catch return error.InvalidSignature;

    return .{ .manifest = manifest, .payload = executable };
}

test "signed package authenticates metadata and executable for the selected architecture" {
    const t = std.testing;
    const manifest = "id=org.nebula.signed\nname=Signed\nversion=1.0.0\nexecutable=/apps/signed.elf\n";
    var executable = [_]u8{0} ** 28;
    @memcpy(executable[0..4], "\x7fELF");
    executable[4] = 2;
    executable[5] = 1;
    executable[6] = 1;
    executable[16] = 2;
    executable[18] = 183;
    executable[20] = 1;

    const seed = [_]u8{0x42} ** Ed25519.KeyPair.seed_length;
    const key_pair = try Ed25519.KeyPair.create(seed);
    const total = header_size + manifest.len + executable.len + 4 + signature_size;
    var bytes: [total]u8 = undefined;
    @memcpy(bytes[0..8], signed_magic);
    bytes[8] = 0;
    bytes[9] = 2;
    bytes[10] = @truncate(manifest.len >> 8);
    bytes[11] = @truncate(manifest.len);
    bytes[12] = 0;
    bytes[13] = 0;
    bytes[14] = 0;
    bytes[15] = @truncate(executable.len);
    @memcpy(bytes[header_size .. header_size + manifest.len], manifest);
    const executable_start = header_size + manifest.len;
    @memcpy(bytes[executable_start .. executable_start + executable.len], &executable);
    const crc_offset = executable_start + executable.len;
    const sum = crc32(&executable);
    bytes[crc_offset] = @truncate(sum >> 24);
    bytes[crc_offset + 1] = @truncate(sum >> 16);
    bytes[crc_offset + 2] = @truncate(sum >> 8);
    bytes[crc_offset + 3] = @truncate(sum);
    const signature_offset = crc_offset + 4;
    var signed_message: [signature_domain.len + signature_offset]u8 = undefined;
    @memcpy(signed_message[0..signature_domain.len], signature_domain);
    @memcpy(signed_message[signature_domain.len..], bytes[0..signature_offset]);
    const signature = try key_pair.sign(&signed_message, null);
    const encoded_signature = signature.toBytes();
    @memcpy(bytes[signature_offset..], &encoded_signature);

    const parsed = try validateSigned(&bytes, key_pair.public_key.toBytes(), 183);
    const wrong_seed = [_]u8{0x43} ** Ed25519.KeyPair.seed_length;
    const wrong_key = try Ed25519.KeyPair.create(wrong_seed);
    try t.expectError(
        error.InvalidSignature,
        validateSigned(&bytes, wrong_key.public_key.toBytes(), 183),
    );
    try t.expectEqualStrings("org.nebula.signed", parsed.manifest.idSlice());
    try t.expectEqualSlices(u8, &executable, parsed.payload);
    try t.expectError(
        error.InvalidExecutable,
        validateSigned(&bytes, key_pair.public_key.toBytes(), 40),
    );

    // Recompute the non-authenticating CRC after payload tampering: Ed25519
    // must still reject the altered executable because the signature covers it.
    var tampered = bytes;
    tampered[executable_start + 24] ^= 1;
    const tampered_crc = crc32(tampered[executable_start..crc_offset]);
    tampered[crc_offset] = @truncate(tampered_crc >> 24);
    tampered[crc_offset + 1] = @truncate(tampered_crc >> 16);
    tampered[crc_offset + 2] = @truncate(tampered_crc >> 8);
    tampered[crc_offset + 3] = @truncate(tampered_crc);
    try t.expectError(
        error.InvalidSignature,
        validateSigned(&tampered, key_pair.public_key.toBytes(), 183),
    );

    const signed_name_offset = header_size + "id=org.nebula.signed\nname=".len;
    bytes[signed_name_offset] ^= 1;
    try t.expectError(
        error.InvalidSignature,
        validateSigned(&bytes, key_pair.public_key.toBytes(), 183),
    );
}
