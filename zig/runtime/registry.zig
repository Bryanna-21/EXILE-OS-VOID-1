const manifest_mod = @import("manifest.zig");
pub const manifest_parser = manifest_mod;
pub const max_apps: usize = 32;
pub const Error = error{ CapacityExceeded, DuplicateApp, AppNotFound };
const Entry = struct { manifest: manifest_mod.Manifest, installed: bool = true };
pub const Registry = struct {
    entries: [max_apps]?Entry = [_]?Entry{null} ** max_apps,
    pub fn add(self: *Registry, manifest: manifest_mod.Manifest) Error!void {
        for (&self.entries) |*entry_ptr| if (entry_ptr.*) |old| {
            if (old.installed and @import("std").mem.eql(u8, old.manifest.idSlice(), manifest.idSlice())) return error.DuplicateApp;
        };
        for (&self.entries) |*entry| if (entry.* == null) {
            entry.* = .{ .manifest = manifest };
            return;
        };
        return error.CapacityExceeded;
    }
    pub fn remove(self: *Registry, id: []const u8) Error!void {
        for (&self.entries) |*entry| if (entry.*) |old| {
            if (@import("std").mem.eql(u8, old.manifest.idSlice(), id)) {
                entry.* = null;
                return;
            }
        };
        return error.AppNotFound;
    }
    pub fn find(self: *const Registry, id: []const u8) ?manifest_mod.Manifest {
        for (&self.entries) |*entry_ptr| if (entry_ptr.*) |old| {
            if (@import("std").mem.eql(u8, old.manifest.idSlice(), id)) return old.manifest;
        };
        return null;
    }
    pub fn count(self: *const Registry) usize {
        var n: usize = 0;
        for (&self.entries) |*entry_ptr| if (entry_ptr.* != null) {
            n += 1;
        };
        return n;
    }
};
test "application registry rejects duplicate IDs and supports removal" {
    const t = @import("std").testing;
    const m = try manifest_mod.parse("id=org.nebula.test\nname=Test\nversion=1.0.0\nexecutable=/apps/test.elf\n");
    var registry = Registry{};
    try registry.add(m);
    try t.expectError(error.DuplicateApp, registry.add(m));
    try t.expectEqual(@as(usize, 1), registry.count());
    try registry.remove("org.nebula.test");
    try t.expectEqual(@as(usize, 0), registry.count());
}
