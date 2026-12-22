const std = @import("std");
pub const Service = enum(u8) { kernel_handoff, userspace_init, service_manager, device_services, storage, graphics, input, network, app_runtime, system_ui, launcher, settings, file_manager, terminal, monitor };
pub const max_services: usize = @typeInfo(Service).@"enum".fields.len;
pub const Error = error{ DuplicateService, MissingDependency, DependencyCycle, OutputTooSmall };
const Node = struct { present: bool = false, dependencies: u32 = 0 };
pub const Plan = struct {
    nodes: [max_services]Node = [_]Node{.{}} ** max_services,
    count: usize = 0,
    pub fn add(self: *Plan, service: Service, dependencies: []const Service) Error!void {
        const index = @intFromEnum(service);
        if (self.nodes[index].present) return error.DuplicateService;
        var mask: u32 = 0;
        for (dependencies) |dep| {
            const dep_index = @intFromEnum(dep);
            if (!self.nodes[dep_index].present) return error.MissingDependency;
            mask |= @as(u32, 1) << @intCast(dep_index);
        }
        self.nodes[index] = .{ .present = true, .dependencies = mask };
        self.count += 1;
    }
    pub fn order(self: *const Plan, output: []Service) Error!usize {
        if (output.len < self.count) return error.OutputTooSmall;
        var emitted: u32 = 0;
        var written: usize = 0;
        while (written < self.count) {
            var progress = false;
            for (self.nodes, 0..) |node, index| {
                const bit = @as(u32, 1) << @intCast(index);
                if (!node.present or (emitted & bit) != 0) continue;
                if ((node.dependencies & ~emitted) != 0) continue;
                output[written] = @enumFromInt(index);
                written += 1;
                emitted |= bit;
                progress = true;
            }
            if (!progress) return error.DependencyCycle;
        }
        return written;
    }
};

pub fn nebulaPlan() Error!Plan {
    var plan = Plan{};
    try plan.add(.kernel_handoff, &.{});
    try plan.add(.userspace_init, &.{.kernel_handoff});
    try plan.add(.service_manager, &.{.userspace_init});
    try plan.add(.device_services, &.{.service_manager});
    try plan.add(.storage, &.{ .service_manager, .device_services });
    try plan.add(.graphics, &.{ .service_manager, .device_services });
    try plan.add(.input, &.{ .service_manager, .device_services, .graphics });
    try plan.add(.network, &.{ .service_manager, .device_services });
    try plan.add(.app_runtime, &.{ .service_manager, .storage });
    try plan.add(.system_ui, &.{ .app_runtime, .graphics, .input });
    try plan.add(.launcher, &.{.system_ui});
    try plan.add(.settings, &.{ .system_ui, .storage });
    try plan.add(.file_manager, &.{ .system_ui, .storage });
    try plan.add(.terminal, &.{.system_ui});
    try plan.add(.monitor, &.{ .system_ui, .service_manager });
    return plan;
}

test "integrated boot plan is topologically ordered and bounded" {
    const t = std.testing;
    const plan = try nebulaPlan();
    var output: [max_services]Service = undefined;
    const count = try plan.order(&output);
    try t.expectEqual(max_services, count);
    try t.expectEqual(Service.kernel_handoff, output[0]);
    try t.expect(output[14] == .monitor or output[14] == .launcher or output[14] == .settings or output[14] == .file_manager or output[14] == .terminal);
    try t.expectError(error.OutputTooSmall, plan.order(output[0..2]));
}
