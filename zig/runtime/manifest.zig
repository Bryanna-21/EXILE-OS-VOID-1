const std = @import("std");
pub const Error = error{ EmptyManifest, InvalidLine, DuplicateKey, MissingField, InvalidId, InvalidVersion, InvalidExecutable, InvalidPermission, ValueTooLong };
pub const max_id = 63;
pub const max_name = 63;
pub const max_version = 15;
pub const max_executable = 127;
pub const Permission = enum(u8) { network = 1, display = 2, input = 4, storage = 8 };
pub const Manifest = struct {
    id: [max_id]u8 = [_]u8{0} ** max_id,
    id_len: u8 = 0,
    name: [max_name]u8 = [_]u8{0} ** max_name,
    name_len: u8 = 0,
    version: [max_version]u8 = [_]u8{0} ** max_version,
    version_len: u8 = 0,
    executable: [max_executable]u8 = [_]u8{0} ** max_executable,
    executable_len: u8 = 0,
    permissions: u8 = 0,
    pub fn idSlice(self: *const Manifest) []const u8 {
        return self.id[0..self.id_len];
    }
    pub fn nameSlice(self: *const Manifest) []const u8 {
        return self.name[0..self.name_len];
    }
    pub fn versionSlice(self: *const Manifest) []const u8 {
        return self.version[0..self.version_len];
    }
    pub fn executableSlice(self: *const Manifest) []const u8 {
        return self.executable[0..self.executable_len];
    }
};

fn validId(value: []const u8) bool {
    if (value.len == 0 or value.len > max_id) return false;
    for (value) |c| if (!std.ascii.isAlphanumeric(c) and c != '.' and c != '-' and c != '_') return false;
    return true;
}
fn validVersion(value: []const u8) bool {
    if (value.len == 0 or value.len > max_version) return false;
    var dots: u8 = 0;
    for (value) |c| {
        if (c == '.') {
            dots += 1;
            continue;
        }
        if (!std.ascii.isDigit(c)) return false;
    }
    return dots == 2;
}
fn validExecutable(value: []const u8) bool {
    if (value.len < 2 or value.len > max_executable or value[0] != '/') return false;
    if (std.mem.indexOf(u8, value, "..") != null or std.mem.indexOfScalar(u8, value, 0) != null) return false;
    return true;
}
fn copyField(comptime N: usize, target: *[N]u8, value: []const u8) Error!u8 {
    if (value.len == 0 or value.len > N) return error.ValueTooLong;
    @memcpy(target[0..value.len], value);
    return @intCast(value.len);
}
fn parsePermissions(value: []const u8) Error!u8 {
    if (value.len == 0 or std.mem.eql(u8, value, "none")) return 0;
    var bits: u8 = 0;
    var iter = std.mem.splitScalar(u8, value, ',');
    while (iter.next()) |part| {
        const bit: u8 = if (std.mem.eql(u8, part, "network")) 1 else if (std.mem.eql(u8, part, "display")) 2 else if (std.mem.eql(u8, part, "input")) 4 else if (std.mem.eql(u8, part, "storage")) 8 else return error.InvalidPermission;
        if ((bits & bit) != 0) return error.InvalidPermission;
        bits |= bit;
    }
    return bits;
}

pub fn parse(source: []const u8) Error!Manifest {
    if (source.len == 0 or source.len > 1024) return error.EmptyManifest;
    var result = Manifest{};
    var seen: u8 = 0;
    var lines = std.mem.splitScalar(u8, source, '\n');
    while (lines.next()) |raw| {
        const line = std.mem.trim(u8, raw, " \r\t");
        if (line.len == 0 or line[0] == '#') continue;
        const split = std.mem.indexOfScalar(u8, line, '=') orelse return error.InvalidLine;
        const key = std.mem.trim(u8, line[0..split], " \t");
        const value = std.mem.trim(u8, line[split + 1 ..], " \t");
        const bit: u8 = if (std.mem.eql(u8, key, "id")) 1 else if (std.mem.eql(u8, key, "name")) 2 else if (std.mem.eql(u8, key, "version")) 4 else if (std.mem.eql(u8, key, "executable")) 8 else if (std.mem.eql(u8, key, "permissions")) 16 else return error.InvalidLine;
        if ((seen & bit) != 0) return error.DuplicateKey;
        seen |= bit;
        if (bit == 1) {
            if (!validId(value)) return error.InvalidId;
            result.id_len = try copyField(max_id, &result.id, value);
        } else if (bit == 2) {
            result.name_len = try copyField(max_name, &result.name, value);
        } else if (bit == 4) {
            if (!validVersion(value)) return error.InvalidVersion;
            result.version_len = try copyField(max_version, &result.version, value);
        } else if (bit == 8) {
            if (!validExecutable(value)) return error.InvalidExecutable;
            result.executable_len = try copyField(max_executable, &result.executable, value);
        } else result.permissions = try parsePermissions(value);
    }
    if ((seen & 15) != 15) return error.MissingField;
    return result;
}

test "manifest parser validates required fields and permissions" {
    const t = std.testing;
    const parsed = try parse("id=org.nebula.settings\nname=Settings\nversion=1.2.3\nexecutable=/apps/settings.elf\npermissions=display,input\n");
    try t.expectEqualStrings("org.nebula.settings", parsed.idSlice());
    try t.expectEqual(@as(u8, 6), parsed.permissions);
    try t.expectError(error.InvalidExecutable, parse("id=app\nname=A\nversion=1.0.0\nexecutable=/apps/../bad\n"));
    try t.expectError(error.DuplicateKey, parse("id=app\nid=other\nname=A\nversion=1.0.0\nexecutable=/a\n"));
}
