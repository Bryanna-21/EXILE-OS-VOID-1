const vfs = @import("../storage/vfs.zig");
pub const Error = error{ BackendUnavailable, InvalidPath, OperationFailed, BufferTooSmall };
pub const Entry = struct { name: []const u8, kind: enum { file, directory }, size: ?u64 = null };
pub const ListFn = *const fn (context: *anyopaque, path: []const u8, output: []Entry) anyerror!usize;
pub const ReadFn = *const fn (context: *anyopaque, path: []const u8, output: []u8) anyerror!usize;
pub const Backend = struct { context: *anyopaque, list_fn: ListFn, read_fn: ReadFn };
pub const Manager = struct {
    backend: ?Backend = null,
    pub fn attach(self: *Manager, backend: Backend) void {
        self.backend = backend;
    }
    pub fn list(self: *const Manager, path: []const u8, output: []Entry) Error!usize {
        var canonical: [vfs.max_path_bytes]u8 = undefined;
        const safe_path = vfs.canonicalize(path, &canonical) catch return error.InvalidPath;
        const backend = self.backend orelse return error.BackendUnavailable;
        return backend.list_fn(backend.context, safe_path, output) catch error.OperationFailed;
    }
    pub fn read(self: *const Manager, path: []const u8, output: []u8) Error!usize {
        var canonical: [vfs.max_path_bytes]u8 = undefined;
        const safe_path = vfs.canonicalize(path, &canonical) catch return error.InvalidPath;
        const backend = self.backend orelse return error.BackendUnavailable;
        return backend.read_fn(backend.context, safe_path, output) catch error.OperationFailed;
    }
};
test "file manager rejects traversal and requires a real VFS backend" {
    const t = @import("std").testing;
    var manager = Manager{};
    var entries: [4]Entry = undefined;
    try t.expectError(error.InvalidPath, manager.list("/data/../secret", &entries));
    try t.expectError(error.BackendUnavailable, manager.list("/data", &entries));
}
