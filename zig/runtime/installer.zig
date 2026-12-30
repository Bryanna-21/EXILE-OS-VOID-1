const std = @import("std");
const package_mod = @import("package.zig");
const manifest_mod = @import("manifest.zig");

pub const Error = error{
    BackendUnavailable,
    InvalidPackage,
    TransactionBeginFailed,
    StageWriteFailed,
    CommitFailed,
    RollbackFailed,
};

/// The backend must stage bytes separately from the active package and make
/// commit_fn an atomic metadata switch. A backend that cannot meet this contract
/// must reject installation rather than overwrite the active executable.
pub const BeginFn = *const fn (context: *anyopaque, manifest: *const manifest_mod.Manifest, payload_len: usize) anyerror!void;
pub const WriteFn = *const fn (context: *anyopaque, offset: usize, bytes: []const u8) anyerror!void;
pub const CommitFn = *const fn (context: *anyopaque) anyerror!void;
pub const RollbackFn = *const fn (context: *anyopaque) anyerror!void;

pub const Backend = struct {
    context: *anyopaque,
    begin_fn: BeginFn,
    write_fn: WriteFn,
    commit_fn: CommitFn,
    rollback_fn: RollbackFn,
};

pub const InstallResult = struct {
    manifest: manifest_mod.Manifest,
    payload_bytes: usize,
};

/// Authenticate and validate the complete package before beginning storage
/// mutation. Payload delivery is chunked and bounded; any failed stage invokes
/// rollback. Only commit_fn may publish the new package version.
pub fn install(
    bytes: []const u8,
    trusted_public_key: [32]u8,
    expected_machine: u16,
    backend: ?Backend,
) Error!InstallResult {
    const storage = backend orelse return error.BackendUnavailable;
    const parsed = package_mod.validateSigned(bytes, trusted_public_key, expected_machine) catch
        return error.InvalidPackage;

    storage.begin_fn(storage.context, &parsed.manifest, parsed.payload.len) catch {
        storage.rollback_fn(storage.context) catch return error.RollbackFailed;
        return error.TransactionBeginFailed;
    };

    var offset: usize = 0;
    while (offset < parsed.payload.len) {
        const end = @min(offset + 2048, parsed.payload.len);
        storage.write_fn(storage.context, offset, parsed.payload[offset..end]) catch {
            storage.rollback_fn(storage.context) catch return error.RollbackFailed;
            return error.StageWriteFailed;
        };
        offset = end;
    }

    storage.commit_fn(storage.context) catch {
        storage.rollback_fn(storage.context) catch return error.RollbackFailed;
        return error.CommitFailed;
    };
    return .{ .manifest = parsed.manifest, .payload_bytes = parsed.payload.len };
}

test "installer authenticates before opening a transaction and commits staged bytes" {
    const t = std.testing;
    const package = @import("package.zig");
    const Ed25519 = std.crypto.sign.Ed25519;
    const manifest_text = "id=org.nebula.install\nname=Install Test\nversion=1.0.0\nexecutable=/apps/install.elf\n";
    var executable = [_]u8{0} ** 24;
    @memcpy(executable[0..4], "\x7fELF");
    executable[4] = 2;
    executable[5] = 1;
    executable[6] = 1;
    executable[16] = 2;
    executable[18] = 183;
    executable[20] = 1;

    const seed = [_]u8{0x71} ** Ed25519.KeyPair.seed_length;
    const key_pair = try Ed25519.KeyPair.create(seed);
    const total = package.header_size + manifest_text.len + executable.len + 4 + package.signature_size;
    var bytes: [total]u8 = undefined;
    @memcpy(bytes[0..8], "NBLPKG2\x00");
    bytes[8] = 0;
    bytes[9] = 2;
    bytes[10] = @truncate(manifest_text.len >> 8);
    bytes[11] = @truncate(manifest_text.len);
    bytes[12] = 0;
    bytes[13] = 0;
    bytes[14] = 0;
    bytes[15] = @truncate(executable.len);
    @memcpy(bytes[package.header_size .. package.header_size + manifest_text.len], manifest_text);
    const executable_start = package.header_size + manifest_text.len;
    @memcpy(bytes[executable_start .. executable_start + executable.len], &executable);
    const crc_offset = executable_start + executable.len;
    var crc: u32 = 0xffff_ffff;
    for (executable) |byte| {
        crc ^= byte;
        for (0..8) |_| {
            const mask = @as(u32, 0) -% (crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    crc = ~crc;
    bytes[crc_offset] = @truncate(crc >> 24);
    bytes[crc_offset + 1] = @truncate(crc >> 16);
    bytes[crc_offset + 2] = @truncate(crc >> 8);
    bytes[crc_offset + 3] = @truncate(crc);
    const signature_offset = crc_offset + 4;
    var signed_message: [package.signature_domain.len + signature_offset]u8 = undefined;
    @memcpy(signed_message[0..package.signature_domain.len], package.signature_domain);
    @memcpy(signed_message[package.signature_domain.len..], bytes[0..signature_offset]);
    const signature = try key_pair.sign(&signed_message, null);
    const signature_bytes = signature.toBytes();
    @memcpy(bytes[signature_offset..], &signature_bytes);

    const Fake = struct {
        staging: [64]u8 = [_]u8{0} ** 64,
        active: [64]u8 = [_]u8{0} ** 64,
        staged_len: usize = 0,
        active_len: usize = 0,
        begun: bool = false,
        committed: bool = false,
        fail_begin: bool = false,
        fail_write: bool = false,
        fail_commit: bool = false,
        rollback_count: usize = 0,
        fn begin(ctx: *anyopaque, _: *const manifest_mod.Manifest, length: usize) anyerror!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            self.begun = true;
            if (self.fail_begin or length > self.staging.len) return error.NoSpace;
            self.staged_len = length;
        }
        fn write(ctx: *anyopaque, offset: usize, chunk: []const u8) anyerror!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (self.fail_write or offset > self.staged_len or chunk.len > self.staged_len - offset) return error.WriteFailed;
            @memcpy(self.staging[offset .. offset + chunk.len], chunk);
        }
        fn commit(ctx: *anyopaque) anyerror!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (self.fail_commit) return error.CommitFailed;
            @memcpy(self.active[0..self.staged_len], self.staging[0..self.staged_len]);
            self.active_len = self.staged_len;
            self.committed = true;
        }
        fn rollback(ctx: *anyopaque) anyerror!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            self.rollback_count += 1;
            self.begun = false;
            self.staged_len = 0;
        }
    };
    var fake = Fake{};
    const backend = Backend{ .context = &fake, .begin_fn = Fake.begin, .write_fn = Fake.write, .commit_fn = Fake.commit, .rollback_fn = Fake.rollback };
    const installed = try install(&bytes, key_pair.public_key.toBytes(), 183, backend);
    try t.expectEqualStrings("org.nebula.install", installed.manifest.idSlice());
    try t.expectEqual(executable.len, installed.payload_bytes);
    try t.expect(fake.committed);
    try t.expectEqualSlices(u8, &executable, fake.active[0..fake.active_len]);

    const active_before_failure = fake.active;
    const active_len_before_failure = fake.active_len;
    fake.committed = false;
    fake.fail_write = true;
    try t.expectError(error.StageWriteFailed, install(&bytes, key_pair.public_key.toBytes(), 183, backend));
    try t.expect(!fake.begun);
    try t.expect(!fake.committed);
    try t.expectEqualSlices(u8, &active_before_failure, &fake.active);
    try t.expectEqual(active_len_before_failure, fake.active_len);

    fake.fail_write = false;
    fake.fail_commit = true;
    try t.expectError(error.CommitFailed, install(&bytes, key_pair.public_key.toBytes(), 183, backend));
    try t.expect(!fake.begun);
    try t.expectEqualSlices(u8, &active_before_failure, &fake.active);

    fake.fail_commit = false;
    fake.fail_begin = true;
    try t.expectError(error.TransactionBeginFailed, install(&bytes, key_pair.public_key.toBytes(), 183, backend));
    try t.expect(!fake.begun);
    try t.expect(fake.rollback_count >= 3);
}

test "installer refuses unsigned or malformed input without touching storage" {
    const t = std.testing;
    const Fake = struct {
        begun: bool = false,
        fn begin(ctx: *anyopaque, _: *const manifest_mod.Manifest, _: usize) anyerror!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            self.begun = true;
        }
        fn write(_: *anyopaque, _: usize, _: []const u8) anyerror!void {}
        fn commit(_: *anyopaque) anyerror!void {}
        fn rollback(_: *anyopaque) anyerror!void {}
    };
    var fake = Fake{};
    const backend = Backend{ .context = &fake, .begin_fn = Fake.begin, .write_fn = Fake.write, .commit_fn = Fake.commit, .rollback_fn = Fake.rollback };
    const key = [_]u8{0} ** 32;
    try t.expectError(error.InvalidPackage, install("NBLPKG1", key, 183, backend));
    try t.expect(!fake.begun);
}
