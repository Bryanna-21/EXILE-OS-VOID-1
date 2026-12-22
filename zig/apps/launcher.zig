const registry_mod = @import("../runtime/registry.zig");
const manifest_mod = @import("../runtime/manifest.zig");
pub const max_listed: usize = registry_mod.max_apps;
pub const Catalog = struct {
    registry: *const registry_mod.Registry,
    pub fn list(self: *const Catalog, output: []manifest_mod.Manifest) usize {
        var count: usize = 0;
        for (self.registry.entries) |entry| if (entry) |installed| {
            if (count == output.len) break;
            output[count] = installed.manifest;
            count += 1;
        };
        return count;
    }
    pub fn find(self: *const Catalog, id: []const u8) ?manifest_mod.Manifest {
        return self.registry.find(id);
    }
};
test "launcher catalog lists registered metadata without claiming to launch processes" {
    const t = @import("std").testing;
    var registry = registry_mod.Registry{};
    try registry.add(try manifest_mod.parse("id=org.nebula.home\nname=Home\nversion=1.0.0\nexecutable=/apps/home.elf\n"));
    const catalog = Catalog{ .registry = &registry };
    var output: [2]manifest_mod.Manifest = undefined;
    try t.expectEqual(@as(usize, 1), catalog.list(&output));
    try t.expectEqualStrings("Home", output[0].nameSlice());
}
