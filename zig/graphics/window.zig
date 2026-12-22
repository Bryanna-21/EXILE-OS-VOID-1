const surface_mod = @import("surface.zig");
const std = @import("std");
pub const max_windows: usize = 16;
pub const Error = error{ CapacityExceeded, InvalidWindow, InvalidSize };
pub const Window = struct { id: u16, x: i32, y: i32, width: u32, height: u32, visible: bool, focused: bool, surface: *surface_mod.Surface };
pub const Manager = struct {
    windows: [max_windows]?Window = [_]?Window{null} ** max_windows,
    next_id: u16 = 1,
    focused_id: ?u16 = null,

    pub fn create(self: *Manager, x: i32, y: i32, surface: *surface_mod.Surface) Error!u16 {
        if (surface.width == 0 or surface.height == 0) return error.InvalidSize;
        for (&self.windows) |*slot| if (slot.* == null) {
            const id = self.next_id;
            self.next_id +%= 1;
            slot.* = .{ .id = id, .x = x, .y = y, .width = surface.width, .height = surface.height, .visible = true, .focused = false, .surface = surface };
            return id;
        };
        return error.CapacityExceeded;
    }

    pub fn close(self: *Manager, id: u16) Error!void {
        for (&self.windows) |*slot| if (slot.*) |w| {
            if (w.id == id) {
                slot.* = null;
                if (self.focused_id == id) self.focused_id = null;
                return;
            }
        };
        return error.InvalidWindow;
    }

    pub fn focus(self: *Manager, id: u16) Error!void {
        var found = false;
        for (&self.windows) |*slot| if (slot.*) |*w| {
            w.focused = w.id == id;
            if (w.id == id and w.visible) found = true;
        };
        if (!found) return error.InvalidWindow;
        self.focused_id = id;
    }

    pub fn setVisible(self: *Manager, id: u16, visible: bool) Error!void {
        for (&self.windows) |*slot| if (slot.*) |*window| {
            if (window.id == id) {
                window.visible = visible;
                if (!visible and self.focused_id == id) {
                    window.focused = false;
                    self.focused_id = null;
                }
                return;
            }
        };
        return error.InvalidWindow;
    }

    pub fn move(self: *Manager, id: u16, x: i32, y: i32) Error!void {
        for (&self.windows) |*slot| if (slot.*) |*w| {
            if (w.id == id) {
                w.x = x;
                w.y = y;
                return;
            }
        };
        return error.InvalidWindow;
    }

    pub fn resize(self: *Manager, id: u16, width: u32, height: u32) Error!void {
        if (width == 0 or height == 0) return error.InvalidSize;
        for (&self.windows) |*slot| if (slot.*) |*w| {
            if (w.id == id) {
                if (width > w.surface.width or height > w.surface.height) return error.InvalidSize;
                w.width = width;
                w.height = height;
                return;
            }
        };
        return error.InvalidWindow;
    }

    /// Compose in slot order (creation order), clipping each window to the target.
    pub fn compose(self: *const Manager, target: *surface_mod.Surface, background: u32) void {
        target.clear(background);
        for (self.windows) |maybe| if (maybe) |w| {
            if (!w.visible) continue;
            const old_w = w.surface.width;
            const old_h = w.surface.height;
            _ = old_w;
            _ = old_h;
            for (0..@as(usize, w.height)) |row| {
                const dy = @as(i64, w.y) + @as(i64, @intCast(row));
                if (dy < 0 or dy >= @as(i64, target.height)) continue;
                for (0..@as(usize, w.width)) |col| {
                    const dx = @as(i64, w.x) + @as(i64, @intCast(col));
                    if (dx < 0 or dx >= @as(i64, target.width)) continue;
                    target.pixel(@intCast(dx), @intCast(dy), w.surface.pixels[row * @as(usize, w.surface.stride) + col]) catch {};
                }
            }
        };
    }
};

test "window lifecycle focus and composition" {
    const t = std.testing;
    var a_mem = [_]u32{0x00ff0000} ** 4;
    var b_mem = [_]u32{0x0000ff00} ** 4;
    var out_mem = [_]u32{0} ** 16;
    var a = try surface_mod.Surface.init(&a_mem, 2, 2, 2, .xrgb8888);
    var b = try surface_mod.Surface.init(&b_mem, 2, 2, 2, .xrgb8888);
    var out = try surface_mod.Surface.init(&out_mem, 4, 4, 4, .xrgb8888);
    var wm = Manager{};
    const wa = try wm.create(0, 0, &a);
    const wb = try wm.create(1, 1, &b);
    try wm.focus(wb);
    try t.expectEqual(wb, wm.focused_id.?);
    wm.compose(&out, 0);
    try t.expectEqual(@as(u32, 0x00ff0000), out_mem[0]);
    try t.expectEqual(@as(u32, 0x0000ff00), out_mem[5]);
    try wm.setVisible(wb, false);
    try t.expectEqual(@as(?u16, null), wm.focused_id);
    wm.compose(&out, 0);
    try t.expectEqual(@as(u32, 0x00ff0000), out_mem[5]);
    try wm.close(wa);
}
