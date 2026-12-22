const std = @import("std");
const devices = @import("device.zig");

pub const max_services: usize = 16;
pub const Error = error{ EmptyName, DuplicateName, CapacityExceeded, UnknownDependency, DependencyNotReady, InvalidState };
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
            mask |= @as(u32, 1) << @intCast(dep);
        }
        const id: u8 = @intCast(self.count);
        self.slots[self.count] = .{ .name = name, .deps = mask, .device_id = device_id };
        self.count += 1;
        return id;
    }

    pub fn startNext(self: *Manager, registry: *const devices.Registry) Error!?u8 {
        for (0..self.count) |index| {
            const slot_value = self.slots[index] orelse continue;
            if (slot_value.state != .registered) continue;
            var i: usize = 0;
            var ready = true;
            while (i < self.count) : (i += 1) {
                if ((slot_value.deps & (@as(u32, 1) << @intCast(i))) != 0) {
                    if (self.slots[i].?.state != .running) ready = false;
                }
            }
            if (!ready) continue;
            if (slot_value.device_id) |id| {
                const d = registry.get(id) catch return error.InvalidState;
                if (d.state != .ready) return error.DependencyNotReady;
            }
            self.slots[index].?.state = .starting;
            self.slots[index].?.state = .running;
            return @intCast(index);
        }
        return null;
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
    try registry.setState(1, .initializing);
    try registry.setState(1, .ready);
    var manager = Manager{};
    _ = try manager.register("bus", &.{}, null);
    _ = try manager.register("display-service", &.{0}, 1);
    try t.expectEqual(@as(?u8, 0), try manager.startNext(&registry));
    try t.expectEqual(@as(?u8, 1), try manager.startNext(&registry));
}
