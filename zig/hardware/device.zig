const std = @import("std");

pub const max_devices: usize = 32;
pub const Kind = enum { serial, timer, storage, display, input, platform };
pub const State = enum { registered, initializing, ready, stopping, offline, failed };
pub const Error = error{ InvalidDescriptor, DuplicateId, CapacityExceeded, ResourceConflict, UnknownDevice, InvalidState };

pub const Range = struct { start: u64, end: u64 };
pub const Descriptor = struct {
    id: u32,
    name: []const u8,
    compatible: []const u8,
    kind: Kind,
    mmio: ?Range = null,
    irq: ?u32 = null,
};

const Slot = struct { descriptor: Descriptor, state: State };
pub const Device = struct { descriptor: Descriptor, state: State };

pub const Registry = struct {
    slots: [max_devices]?Slot = [_]?Slot{null} ** max_devices,
    count: usize = 0,

    /// Only descriptors supplied by a real platform enumerator may be registered.
    /// This registry does not scan hardware or synthesize devices.
    pub fn register(self: *Registry, desc: Descriptor) Error!void {
        if (desc.id == 0 or desc.name.len == 0 or desc.compatible.len == 0) return error.InvalidDescriptor;
        if (desc.mmio) |r| if (r.start >= r.end) return error.InvalidDescriptor;
        if (self.count == max_devices) return error.CapacityExceeded;
        for (self.slots) |maybe| {
            if (maybe) |slot| {
                if (slot.descriptor.id == desc.id) return error.DuplicateId;
                if (desc.mmio) |candidate| if (slot.descriptor.mmio) |existing| {
                    if (candidate.start < existing.end and existing.start < candidate.end)
                        return error.ResourceConflict;
                };
                if (desc.irq) |irq| if (slot.descriptor.irq) |existing_irq| {
                    if (irq == existing_irq) return error.ResourceConflict;
                };
            }
        }
        for (&self.slots) |*slot| {
            if (slot.* == null) {
                slot.* = .{ .descriptor = desc, .state = .registered };
                self.count += 1;
                return;
            }
        }
        return error.CapacityExceeded;
    }

    pub fn get(self: *const Registry, id: u32) Error!Device {
        for (self.slots) |maybe| if (maybe) |slot| {
            if (slot.descriptor.id == id) return .{ .descriptor = slot.descriptor, .state = slot.state };
        };
        return error.UnknownDevice;
    }

    pub fn setState(self: *Registry, id: u32, next: State) Error!void {
        for (&self.slots) |*maybe| if (maybe.*) |*slot| {
            if (slot.descriptor.id != id) continue;
            const valid = switch (slot.state) {
                .registered => next == .initializing or next == .offline or next == .failed,
                .initializing => next == .ready or next == .failed or next == .offline,
                .ready => next == .stopping or next == .failed or next == .offline,
                .stopping => next == .offline or next == .failed,
                .offline => next == .initializing,
                .failed => next == .initializing or next == .offline,
            };
            if (!valid) return error.InvalidState;
            slot.state = next;
            return;
        };
        return error.UnknownDevice;
    }

    pub fn enumerate(self: *const Registry, output: []Device) usize {
        var written: usize = 0;
        for (self.slots) |maybe| {
            if (maybe) |slot| {
                if (written == output.len) break;
                output[written] = .{ .descriptor = slot.descriptor, .state = slot.state };
                written += 1;
            }
        }
        return written;
    }
};

test "device registration, enumeration and lifecycle" {
    const t = std.testing;
    var registry = Registry{};
    try registry.register(.{ .id = 7, .name = "uart0", .compatible = "arm,pl011", .kind = .serial, .mmio = .{ .start = 0x9000000, .end = 0x9001000 }, .irq = 33 });
    try t.expectError(error.DuplicateId, registry.register(.{ .id = 7, .name = "duplicate", .compatible = "x", .kind = .serial }));
    try t.expectError(error.ResourceConflict, registry.register(.{ .id = 8, .name = "overlap", .compatible = "x", .kind = .display, .mmio = .{ .start = 0x9000800, .end = 0x9002000 } }));
    try registry.setState(7, .initializing);
    try registry.setState(7, .ready);
    try t.expectEqual(State.ready, (try registry.get(7)).state);
    var devices: [2]Device = undefined;
    try t.expectEqual(@as(usize, 1), registry.enumerate(&devices));
    try registry.setState(7, .stopping);
    try registry.setState(7, .offline);
    try registry.setState(7, .initializing);
}
