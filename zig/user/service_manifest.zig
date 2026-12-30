const manager = @import("service_manager.zig");
const abi = @import("abi.zig");

pub const Id = enum(u8) {
    runtime = 0,
    network = 1,
    input_broker = 2,
    system_ui = 3,
};

pub const Descriptor = struct {
    id: Id,
    name: []const u8,
    dependencies: []const Id,
    restart_policy: manager.RestartPolicy,
    restart_limit: u8,
    device_class: ?u32 = null,
    device_rights: u32 = 0,
};

/// Boot services are ordered so every dependency is registered before its consumer.
/// Device authority is delegated as a fresh, attenuated child capability at launch.
pub const services = [_]Descriptor{
    .{
        .id = .runtime,
        .name = "runtime",
        .dependencies = &.{},
        .restart_policy = .on_failure,
        .restart_limit = 2,
        .device_class = abi.DEVICE_CLASS_BLOCK,
        .device_rights = abi.CAP_RIGHT_READ | abi.CAP_RIGHT_WRITE,
    },
    .{
        .id = .network,
        .name = "network",
        .dependencies = &.{.runtime},
        .restart_policy = .on_failure,
        .restart_limit = 2,
        .device_class = abi.DEVICE_CLASS_NETWORK,
        .device_rights = abi.CAP_RIGHT_READ | abi.CAP_RIGHT_WRITE,
    },
    .{
        .id = .input_broker,
        .name = "input-broker",
        .dependencies = &.{.runtime},
        .restart_policy = .on_failure,
        .restart_limit = 2,
        .device_class = abi.DEVICE_CLASS_INPUT,
        .device_rights = abi.CAP_RIGHT_READ,
    },
    .{
        .id = .system_ui,
        .name = "system-ui",
        .dependencies = &.{ .runtime, .input_broker },
        .restart_policy = .on_failure,
        .restart_limit = 2,
        .device_class = abi.DEVICE_CLASS_GPU,
        .device_rights = abi.CAP_RIGHT_WRITE,
    },
};

pub fn descriptor(id: Id) *const Descriptor {
    return &services[@intFromEnum(id)];
}

test "service manifest is unique topological and least privilege" {
    const t = @import("std").testing;
    for (services, 0..) |service, index| {
        try t.expectEqual(@as(usize, index), @as(usize, @intFromEnum(service.id)));
        try t.expect(service.name.len != 0);
        for (service.dependencies) |dependency| {
            try t.expect(@as(usize, @intFromEnum(dependency)) < index);
        }
        if (service.device_class) |_| {
            try t.expect(service.device_rights != 0);
            try t.expect((service.device_rights & abi.CAP_RIGHT_TRANSFER) == 0);
        } else {
            try t.expectEqual(@as(u32, 0), service.device_rights);
        }
    }
    try t.expectEqual(@as(usize, 4), services.len);
    try t.expectEqual(abi.DEVICE_CLASS_BLOCK, descriptor(.runtime).device_class.?);
    try t.expectEqual(abi.CAP_RIGHT_READ | abi.CAP_RIGHT_WRITE, descriptor(.runtime).device_rights);
    try t.expectEqual(abi.DEVICE_CLASS_NETWORK, descriptor(.network).device_class.?);
    try t.expectEqual(abi.DEVICE_CLASS_INPUT, descriptor(.input_broker).device_class.?);
    try t.expectEqual(abi.DEVICE_CLASS_GPU, descriptor(.system_ui).device_class.?);
}
