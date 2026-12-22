const std = @import("std");
const devices = @import("device.zig");

pub const max_services: usize = 16;
pub const Error = error{ EmptyName, DuplicateName, CapacityExceeded, UnknownDependency, DuplicateDependency, DependencyNotReady, InvalidState };
pub const State = enum { registered, starting, running, stopped, failed };
const Slot = struct { name: []const u8, deps: u32, state: State = .registered, device_id: ?u32 = null };

pub const Manager = struct {
    slots: [max_services]?Slot = [_]?Slot{null} ** max_services,
    count: usize = 0,

    pub fn register(self: *Manager, name: []const u8, dependencies: []const u8, device_id: ?u32) Error!u8 {
        if (name.len == 0) return error.EmptyName;
        if (self.count == max_services) return error.CapacityExceeded;
        for (self.slots) |maybe| if (maybe) |s| {
            if (std.mem.eql(u8, s.name, name)) return error.DuplicateName;
        };
        var mask: u32 = 0;
        for (dependencies) |dep| {
            if (dep >= self.count or self.slots[dep] == null) return error.UnknownDependency;
            const bit = @as(u32, 1) << @intCast(dep);
            if ((mask & bit) != 0) return error.DuplicateDependency;
            mask |= bit;
        }
        const id: u8 = @intCast(self.count);
        self.slots[self.count] = .{ .name = name, .deps = mask, .device_id = device_id };
        self.count += 1;
        return id;
    }

    pub fn nextReady(self: *const Manager, registry: *const devices.Registry) ?u8 {
        for (0..self.count) |index| {
            const slot = self.slots[index] orelse continue;
            if (slot.state != .registered) continue;
            var ready = true;
            for (0..self.count) |dep| {
                const bit = @as(u32, 1) << @intCast(dep);
                if ((slot.deps & bit) != 0 and self.slots[dep].?.state != .running) ready = false;
            }
            if (!ready) continue;
            if (slot.device_id) |device_id| {
                const device = registry.get(device_id) catch continue;
                if (device.state != .ready) continue;
            }
            return @intCast(index);
        }
        return null;
    }

    pub fn beginStart(self: *Manager, id: u8, registry: *const devices.Registry) Error!void {
        if (id >= self.count or self.slots[id] == null) return error.InvalidState;
        const slot = &self.slots[id].?;
        if (slot.state != .registered) return error.InvalidState;
        for (0..self.count) |dep| {
            const bit = @as(u32, 1) << @intCast(dep);
            if ((slot.deps & bit) != 0 and self.slots[dep].?.state != .running)
                return error.DependencyNotReady;
        }
        if (slot.device_id) |device_id| {
            const device = registry.get(device_id) catch return error.DependencyNotReady;
            if (device.state != .ready) return error.DependencyNotReady;
        }
        slot.state = .starting;
    }

    pub fn markRunning(self: *Manager, id: u8) Error!void {
        if (id >= self.count or self.slots[id] == null) return error.InvalidState;
        if (self.slots[id].?.state != .starting) return error.InvalidState;
        self.slots[id].?.state = .running;
    }

    pub fn markFailed(self: *Manager, id: u8) Error!void {
        if (id >= self.count or self.slots[id] == null) return error.InvalidState;
        if (self.slots[id].?.state != .starting and self.slots[id].?.state != .running)
            return error.InvalidState;
        self.slots[id].?.state = .failed;
    }

    pub fn stop(self: *Manager, id: u8) Error!void {
        if (id >= self.count or self.slots[id] == null) return error.InvalidState;
        if (self.slots[id].?.state != .running) return error.InvalidState;
        self.slots[id].?.state = .stopped;
    }
};

test "hardware services respect dependency and device readiness" {
    const t = std.testing;
    var registry = devices.Registry{};
    try registry.register(.{ .id = 1, .name = "display", .compatible = "fixture,display", .kind = .display });
    var manager = Manager{};
    const bus = try manager.register("bus", &.{}, null);
    const display_service = try manager.register("display-service", &.{bus}, 1);
    try t.expectEqual(@as(?u8, bus), manager.nextReady(&registry));
    try manager.beginStart(bus, &registry);
    try manager.markRunning(bus);
    try t.expectEqual(@as(?u8, null), manager.nextReady(&registry));
    try t.expectError(error.DependencyNotReady, manager.beginStart(display_service, &registry));
    try registry.setState(1, .initializing);
    try registry.setState(1, .ready);
    try t.expectEqual(@as(?u8, display_service), manager.nextReady(&registry));
    try manager.beginStart(display_service, &registry);
    try manager.markRunning(display_service);
    try t.expectEqual(State.running, manager.slots[display_service].?.state);
}
