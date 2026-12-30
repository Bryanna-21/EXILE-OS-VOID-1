const std = @import("std");
const storage = @import("persistent_store.zig");
const trust = @import("trust_store.zig");
const package_mod = @import("package.zig");
const installer = @import("installer.zig");

pub const Manager = struct {
    io: storage.Io,
    root_public_key: [32]u8,
    catalog: storage.Catalog,
    keyring: ?trust.Keyring = null,

    /// The root public key is an immutable release trust anchor. It must be
    /// supplied by the release owner; no private signing key is stored here.
    pub fn init(io: storage.Io, root_public_key: [32]u8) Manager {
        return .{
            .io = io,
            .root_public_key = root_public_key,
            .catalog = storage.Catalog.init(io),
        };
    }

    pub fn recover(self: *Manager) anyerror!usize {
        const count = try self.catalog.recover();
        self.keyring = trust.load(self.io, self.root_public_key) catch null;
        return count;
    }

    /// Accept only a publisher bundle signed by the immutable offline root.
    /// Trust-store persistence uses alternating slots and signature checks.
    pub fn provisionPublisherBundle(self: *Manager, bundle: []const u8) trust.Error!void {
        try trust.provision(self.io, self.root_public_key, bundle);
        self.keyring = try trust.load(self.io, self.root_public_key);
    }

    /// Signature and machine validation happen before Catalog opens a write
    /// transaction. The complete signed envelope is then persisted.
    pub fn install(self: *Manager, bytes: []const u8, expected_machine: u16) anyerror!installer.InstallResult {
        if (!self.catalog.recovered) _ = try self.recover();
        const keyring = self.keyring orelse return error.NoTrustedKeys;
        return keyring.installPackage(bytes, expected_machine, self.catalog.backend());
    }

    /// Revalidate the stored signed envelope before a caller can launch it.
    /// The package manifest must agree with the independently CRC-protected
    /// catalog metadata, preventing silent metadata substitution.
    pub fn loadVerified(
        self: *Manager,
        id: []const u8,
        expected_machine: u16,
        output: []u8,
    ) anyerror!package_mod.Package {
        if (!self.catalog.recovered) _ = try self.recover();
        const keyring = self.keyring orelse return error.NoTrustedKeys;
        const stored_manifest = self.catalog.manifest(id) orelse return error.NoActivePackage;
        const bytes = try self.catalog.load(id, output);
        const parsed = try keyring.validatePackage(bytes, expected_machine);
        if (!std.mem.eql(u8, parsed.manifest.idSlice(), stored_manifest.idSlice()) or
            !std.mem.eql(u8, parsed.manifest.versionSlice(), stored_manifest.versionSlice()) or
            !std.mem.eql(u8, parsed.manifest.executableSlice(), stored_manifest.executableSlice()))
        {
            return error.MetadataMismatch;
        }
        return parsed;
    }

    pub fn installedCount(self: *const Manager) usize {
        return self.catalog.count();
    }
};


test "package manager provisions a root-signed publisher and recovers signed apps" {
    const testing = std.testing;
    const Ed25519 = std.crypto.sign.Ed25519;
    const FakeFs = struct {
        files: [98][512]u8 = [_][512]u8{[_]u8{0} ** 512} ** 98,
        lengths: [98]usize = [_]usize{0} ** 98,
        offsets: [98]usize = [_]usize{0} ** 98,
        present: [98]bool = [_]bool{false} ** 98,

        fn fileIndex(path: []const u8) ?usize {
            if (std.mem.eql(u8, path, "/nebula-catalog-a")) return 96;
            if (std.mem.eql(u8, path, "/nebula-catalog-b")) return 97;
            if (std.mem.eql(u8, path, "/nebula-trust-a.bin")) return 94;
            if (std.mem.eql(u8, path, "/nebula-trust-b.bin")) return 95;
            if (path.len != 6 or path[0] != '/' or path[1] != 'n') return null;
            const bank: usize = if (path[5] == 'a') 0 else if (path[5] == 'b') 1 else return null;
            const kind: usize = if (path[2] == 'p') 0 else if (path[2] == 'i') 2 else return null;
            if (path[3] != '0' or path[4] != '0') return null;
            return kind + bank;
        }
        fn open(ctx: *anyopaque, path: []const u8, flags: u32) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            const index = fileIndex(path) orelse return error.NotFound;
            if (!self.present[index] and (flags & 0x40) == 0) return error.NotFound;
            if ((flags & 0x40) != 0) self.present[index] = true;
            if ((flags & 0x200) != 0) self.lengths[index] = 0;
            self.offsets[index] = 0;
            return index;
        }
        fn read(ctx: *anyopaque, fd: usize, output: []u8) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (fd >= 98 or !self.present[fd]) return error.BadFd;
            const count = @min(output.len, self.lengths[fd] -| self.offsets[fd]);
            @memcpy(output[0..count], self.files[fd][self.offsets[fd] .. self.offsets[fd] + count]);
            self.offsets[fd] += count;
            return count;
        }
        fn write(ctx: *anyopaque, fd: usize, input: []const u8) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (fd >= 98 or !self.present[fd] or input.len > self.files[fd].len -| self.offsets[fd]) return error.NoSpace;
            @memcpy(self.files[fd][self.offsets[fd] .. self.offsets[fd] + input.len], input);
            self.offsets[fd] += input.len;
            self.lengths[fd] = @max(self.lengths[fd], self.offsets[fd]);
            return input.len;
        }
        fn seek(ctx: *anyopaque, fd: usize, offset: u32) anyerror!u32 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (fd >= 98 or offset > self.files[fd].len) return error.BadFd;
            self.offsets[fd] = offset;
            return offset;
        }
        fn close(_: *anyopaque, _: usize) anyerror!void {}
    };

    const Helpers = struct {
        fn write16be(bytes: []u8, offset: usize, value: u16) void {
            bytes[offset] = @truncate(value >> 8);
            bytes[offset + 1] = @truncate(value);
        }
        fn write32be(bytes: []u8, offset: usize, value: u32) void {
            bytes[offset] = @truncate(value >> 24);
            bytes[offset + 1] = @truncate(value >> 16);
            bytes[offset + 2] = @truncate(value >> 8);
            bytes[offset + 3] = @truncate(value);
        }
        fn write16le(bytes: []u8, offset: usize, value: u16) void {
            bytes[offset] = @truncate(value);
            bytes[offset + 1] = @truncate(value >> 8);
        }
        fn write32le(bytes: []u8, offset: usize, value: u32) void {
            bytes[offset] = @truncate(value);
            bytes[offset + 1] = @truncate(value >> 8);
            bytes[offset + 2] = @truncate(value >> 16);
            bytes[offset + 3] = @truncate(value >> 24);
        }
        fn crc32(bytes: []const u8) u32 {
            var crc: u32 = 0xffff_ffff;
            for (bytes) |byte| {
                crc ^= byte;
                for (0..8) |_| {
                    const mask = @as(u32, 0) -% (crc & 1);
                    crc = (crc >> 1) ^ (0xedb8_8320 & mask);
                }
            }
            return ~crc;
        }
    };

    const root_seed = [_]u8{0x35} ** Ed25519.KeyPair.seed_length;
    const publisher_seed = [_]u8{0x57} ** Ed25519.KeyPair.seed_length;
    const root = try Ed25519.KeyPair.create(root_seed);
    const publisher = try Ed25519.KeyPair.create(publisher_seed);
    var bundle: [112]u8 = undefined;
    @memcpy(bundle[0..8], "NBLKEY1\x00");
    Helpers.write16le(&bundle, 8, 1);
    Helpers.write32le(&bundle, 10, 1);
    Helpers.write16le(&bundle, 14, 1);
    const publisher_bytes = publisher.public_key.toBytes();
    @memcpy(bundle[16..48], &publisher_bytes);
    const trust_domain = "NEBULA-TRUST-BUNDLE-V1\x00";
    var trust_message: [trust_domain.len + 48]u8 = undefined;
    @memcpy(trust_message[0..trust_domain.len], trust_domain);
    @memcpy(trust_message[trust_domain.len..], bundle[0..48]);
    const trust_signature = try root.sign(&trust_message, null);
    const trust_signature_bytes = trust_signature.toBytes();
    @memcpy(bundle[48..], &trust_signature_bytes);

    const manifest_text = "id=org.nebula.manager-test\nname=Manager Test\nversion=1.0.0\nexecutable=/apps/manager-test.elf\n";
    var executable = [_]u8{0} ** 28;
    @memcpy(executable[0..4], "\x7fELF");
    executable[4] = 2;
    executable[5] = 1;
    executable[6] = 1;
    Helpers.write16le(&executable, 16, 2);
    Helpers.write16le(&executable, 18, 183);
    Helpers.write32le(&executable, 20, 1);
    const signed_len = 16 + manifest_text.len + executable.len + 4;
    var package_bytes: [signed_len + 64]u8 = undefined;
    @memcpy(package_bytes[0..8], "NBLPKG2\x00");
    Helpers.write16be(&package_bytes, 8, 2);
    Helpers.write16be(&package_bytes, 10, @intCast(manifest_text.len));
    Helpers.write32be(&package_bytes, 12, @intCast(executable.len));
    @memcpy(package_bytes[16 .. 16 + manifest_text.len], manifest_text);
    const executable_start = 16 + manifest_text.len;
    @memcpy(package_bytes[executable_start .. executable_start + executable.len], &executable);
    const crc_offset = executable_start + executable.len;
    Helpers.write32be(&package_bytes, crc_offset, Helpers.crc32(&executable));
    const signature_domain = package_mod.signature_domain;
    var package_message: [signature_domain.len + signed_len]u8 = undefined;
    @memcpy(package_message[0..signature_domain.len], signature_domain);
    @memcpy(package_message[signature_domain.len..], package_bytes[0..signed_len]);
    const package_signature = try publisher.sign(&package_message, null);
    const package_signature_bytes = package_signature.toBytes();
    @memcpy(package_bytes[signed_len..], &package_signature_bytes);

    var fake = FakeFs{};
    const io = storage.Io{
        .context = &fake,
        .open_fn = FakeFs.open,
        .read_fn = FakeFs.read,
        .write_fn = FakeFs.write,
        .seek_fn = FakeFs.seek,
        .close_fn = FakeFs.close,
    };
    var manager = Manager.init(io, root.public_key.toBytes());
    try testing.expectEqual(@as(usize, 0), try manager.recover());
    try manager.provisionPublisherBundle(&bundle);
    const installed = try manager.install(&package_bytes, 183);
    try testing.expectEqual(@as(usize, executable.len), installed.payload_bytes);
    try testing.expectEqual(@as(usize, 1), manager.installedCount());
    var output: [512]u8 = undefined;
    const loaded = try manager.loadVerified("org.nebula.manager-test", 183, &output);
    try testing.expectEqualStrings("org.nebula.manager-test", loaded.manifest.idSlice());
    try testing.expectEqualSlices(u8, &executable, loaded.payload);

    var rebooted = Manager.init(io, root.public_key.toBytes());
    try testing.expectEqual(@as(usize, 1), try rebooted.recover());
    const recovered = try rebooted.loadVerified("org.nebula.manager-test", 183, &output);
    try testing.expectEqualStrings("1.0.0", recovered.manifest.versionSlice());
}
