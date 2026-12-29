pub const input = @import("input.zig");
const windows = @import("../graphics/window.zig");
pub const Error = error{ InvalidDevice, InvalidEvent, QueueFull };
pub const Service = struct {
    queue: input.Queue = .{},
    device_ids: [input.max_devices]u32 = [_]u32{0} ** input.max_devices,
    device_count: usize = 0,

    pub fn registerDevice(self: *Service, info: input.DeviceInfo) Error!void {
        if (info.id == 0 or self.device_count == input.max_devices) return error.InvalidDevice;
        for (self.device_ids) |id| if (id == info.id) return error.InvalidDevice;
        self.device_ids[self.device_count] = info.id;
        self.device_count += 1;
    }
    pub fn submit(self: *Service, event: input.Event) Error!void {
        var known = false;
        for (self.device_ids[0..self.device_count]) |id| {
            if (id == event.device_id) known = true;
        }
        if (!known) return error.InvalidDevice;
        self.queue.push(event) catch return error.QueueFull;
    }
    /// Input is routed to the current focused window; event payload remains intact.
    pub fn nextForFocusedWindow(self: *Service, manager: *const windows.Manager) ?struct { window_id: u16, event: input.Event } {
        const id = manager.focused_id orelse return null;
        const event = self.queue.pop() orelse return null;
        return .{ .window_id = id, .event = event };
    }
};

test "input service routes validated events to focused window" {
    const t = @import("std").testing;
    const surface_mod = @import("../graphics/surface.zig");
    var pixels = [_]u32{0} ** 4;
    var surface = try surface_mod.Surface.init(&pixels, 2, 2, 2, .xrgb8888);
    var manager = windows.Manager{};
    const id = try manager.create(0, 0, &surface);
    try manager.focus(id);
    var service = Service{};
    try service.registerDevice(.{ .id = 5, .kind = .keyboard });
    try service.submit(.{ .device_id = 5, .timestamp = 8, .payload = .{ .key_down = .{ .key = 9 } } });
    const routed = service.nextForFocusedWindow(&manager).?;
    try t.expectEqual(id, routed.window_id);
    try t.expectEqual(@as(u64, 8), routed.event.timestamp);
}
