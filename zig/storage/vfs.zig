const std = @import("std");

pub const Error = error{
    InvalidPath,
    PathTooLong,
    CapacityExceeded,
    DuplicateMount,
    MountNotFound,
};

pub const max_mounts: usize = 8;
pub const max_path_bytes: usize = 256;

pub const ResolvedMount = struct {
    filesystem_id: u16,
    mount_path: []const u8,
    relative_path: []const u8,
};

const Mount = struct {
    path: []const u8 = "",
    filesystem_id: u16 = 0,
    active: bool = false,
};

pub const Registry = struct {
    mounts: [max_mounts]Mount = [_]Mount{.{}} ** max_mounts,
    mount_path_bytes: [max_mounts][max_path_bytes]u8 = [_][max_path_bytes]u8{[_]u8{0} ** max_path_bytes} ** max_mounts,
    count: usize = 0,

    pub fn mount(self: *Registry, path: []const u8, filesystem_id: u16) Error!void {
        var scratch: [max_path_bytes]u8 = undefined;
        const canonical = try canonicalize(path, &scratch);
        for (self.mounts) |entry| {
            if (entry.active and std.mem.eql(u8, entry.path, canonical)) return error.DuplicateMount;
        }
        if (self.count == max_mounts) return error.CapacityExceeded;
        const slot = for (self.mounts, 0..) |entry, index| {
            if (!entry.active) break index;
        } else return error.CapacityExceeded;
        const owned = &self.mount_path_bytes[slot];
        @memcpy(owned[0..canonical.len], canonical);
        self.mounts[slot] = .{
            .path = owned[0..canonical.len],
            .filesystem_id = filesystem_id,
            .active = true,
        };
        self.count += 1;
    }

    pub fn unmount(self: *Registry, path: []const u8) Error!void {
        var scratch: [max_path_bytes]u8 = undefined;
        const canonical = try canonicalize(path, &scratch);
        for (&self.mounts) |*entry| {
            if (entry.active and std.mem.eql(u8, entry.path, canonical)) {
                entry.active = false;
                self.count -= 1;
                return;
            }
        }
        return error.MountNotFound;
    }

    pub fn resolve(self: *const Registry, path: []const u8, output: []u8) Error!ResolvedMount {
        const canonical = try canonicalize(path, output);
        var best: ?Mount = null;
        for (self.mounts) |entry| {
            if (!entry.active) continue;
            if (!isPrefixMount(entry.path, canonical)) continue;
            if (best == null or entry.path.len > best.?.path.len) best = entry;
        }
        const selected = best orelse return error.MountNotFound;
        var relative = canonical[selected.path.len..];
        if (relative.len == 0) relative = "/";
        return .{
            .filesystem_id = selected.filesystem_id,
            .mount_path = selected.path,
            .relative_path = relative,
        };
    }
};

/// Canonicalize an absolute path into caller-owned storage.
/// Repeated separators and dot components are removed; parent traversal is rejected.
pub fn canonicalize(path: []const u8, output: []u8) Error![]const u8 {
    if (path.len == 0 or path[0] != '/') return error.InvalidPath;
    if (output.len == 0) return error.PathTooLong;
    var used: usize = 1;
    output[0] = '/';

    var iter = std.mem.tokenizeScalar(u8, path, '/');
    while (iter.next()) |part| {
        if (std.mem.indexOfScalar(u8, part, 0) != null) return error.InvalidPath;
        if (std.mem.eql(u8, part, ".")) continue;
        if (std.mem.eql(u8, part, "..")) return error.InvalidPath;
        const extra = part.len + @intFromBool(used > 1);
        if (extra > output.len - used) return error.PathTooLong;
        if (used > 1) {
            output[used] = '/';
            used += 1;
        }
        @memcpy(output[used .. used + part.len], part);
        used += part.len;
    }
    return output[0..used];
}

fn isPrefixMount(mount_path: []const u8, path: []const u8) bool {
    if (!std.mem.startsWith(u8, path, mount_path)) return false;
    if (mount_path.len == 1) return true;
    return path.len == mount_path.len or path[mount_path.len] == '/';
}

test "canonical paths reject traversal and normalize separators" {
    const testing = std.testing;
    var out: [64]u8 = undefined;
    const got = try canonicalize("//data///./prefs", &out);
    try testing.expectEqualStrings("/data/prefs", got);
    try testing.expectError(error.InvalidPath, canonicalize("/data/../secret", &out));
    try testing.expectError(error.InvalidPath, canonicalize("relative", &out));
}

test "mount resolution selects the longest boundary-safe prefix" {
    const testing = std.testing;
    var registry = Registry{};
    try registry.mount("/", 1);
    try registry.mount("/data", 2);
    var out: [max_path_bytes]u8 = undefined;
    const found = try registry.resolve("/database/file", &out);
    try testing.expectEqual(@as(u16, 1), found.filesystem_id);
    const nested = try registry.resolve("/data/config/settings", &out);
    try testing.expectEqual(@as(u16, 2), nested.filesystem_id);
    try testing.expectEqualStrings("/config/settings", nested.relative_path);
    try registry.unmount("/data");
    const fallback = try registry.resolve("/data/config", &out);
    try testing.expectEqual(@as(u16, 1), fallback.filesystem_id);
    try testing.expectEqualStrings("/data/config", fallback.relative_path);
}
