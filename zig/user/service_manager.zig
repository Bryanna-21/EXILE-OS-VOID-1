const std = @import("std");

/// Fixed-capacity service orchestration usable before a kernel heap exists.
pub const max_services: usize = 16;
pub const Id = u8;

pub const State = enum {
    vacant,
    registered,
    starting,
    running,
    stopping,
    stopped,
    restart_pending,
    failed,
};

pub const RestartPolicy = enum {
    never,
    on_failure,
    always,
};

pub const Error = error{
    EmptyName,
    DuplicateName,
    CapacityExceeded,
    UnknownDependency,
    DuplicateDependency,
    InvalidState,
    DependenciesNotReady,
};

const Slot = struct {
    name: []const u8 = "",
    dependency_mask: u32 = 0,
    state: State = .vacant,
    restart_policy: RestartPolicy = .never,
    restart_count: u8 = 0,
    max_restarts: u8 = 0,
};

pub const Manager = struct {
    slots: [max_services]Slot = [_]Slot{.{}} ** max_services,
    count: usize = 0,

    /// Dependencies must already be registered. Registration order is
    /// therefore topological and dependency cycles cannot be introduced.
    pub fn register(
        self: *Manager,
        name: []const u8,
        dependencies: []const Id,
        policy: RestartPolicy,
        max_restarts: u8,
    ) Error!Id {
        if (name.len == 0) return error.EmptyName;
        if (self.count == max_services) return error.CapacityExceeded;

        for (self.slots[0..self.count]) |slot| {
            if (std.mem.eql(u8, slot.name, name)) return error.DuplicateName;
        }

        const id: Id = @intCast(self.count);
        var dependency_mask: u32 = 0;
        for (dependencies) |dependency| {
            if (@as(usize, dependency) >= self.count) return error.UnknownDependency;
            const bit = @as(u32, 1) << @intCast(dependency);
            if ((dependency_mask & bit) != 0) return error.DuplicateDependency;
            dependency_mask |= bit;
        }

        self.slots[self.count] = .{
            .name = name,
            .dependency_mask = dependency_mask,
            .state = .registered,
            .restart_policy = policy,
            .max_restarts = max_restarts,
        };
        self.count += 1;
        return id;
    }

    /// Returns the next service ready to start; it does not launch a process.
    pub fn nextReady(self: *const Manager) ?Id {
        for (self.slots[0..self.count], 0..) |slot, index| {
            if (slot.state != .registered and slot.state != .restart_pending) continue;
            if (self.dependenciesRunning(slot.dependency_mask)) return @intCast(index);
        }
        return null;
    }

    pub fn beginStart(self: *Manager, id: Id) Error!void {
        const slot = try self.getSlot(id);
        if (slot.state != .registered and slot.state != .restart_pending) {
            return error.InvalidState;
        }
        if (!self.dependenciesRunning(slot.dependency_mask)) {
            return error.DependenciesNotReady;
        }
        slot.state = .starting;
    }

    pub fn markRunning(self: *Manager, id: Id) Error!void {
        const slot = try self.getSlot(id);
        if (slot.state != .starting) return error.InvalidState;
        slot.state = .running;
    }

    pub fn beginStop(self: *Manager, id: Id) Error!void {
        const slot = try self.getSlot(id);
        if (slot.state != .running) return error.InvalidState;
        slot.state = .stopping;
    }

    /// A normal exit is restarted only under the always policy.
    pub fn markStopped(self: *Manager, id: Id) Error!void {
        const slot = try self.getSlot(id);
        if (slot.state != .running and slot.state != .stopping) {
            return error.InvalidState;
        }
        if (slot.restart_policy == .always and slot.restart_count < slot.max_restarts) {
            slot.restart_count += 1;
            slot.state = .restart_pending;
        } else {
            slot.state = .stopped;
        }
    }

    /// Restart limits count retries after the initial start.
    pub fn markFailed(self: *Manager, id: Id) Error!void {
        const slot = try self.getSlot(id);
        if (slot.state != .starting and slot.state != .running and slot.state != .stopping) {
            return error.InvalidState;
        }
        if (slot.restart_policy != .never and slot.restart_count < slot.max_restarts) {
            slot.restart_count += 1;
            slot.state = .restart_pending;
        } else {
            slot.state = .failed;
        }
    }

    /// Cancel a pending retry when the supervisor is shutting the graph down.
    pub fn cancelRestart(self: *Manager, id: Id) Error!void {
        const slot = try self.getSlot(id);
        if (slot.state != .restart_pending and slot.state != .failed) {
            return error.InvalidState;
        }
        slot.state = .stopped;
    }

    pub fn getState(self: *const Manager, id: Id) ?State {
        if (@as(usize, id) >= self.count) return null;
        return self.slots[id].state;
    }

    pub fn getName(self: *const Manager, id: Id) ?[]const u8 {
        if (@as(usize, id) >= self.count) return null;
        return self.slots[id].name;
    }

    pub fn getRestartCount(self: *const Manager, id: Id) ?u8 {
        if (@as(usize, id) >= self.count) return null;
        return self.slots[id].restart_count;
    }

    fn getSlot(self: *Manager, id: Id) Error!*Slot {
        if (@as(usize, id) >= self.count) return error.UnknownDependency;
        return &self.slots[id];
    }

    fn dependenciesRunning(self: *const Manager, mask: u32) bool {
        var index: usize = 0;
        while (index < self.count) : (index += 1) {
            const bit = @as(u32, 1) << @intCast(index);
            if ((mask & bit) != 0 and self.slots[index].state != .running) return false;
        }
        return true;
    }
};

test "services start only after dependencies are running" {
    const testing = std.testing;
    var manager = Manager{};
    const core = try manager.register("core", &.{}, .never, 0);
    const logger = try manager.register("logger", &.{core}, .on_failure, 2);

    try testing.expectEqual(@as(?Id, core), manager.nextReady());
    try manager.beginStart(core);
    try testing.expectEqual(@as(?Id, null), manager.nextReady());
    try manager.markRunning(core);
    try testing.expectEqual(@as(?Id, logger), manager.nextReady());

    try manager.beginStart(logger);
    try manager.markRunning(logger);
    try testing.expectEqual(State.running, manager.getState(logger).?);
}

test "failure restart policy enforces retry limit" {
    const testing = std.testing;
    var manager = Manager{};
    const service = try manager.register("network", &.{}, .on_failure, 1);

    try manager.beginStart(service);
    try manager.markRunning(service);
    try manager.markFailed(service);
    try testing.expectEqual(State.restart_pending, manager.getState(service).?);
    try testing.expectEqual(@as(?u8, 1), manager.getRestartCount(service));

    try manager.beginStart(service);
    try manager.markRunning(service);
    try manager.markFailed(service);
    try testing.expectEqual(State.failed, manager.getState(service).?);
    try testing.expectEqual(@as(?Id, null), manager.nextReady());
}

test "registration rejects invalid and duplicate dependencies" {
    const testing = std.testing;
    var manager = Manager{};
    try testing.expectError(error.EmptyName, manager.register("", &.{}, .never, 0));
    try testing.expectError(error.UnknownDependency, manager.register("bad", &.{0}, .never, 0));

    const base = try manager.register("base", &.{}, .never, 0);
    try testing.expectError(error.DuplicateName, manager.register("base", &.{}, .never, 0));
    try testing.expectError(error.DuplicateDependency, manager.register("child", &.{ base, base }, .never, 0));
}

test "always restart policy applies only within its configured limit" {
    const testing = std.testing;
    var manager = Manager{};
    const service = try manager.register("watchdog", &.{}, .always, 1);

    try manager.beginStart(service);
    try manager.markRunning(service);
    try manager.beginStop(service);
    try manager.markStopped(service);
    try testing.expectEqual(State.restart_pending, manager.getState(service).?);

    try manager.beginStart(service);
    try manager.markRunning(service);
    try manager.markStopped(service);
    try testing.expectEqual(State.stopped, manager.getState(service).?);
}

test "repeated service failures consume exactly the configured restart budget" {
    const testing = std.testing;
    var manager = Manager{};
    const service = try manager.register("stress-worker", &.{}, .on_failure, 64);

    var retry: u8 = 0;
    while (retry < 64) : (retry += 1) {
        try manager.beginStart(service);
        try manager.markRunning(service);
        try manager.markFailed(service);
        try testing.expectEqual(State.restart_pending, manager.getState(service).?);
        try testing.expectEqual(@as(?u8, retry + 1), manager.getRestartCount(service));
    }

    try manager.beginStart(service);
    try manager.markRunning(service);
    try manager.markFailed(service);
    try testing.expectEqual(State.failed, manager.getState(service).?);
    try testing.expectEqual(@as(?u8, 64), manager.getRestartCount(service));
    try testing.expectEqual(@as(?Id, null), manager.nextReady());
}
