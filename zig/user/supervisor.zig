const service_manager = @import("service_manager.zig");

pub const max_services = service_manager.max_services;
pub const Id = service_manager.Id;
pub const RestartPolicy = service_manager.RestartPolicy;
pub const State = service_manager.State;

pub const Error = error{ InvalidEntry, BackendFailure, UnknownService, NoProcess };
pub const SpawnFn = *const fn (context: *anyopaque, entry: usize, argument: usize) anyerror!u64;
pub const WaitFn = *const fn (context: *anyopaque, pid: u64) anyerror!u64;
pub const PollFn = *const fn (context: *anyopaque, pid: u64) anyerror!?u64;
pub const TerminateFn = *const fn (context: *anyopaque, pid: u64, exit_code: u32) anyerror!void;

pub const Backend = struct {
    context: *anyopaque,
    spawn: SpawnFn,
    wait: WaitFn,
    poll: ?PollFn = null,
    terminate: ?TerminateFn = null,
};

const Launch = struct {
    entry: usize = 0,
    argument: usize = 0,
    pid: ?u64 = null,
};

/// Supervises direct child services using the kernel's existing spawn/wait authority.
pub const Supervisor = struct {
    manager: service_manager.Manager = .{},
    launches: [max_services]Launch = [_]Launch{.{}} ** max_services,

    pub fn register(
        self: *Supervisor,
        name: []const u8,
        dependencies: []const Id,
        policy: RestartPolicy,
        max_restarts: u8,
        entry: usize,
        argument: usize,
    ) (service_manager.Error || Error)!Id {
        if (entry == 0) return error.InvalidEntry;
        const id = try self.manager.register(name, dependencies, policy, max_restarts);
        self.launches[id] = .{ .entry = entry, .argument = argument };
        return id;
    }

    /// Starts one dependency-ready child; spawn failures follow the restart policy.
    pub fn startNext(self: *Supervisor, backend: Backend) (service_manager.Error || Error)!?Id {
        const id = self.manager.nextReady() orelse return null;
        try self.manager.beginStart(id);
        const launch = self.launches[id];
        const pid = backend.spawn(backend.context, launch.entry, launch.argument) catch {
            try self.manager.markFailed(id);
            return error.BackendFailure;
        };
        if (pid == 0) {
            try self.manager.markFailed(id);
            return error.BackendFailure;
        }
        self.launches[id].pid = pid;
        self.manager.markRunning(id) catch {
            self.launches[id].pid = null;
            return error.BackendFailure;
        };
        return id;
    }

    /// Reaps a child and applies its normal-exit or failure restart policy.
    pub fn reap(self: *Supervisor, id: Id, backend: Backend) (service_manager.Error || Error)!u64 {
        if (@as(usize, id) >= self.manager.count) return error.UnknownService;
        const pid = self.launches[id].pid orelse return error.NoProcess;
        const status = backend.wait(backend.context, pid) catch {
            self.launches[id].pid = null;
            try self.manager.markFailed(id);
            return error.BackendFailure;
        };
        self.launches[id].pid = null;
        if (status == 0) {
            try self.manager.markStopped(id);
        } else {
            try self.manager.markFailed(id);
        }
        return status;
    }

    /// Observe a child without blocking. A completed child is reaped by the kernel
    /// and the service state is advanced through the configured restart policy.
    pub fn pollExit(
        self: *Supervisor,
        id: Id,
        backend: Backend,
    ) (service_manager.Error || Error)!?u64 {
        if (@as(usize, id) >= self.manager.count) return error.UnknownService;
        const pid = self.launches[id].pid orelse return error.NoProcess;
        const poll = backend.poll orelse return error.BackendFailure;
        const status = poll(backend.context, pid) catch {
            self.launches[id].pid = null;
            try self.manager.markFailed(id);
            return error.BackendFailure;
        };
        if (status) |exit_status| {
            self.launches[id].pid = null;
            if (exit_status == 0) {
                try self.manager.markStopped(id);
            } else {
                try self.manager.markFailed(id);
            }
            return exit_status;
        }
        return null;
    }

    /// Stop an unresponsive direct child, reap its resources, and apply failure policy.
    pub fn terminate(
        self: *Supervisor,
        id: Id,
        backend: Backend,
        exit_code: u32,
    ) (service_manager.Error || Error)!u64 {
        if (@as(usize, id) >= self.manager.count) return error.UnknownService;
        const pid = self.launches[id].pid orelse return error.NoProcess;
        const terminate_child = backend.terminate orelse return error.BackendFailure;
        terminate_child(backend.context, pid, exit_code) catch return error.BackendFailure;
        const status = backend.wait(backend.context, pid) catch {
            self.launches[id].pid = null;
            try self.manager.markFailed(id);
            return error.BackendFailure;
        };
        self.launches[id].pid = null;
        if (status == 0) {
            try self.manager.markStopped(id);
        } else {
            try self.manager.markFailed(id);
        }
        return status;
    }

    /// Cancel a pending retry when shutting down a failed service graph.
    pub fn cancelPendingRestart(self: *Supervisor, id: Id) (service_manager.Error || Error)!void {
        if (@as(usize, id) >= self.manager.count) return error.UnknownService;
        if (self.launches[id].pid != null) return error.InvalidState;
        try self.manager.cancelRestart(id);
    }

    pub fn processId(self: *const Supervisor, id: Id) ?u64 {
        if (@as(usize, id) >= self.manager.count) return null;
        return self.launches[id].pid;
    }

    pub fn state(self: *const Supervisor, id: Id) ?State {
        return self.manager.getState(id);
    }
};

test "supervisor launches dependency-ready children and reaps them" {
    const t = @import("std").testing;
    const Fake = struct {
        next_pid: u64 = 40,
        exit_status: u64 = 0,
        spawns: usize = 0,
        waits: usize = 0,
        fn spawn(ctx: *anyopaque, entry: usize, _: usize) anyerror!u64 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (entry == 0) return error.BadEntry;
            self.spawns += 1;
            self.next_pid += 1;
            return self.next_pid;
        }
        fn wait(ctx: *anyopaque, _: u64) anyerror!u64 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            self.waits += 1;
            return self.exit_status;
        }
    };
    var fake = Fake{};
    const backend = Backend{ .context = &fake, .spawn = Fake.spawn, .wait = Fake.wait };
    var supervisor = Supervisor{};
    const core = try supervisor.register("core", &.{}, .never, 0, 0x1000, 0);
    const shell = try supervisor.register("shell", &.{core}, .on_failure, 1, 0x2000, 7);

    try t.expectEqual(core, (try supervisor.startNext(backend)).?);
    try t.expectEqual(shell, (try supervisor.startNext(backend)).?);
    try t.expectEqual(@as(?u64, 41), supervisor.processId(core));
    try t.expectEqual(@as(?u64, 42), supervisor.processId(shell));
    try t.expectEqual(@as(u64, 0), try supervisor.reap(core, backend));

    fake.exit_status = 1;
    try t.expectEqual(@as(u64, 1), try supervisor.reap(shell, backend));
    try t.expectEqual(State.restart_pending, supervisor.state(shell).?);
    try t.expectEqual(@as(usize, 2), fake.spawns);
    try t.expectEqual(@as(usize, 2), fake.waits);
}

test "supervisor terminates a hung child and applies failure restart policy" {
    const t = @import("std").testing;
    const Fake = struct {
        exit_status: u64 = 137,
        terminated: bool = false,
        fn spawn(_: *anyopaque, _: usize, _: usize) anyerror!u64 {
            return 0x55;
        }
        fn wait(ctx: *anyopaque, _: u64) anyerror!u64 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            return self.exit_status;
        }
        fn terminate(ctx: *anyopaque, _: u64, _: u32) anyerror!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            self.terminated = true;
        }
    };
    var fake = Fake{};
    const backend = Backend{
        .context = &fake,
        .spawn = Fake.spawn,
        .wait = Fake.wait,
        .terminate = Fake.terminate,
    };
    var supervisor = Supervisor{};
    const id = try supervisor.register("watchdog", &.{}, .on_failure, 1, 0x1000, 0);
    _ = try supervisor.startNext(backend);
    try t.expectEqual(@as(u64, 137), try supervisor.terminate(id, backend, 137));
    try t.expect(fake.terminated);
    try t.expectEqual(State.restart_pending, supervisor.state(id).?);
    _ = try supervisor.startNext(backend);
    try t.expectEqual(State.running, supervisor.state(id).?);
}

test "supervisor polls crashed children without blocking and schedules bounded restart" {
    const t = @import("std").testing;
    const Fake = struct {
        exited: bool = false,
        spawns: usize = 0,
        fn spawn(ctx: *anyopaque, _: usize, _: usize) anyerror!u64 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            self.spawns += 1;
            return 100 + self.spawns;
        }
        fn wait(_: *anyopaque, _: u64) anyerror!u64 {
            return 1;
        }
        fn poll(ctx: *anyopaque, _: u64) anyerror!?u64 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            return if (self.exited) @as(?u64, 1) else null;
        }
    };
    var fake = Fake{};
    const backend = Backend{
        .context = &fake,
        .spawn = Fake.spawn,
        .wait = Fake.wait,
        .poll = Fake.poll,
    };
    var supervisor = Supervisor{};
    const service = try supervisor.register("runtime", &.{}, .on_failure, 1, 0x1000, 0);
    _ = try supervisor.startNext(backend);
    try t.expectEqual(@as(?u64, null), try supervisor.pollExit(service, backend));
    fake.exited = true;
    try t.expectEqual(@as(?u64, 1), try supervisor.pollExit(service, backend));
    try t.expectEqual(State.restart_pending, supervisor.state(service).?);
    fake.exited = false;
    _ = try supervisor.startNext(backend);
    try t.expectEqual(@as(usize, 2), fake.spawns);
}

test "supervisor cancels a pending restart during graph shutdown" {
    const t = @import("std").testing;
    const Fake = struct {
        exited: bool = false,
        fn spawn(_: *anyopaque, _: usize, _: usize) anyerror!u64 {
            return 0x66;
        }
        fn wait(_: *anyopaque, _: u64) anyerror!u64 {
            return 1;
        }
        fn poll(ctx: *anyopaque, _: u64) anyerror!?u64 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            return if (self.exited) @as(?u64, 1) else null;
        }
    };
    var fake = Fake{};
    const backend = Backend{
        .context = &fake,
        .spawn = Fake.spawn,
        .wait = Fake.wait,
        .poll = Fake.poll,
    };
    var supervisor = Supervisor{};
    const id = try supervisor.register("runtime", &.{}, .on_failure, 1, 0x1000, 0);
    _ = try supervisor.startNext(backend);
    fake.exited = true;
    try t.expectEqual(@as(?u64, 1), try supervisor.pollExit(id, backend));
    try t.expectEqual(State.restart_pending, supervisor.state(id).?);
    try supervisor.cancelPendingRestart(id);
    try t.expectEqual(State.stopped, supervisor.state(id).?);
    try t.expectEqual(@as(?u64, null), supervisor.processId(id));
}

test "supervisor rejects invalid launch entries and records spawn failures" {
    const t = @import("std").testing;
    const Fake = struct {
        fn spawn(_: *anyopaque, _: usize, _: usize) anyerror!u64 {
            return error.Unavailable;
        }
        fn wait(_: *anyopaque, _: u64) anyerror!u64 {
            return 0;
        }
    };
    var context: u8 = 0;
    const backend = Backend{ .context = &context, .spawn = Fake.spawn, .wait = Fake.wait };
    var supervisor = Supervisor{};
    try t.expectError(error.InvalidEntry, supervisor.register("bad", &.{}, .never, 0, 0, 0));
    const id = try supervisor.register("worker", &.{}, .on_failure, 1, 0x1000, 0);
    try t.expectError(error.BackendFailure, supervisor.startNext(backend));
    try t.expectEqual(State.restart_pending, supervisor.state(id).?);
    try t.expectEqual(@as(?u64, null), supervisor.processId(id));
}
