const manifest_mod = @import("manifest.zig");
pub const max_running: usize = 8;
pub const Error = error{ CapacityExceeded, DuplicateApp, AppNotFound, InvalidState, ExecutionUnavailable, LaunchFailed };
pub const State = enum { registered, launch_requested, running, stopping, stopped, crashed };
pub const ProcessHandle = u64;
pub const LaunchFn = *const fn (context: *anyopaque, manifest: *const manifest_mod.Manifest) anyerror!ProcessHandle;
pub const StopFn = *const fn (context: *anyopaque, process: ProcessHandle) anyerror!void;
pub const PollFn = *const fn (context: *anyopaque, process: ProcessHandle) anyerror!?i32;
pub const Backend = struct { context: *anyopaque, launch_fn: LaunchFn, stop_fn: StopFn, poll_fn: ?PollFn = null };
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
    /// Observe an application without blocking. A completed process is
    /// detached from its entry; a nonzero exit is recorded as a crash.
    pub fn poll(self: *Manager, id: u8) Error!?i32 {
        if (id >= self.count) return error.AppNotFound;
        const entry = &self.entries[id];
        if (entry.state != .running or entry.process == null) return error.InvalidState;
        const backend = self.backend orelse return error.ExecutionUnavailable;
        const poll_fn = backend.poll_fn orelse return error.ExecutionUnavailable;
        const status = poll_fn(backend.context, entry.process.?) catch {
            entry.process = null;
            entry.state = .crashed;
            return error.LaunchFailed;
        };
        if (status) |exit_code| {
            entry.process = null;
            entry.state = if (exit_code == 0) .stopped else .crashed;
            return exit_code;
        }
        return null;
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

test "application lifecycle polls exit and preserves process handle width" {
    const t = @import("std").testing;
    const Fake = struct {
        status: ?i32 = null,
        fn launch(_: *anyopaque, _: *const manifest_mod.Manifest) anyerror!ProcessHandle {
            return 0x1_0000_0001;
        }
        fn stop(_: *anyopaque, _: ProcessHandle) anyerror!void {}
        fn poll(ctx: *anyopaque, _: ProcessHandle) anyerror!?i32 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            return self.status;
        }
    };
    var fake = Fake{};
    const manifest = try manifest_mod.parse("id=org.nebula.poll\nname=Poll\nversion=1.0.0\nexecutable=/poll.elf\n");
    var manager = Manager{};
    manager.attachBackend(.{
        .context = &fake,
        .launch_fn = Fake.launch,
        .stop_fn = Fake.stop,
        .poll_fn = Fake.poll,
    });
    const id = try manager.register(manifest);
    const process = try manager.launch(id);
    try t.expectEqual(@as(u64, 0x1_0000_0001), process);
    try t.expectEqual(@as(?i32, null), try manager.poll(id));
    fake.status = 7;
    try t.expectEqual(@as(?i32, 7), try manager.poll(id));
    try t.expectEqual(State.crashed, manager.state(id).?);
    try t.expectError(error.InvalidState, manager.poll(id));
}
