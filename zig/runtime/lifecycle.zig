const manifest_mod = @import("manifest.zig");
pub const max_running: usize = 8;
pub const Error = error{ CapacityExceeded, DuplicateApp, AppNotFound, InvalidState, ExecutionUnavailable, LaunchFailed };
pub const State = enum { registered, launch_requested, running, stopping, stopped, crashed };
pub const ProcessHandle = u32;
pub const LaunchFn = *const fn (context: *anyopaque, manifest: *const manifest_mod.Manifest) anyerror!ProcessHandle;
pub const StopFn = *const fn (context: *anyopaque, process: ProcessHandle) anyerror!void;
pub const Backend = struct { context: *anyopaque, launch_fn: LaunchFn, stop_fn: StopFn };
const Entry = struct { manifest: manifest_mod.Manifest, state: State = .registered, process: ?ProcessHandle = null, restarts: u8 = 0 };
pub const Manager = struct {
    entries: [max_running]Entry = undefined,
    count: usize = 0,
    backend: ?Backend = null,
    pub fn attachBackend(self: *Manager, backend: Backend) void {
        self.backend = backend;
    }
    pub fn register(self: *Manager, manifest: manifest_mod.Manifest) Error!u8 {
        for (self.entries[0..self.count]) |entry| if (@import("std").mem.eql(u8, entry.manifest.idSlice(), manifest.idSlice())) return error.DuplicateApp;
        if (self.count == max_running) return error.CapacityExceeded;
        const id: u8 = @intCast(self.count);
        self.entries[self.count] = .{ .manifest = manifest };
        self.count += 1;
        return id;
    }
    pub fn launch(self: *Manager, id: u8) Error!ProcessHandle {
        if (id >= self.count) return error.AppNotFound;
        const entry = &self.entries[id];
        if (entry.state != .registered and entry.state != .stopped and entry.state != .crashed) return error.InvalidState;
        const backend = self.backend orelse return error.ExecutionUnavailable;
        entry.state = .launch_requested;
        const process = backend.launch_fn(backend.context, &entry.manifest) catch {
            entry.state = .crashed;
            return error.LaunchFailed;
        };
        entry.process = process;
        entry.state = .running;
        return process;
    }
    pub fn stop(self: *Manager, id: u8) Error!void {
        if (id >= self.count) return error.AppNotFound;
        const entry = &self.entries[id];
        if (entry.state != .running or entry.process == null) return error.InvalidState;
        const backend = self.backend orelse return error.ExecutionUnavailable;
        entry.state = .stopping;
        backend.stop_fn(backend.context, entry.process.?) catch {
            entry.state = .crashed;
            return error.LaunchFailed;
        };
        entry.process = null;
        entry.state = .stopped;
    }
    pub fn state(self: *const Manager, id: u8) ?State {
        if (id >= self.count) return null;
        return self.entries[id].state;
    }
};
test "registered manifest identity remains owned after caller data changes" {
    const t = @import("std").testing;
    var manager = Manager{};
    var source = try manifest_mod.parse("id=org.nebula.first\nname=First\nversion=1.0.0\nexecutable=/apps/first.elf\n");
    const id = try manager.register(source);
    source = try manifest_mod.parse("id=org.nebula.second\nname=Second\nversion=1.0.0\nexecutable=/apps/second.elf\n");
    try t.expectEqualStrings("org.nebula.first", manager.entries[id].manifest.idSlice());
    const duplicate = try manifest_mod.parse("id=org.nebula.first\nname=First Again\nversion=1.0.1\nexecutable=/apps/first.elf\n");
    try t.expectError(error.DuplicateApp, manager.register(duplicate));
}

test "runtime refuses to claim process launch without a kernel execution backend" {
    const t = @import("std").testing;
    const manifest = try manifest_mod.parse("id=org.nebula.demo\nname=Demo\nversion=1.0.0\nexecutable=/apps/demo.elf\n");
    var manager = Manager{};
    const id = try manager.register(manifest);
    try t.expectError(error.ExecutionUnavailable, manager.launch(id));
    try t.expectEqual(State.registered, manager.state(id).?);
}
