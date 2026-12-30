const std = @import("std");
const storage = @import("persistent_store.zig");
const package_mod = @import("package.zig");
const installer = @import("installer.zig");
const Ed25519 = std.crypto.sign.Ed25519;

pub const max_keys: usize = 16;
pub const max_bundle_bytes: usize = 16 + max_keys * 32 + 64;
const magic = "NBLKEY1\x00";
const domain = "NEBULA-TRUST-BUNDLE-V1\x00";
const paths = [_][]const u8{ "/nebula-trust-a.bin", "/nebula-trust-b.bin" };
const O_RDONLY: u32 = 0;
const O_CREATE_TRUNC_RDWR: u32 = 0x40 | 2 | 0x200;

pub const Error = error{
    InvalidBundle,
    InvalidRootKey,
    InvalidSignature,
    Io,
    NoTrustedKeys,
};

pub const Keyring = struct {
    generation: u32,
    keys: [max_keys][32]u8,
    count: usize,

    pub fn validatePackage(
        self: *const Keyring,
        bytes: []const u8,
        expected_machine: u16,
    ) package_mod.Error!package_mod.Package {
        for (self.keys[0..self.count]) |key| {
            if (package_mod.validateSigned(bytes, key, expected_machine)) |parsed| {
                return parsed;
            } else |_| {}
        }
        return error.InvalidSignature;
    }

    pub fn installPackage(
        self: *const Keyring,
        bytes: []const u8,
        expected_machine: u16,
        backend: ?installer.Backend,
    ) installer.Error!installer.InstallResult {
        for (self.keys[0..self.count]) |key| {
            const result = installer.install(bytes, key, expected_machine, backend);
            if (result) |installed| return installed else |err| {
                if (err != error.InvalidPackage) return err;
            }
        }
        return error.InvalidPackage;
    }
};

/// A trust bundle is authorized by an offline root signing key. Publisher
/// private keys are never embedded in the OS; only their public keys persist.
pub fn validateBundle(bytes: []const u8, root_public_key: [32]u8) Error!Keyring {
    if (bytes.len < 16 + 32 + 64 or bytes.len > max_bundle_bytes or
        !std.mem.eql(u8, bytes[0..8], magic) or read16(bytes, 8) != 1)
    {
        return error.InvalidBundle;
    }
    const generation = read32(bytes, 10);
    const count: usize = read16(bytes, 14);
    if (count == 0 or count > max_keys or bytes.len != 16 + count * 32 + 64) {
        return error.InvalidBundle;
    }
    const public_key = Ed25519.PublicKey.fromBytes(root_public_key) catch return error.InvalidRootKey;
    var signature_bytes: [64]u8 = undefined;
    @memcpy(&signature_bytes, bytes[bytes.len - 64 ..]);
    const signature = Ed25519.Signature.fromBytes(signature_bytes);
    var verifier = signature.verifier(public_key) catch return error.InvalidSignature;
    verifier.update(domain);
    verifier.update(bytes[0 .. bytes.len - 64]);
    verifier.verify() catch return error.InvalidSignature;

    var keyring = Keyring{
        .generation = generation,
        .keys = [_][32]u8{[_]u8{0} ** 32} ** max_keys,
        .count = count,
    };
    for (0..count) |index| {
        const start = 16 + index * 32;
        @memcpy(&keyring.keys[index], bytes[start .. start + 32]);
        _ = Ed25519.PublicKey.fromBytes(keyring.keys[index]) catch return error.InvalidBundle;
        for (0..index) |previous| {
            if (std.mem.eql(u8, &keyring.keys[previous], &keyring.keys[index])) return error.InvalidBundle;
        }
    }
    return keyring;
}

/// Load either valid slot and choose the newest root-authenticated generation.
pub fn load(io: storage.Io, root_public_key: [32]u8) Error!Keyring {
    var selected: ?Keyring = null;
    for (paths) |path| {
        var bytes: [max_bundle_bytes]u8 = undefined;
        const length = readFile(io, path, &bytes) catch continue;
        const candidate = validateBundle(bytes[0..length], root_public_key) catch continue;
        if (selected == null or newer(candidate.generation, selected.?.generation)) selected = candidate;
    }
    return selected orelse error.NoTrustedKeys;
}

/// Provision only a root-signed bundle. The inactive slot is written first;
/// the previous valid slot remains available if this write is interrupted.
pub fn provision(io: storage.Io, root_public_key: [32]u8, bytes: []const u8) Error!void {
    const candidate = try validateBundle(bytes, root_public_key);
    var active_index: u8 = 1;
    if (load(io, root_public_key)) |current| {
        if (!newer(candidate.generation, current.generation)) return error.InvalidBundle;
        // Determine which valid slot currently contains the selected generation.
        for (paths, 0..) |path, index| {
            var stored: [max_bundle_bytes]u8 = undefined;
            const length = readFile(io, path, &stored) catch continue;
            const parsed = validateBundle(stored[0..length], root_public_key) catch continue;
            if (parsed.generation == current.generation) active_index = @intCast(index);
        }
    } else |_| {
        // First provisioning writes slot A, leaving slot B available for the next update.
        active_index = 1;
    }
    const target: u8 = 1 - active_index;
    const fd = io.open_fn(io.context, paths[target], O_CREATE_TRUNC_RDWR) catch return error.Io;
    var offset: usize = 0;
    while (offset < bytes.len) {
        const count = io.write_fn(io.context, fd, bytes[offset..]) catch {
            io.close_fn(io.context, fd) catch {};
            return error.Io;
        };
        if (count == 0 or count > bytes.len - offset) {
            io.close_fn(io.context, fd) catch {};
            return error.Io;
        }
        offset += count;
    }
    io.close_fn(io.context, fd) catch return error.Io;
}

fn readFile(io: storage.Io, path: []const u8, output: []u8) Error!usize {
    const fd = io.open_fn(io.context, path, O_RDONLY) catch return error.Io;
    defer io.close_fn(io.context, fd) catch {};
    var length: usize = 0;
    while (length < output.len) {
        const count = io.read_fn(io.context, fd, output[length..]) catch return error.Io;
        if (count == 0) break;
        if (count > output.len - length) return error.InvalidBundle;
        length += count;
    }
    if (length == output.len) {
        var probe: [1]u8 = undefined;
        if ((io.read_fn(io.context, fd, &probe) catch return error.Io) != 0) return error.InvalidBundle;
    }
    return length;
}

fn read16(bytes: []const u8, offset: usize) u16 {
    return @as(u16, bytes[offset]) | (@as(u16, bytes[offset + 1]) << 8);
}

fn read32(bytes: []const u8, offset: usize) u32 {
    return @as(u32, bytes[offset]) |
        (@as(u32, bytes[offset + 1]) << 8) |
        (@as(u32, bytes[offset + 2]) << 16) |
        (@as(u32, bytes[offset + 3]) << 24);
}

fn write16(bytes: []u8, offset: usize, value: u16) void {
    bytes[offset] = @truncate(value);
    bytes[offset + 1] = @truncate(value >> 8);
}

fn write32(bytes: []u8, offset: usize, value: u32) void {
    bytes[offset] = @truncate(value);
    bytes[offset + 1] = @truncate(value >> 8);
    bytes[offset + 2] = @truncate(value >> 16);
    bytes[offset + 3] = @truncate(value >> 24);
}

fn newer(a: u32, b: u32) bool {
    return @as(i32, @bitCast(a -% b)) > 0;
}

test "trust bundle requires the offline root signature and rejects duplicate publisher keys" {
    const testing = std.testing;
    const root_seed = [_]u8{0x35} ** Ed25519.KeyPair.seed_length;
    const publisher_seed = [_]u8{0x57} ** Ed25519.KeyPair.seed_length;
    const root = try Ed25519.KeyPair.create(root_seed);
    const publisher = try Ed25519.KeyPair.create(publisher_seed);
    const count: usize = 1;
    const signed_len = 16 + count * 32;
    var bytes: [signed_len + 64]u8 = undefined;
    @memcpy(bytes[0..8], magic);
    write16(&bytes, 8, 1);
    write32(&bytes, 10, 1);
    write16(&bytes, 14, @intCast(count));
    const publisher_bytes = publisher.public_key.toBytes();
    @memcpy(bytes[16..48], &publisher_bytes);
    var message: [domain.len + signed_len]u8 = undefined;
    @memcpy(message[0..domain.len], domain);
    @memcpy(message[domain.len..], bytes[0..signed_len]);
    const signature = try root.sign(&message, null);
    const signature_bytes = signature.toBytes();
    @memcpy(bytes[signed_len..], &signature_bytes);

    const keyring = try validateBundle(&bytes, root.public_key.toBytes());
    try testing.expectEqual(@as(usize, 1), keyring.count);
    try testing.expectEqual(@as(u32, 1), keyring.generation);
    try testing.expectEqualSlices(u8, &publisher_bytes, &keyring.keys[0]);

    const wrong_root_seed = [_]u8{0x36} ** Ed25519.KeyPair.seed_length;
    const wrong_root = try Ed25519.KeyPair.create(wrong_root_seed);
    try testing.expectError(error.InvalidSignature, validateBundle(&bytes, wrong_root.public_key.toBytes()));

    bytes[20] ^= 1;
    try testing.expectError(error.InvalidSignature, validateBundle(&bytes, root.public_key.toBytes()));
}
