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
