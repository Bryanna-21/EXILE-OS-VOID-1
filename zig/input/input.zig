const std = @import("std");
pub const queue_capacity: usize = 64;
pub const max_devices: usize = 16;
pub const Error = error{ QueueFull, InvalidEvent, UnknownDevice, InvalidTransform, OutOfBounds };
pub const Kind = enum { touch_down, touch_move, touch_up, key_down, key_up, pointer_move, pointer_button };
pub const Payload = union(Kind) {
    touch_down: struct { contact: u8, x: i32, y: i32 },
    touch_move: struct { contact: u8, x: i32, y: i32 },
    touch_up: struct { contact: u8 },
    key_down: struct { key: u16 },
    key_up: struct { key: u16 },
    pointer_move: struct { x: i32, y: i32 },
    pointer_button: struct { button: u8, pressed: bool },
};
pub const Event = struct { device_id: u32, timestamp: u64, payload: Payload };
pub const DeviceInfo = struct { id: u32, kind: enum { touchscreen, keyboard, pointer, buttons }, max_x: u32 = 0, max_y: u32 = 0 };
pub const Queue = struct {
    items: [queue_capacity]Event = undefined,
    head: usize = 0,
    len: usize = 0,
    pub fn push(self: *Queue, event: Event) Error!void {
        if (event.device_id == 0) return error.InvalidEvent;
        if (self.len == queue_capacity) return error.QueueFull;
        self.items[(self.head + self.len) % queue_capacity] = event;
        self.len += 1;
    }
    pub fn pop(self: *Queue) ?Event {
        if (self.len == 0) return null;
        const event = self.items[self.head];
        self.head = (self.head + 1) % queue_capacity;
        self.len -= 1;
        return event;
    }
};

pub const Transform = struct { scale_x_num: i32 = 1, scale_x_den: i32 = 1, scale_y_num: i32 = 1, scale_y_den: i32 = 1, offset_x: i32 = 0, offset_y: i32 = 0 };
pub fn transformPoint(x: i32, y: i32, transform: Transform, width: u32, height: u32) Error!struct { x: i32, y: i32 } {
    if (transform.scale_x_den <= 0 or transform.scale_y_den <= 0 or transform.scale_x_num <= 0 or transform.scale_y_num <= 0) return error.InvalidTransform;
    const tx = @divTrunc(@as(i64, x) * transform.scale_x_num, transform.scale_x_den) + transform.offset_x;
    const ty = @divTrunc(@as(i64, y) * transform.scale_y_num, transform.scale_y_den) + transform.offset_y;
    if (tx < 0 or ty < 0 or tx >= @as(i64, width) or ty >= @as(i64, height)) return error.OutOfBounds;
    return .{ .x = @intCast(tx), .y = @intCast(ty) };
}

pub const Keyboard = struct {
    pressed: [256]bool = [_]bool{false} ** 256,
    pub fn set(self: *Keyboard, key: u16, down: bool) Error!void {
        if (key >= self.pressed.len) return error.InvalidEvent;
        self.pressed[key] = down;
    }
    pub fn isPressed(self: *const Keyboard, key: u16) bool {
        return key < self.pressed.len and self.pressed[key];
    }
};

test "input queue preserves event order and validates IDs" {
    const t = std.testing;
    var q = Queue{};
    try t.expectError(error.InvalidEvent, q.push(.{ .device_id = 0, .timestamp = 1, .payload = .{ .key_down = .{ .key = 4 } } }));
    try q.push(.{ .device_id = 2, .timestamp = 1, .payload = .{ .key_down = .{ .key = 4 } } });
    try q.push(.{ .device_id = 2, .timestamp = 2, .payload = .{ .key_up = .{ .key = 4 } } });
    try t.expectEqual(@as(u64, 1), q.pop().?.timestamp);
    try t.expectEqual(@as(u64, 2), q.pop().?.timestamp);
    try t.expect(q.pop() == null);
}
test "touch transforms, keyboard state and pointer event representation" {
    const t = std.testing;
    const point = try transformPoint(20, 10, .{ .scale_x_num = 2, .scale_x_den = 1, .offset_x = 3 }, 100, 100);
    try t.expectEqual(@as(i32, 43), point.x);
    try t.expectError(error.OutOfBounds, transformPoint(-1, 0, .{}, 100, 100));
    var keyboard = Keyboard{};
    try keyboard.set(42, true);
    try t.expect(keyboard.isPressed(42));
    try keyboard.set(42, false);
    try t.expect(!keyboard.isPressed(42));
}
