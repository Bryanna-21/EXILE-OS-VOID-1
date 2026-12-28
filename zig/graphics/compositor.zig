const std = @import("std");
const surface_mod = @import("surface.zig");
const display_mod = @import("display.zig");
const window_mod = @import("window.zig");

pub const Error = error{PresentationFailed};

/// Bounded software compositor joining window surfaces to the display backend.
pub const Compositor = struct {
    windows: window_mod.Manager = .{},
    target: *surface_mod.Surface,
    display: *display_mod.Display,
    background: u32 = 0,

    pub fn init(
        target: *surface_mod.Surface,
        display: *display_mod.Display,
        background: u32,
    ) Compositor {
        return .{
            .target = target,
            .display = display,
            .background = background,
        };
    }

    pub fn present(self: *Compositor) Error!void {
        self.windows.compose(self.target, self.background);
        self.display.present(self.target.pixels) catch return error.PresentationFailed;
    }

    /// Focus the topmost visible window under a pointer coordinate.
    pub fn focusAt(self: *Compositor, x: i32, y: i32) ?u16 {
        var index = self.windows.windows.len;
        while (index > 0) {
            index -= 1;
            const candidate = self.windows.windows[index] orelse continue;
            if (!candidate.visible) continue;
            const right = @as(i64, candidate.x) + @as(i64, candidate.width);
            const bottom = @as(i64, candidate.y) + @as(i64, candidate.height);
            if (@as(i64, x) < @as(i64, candidate.x) or
                @as(i64, y) < @as(i64, candidate.y) or
                @as(i64, x) >= right or @as(i64, y) >= bottom)
            {
                continue;
            }
            self.windows.focus(candidate.id) catch continue;
            return candidate.id;
        }
        return null;
    }
};

test "compositor composes windows and presents the completed framebuffer" {
    const t = std.testing;
    const Fixture = struct {
        calls: usize = 0,
        first_pixel: u32 = 0,

        fn present(ctx: *anyopaque, pixels: []const u32, _: display_mod.Mode) anyerror!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            self.calls += 1;
            self.first_pixel = pixels[0];
        }
    };
    var fixture = Fixture{};
    var backend = display_mod.Display{
        .context = &fixture,
        .mode = .{
            .width = 4,
            .height = 4,
            .stride = 4,
            .format = .xrgb8888,
        },
        .present_fn = Fixture.present,
    };
    try backend.init(16);

    var app_pixels = [_]u32{0x00112233} ** 4;
    var output_pixels = [_]u32{0} ** 16;
    var app = try surface_mod.Surface.init(&app_pixels, 2, 2, 2, .xrgb8888);
    var output = try surface_mod.Surface.init(&output_pixels, 4, 4, 4, .xrgb8888);
    var compositor = Compositor.init(&output, &backend, 0x00000000);
    _ = try compositor.windows.create(1, 1, &app);

    try compositor.present();
    try t.expectEqual(@as(usize, 1), fixture.calls);
    try t.expectEqual(@as(u32, 0x00112233), output_pixels[5]);
    try t.expectEqual(@as(u32, 0), output_pixels[0]);
}

test "pointer focus selects the topmost visible window and ignores hidden windows" {
    const t = std.testing;
    const Fixture = struct {
        fn present(_: *anyopaque, _: []const u32, _: display_mod.Mode) anyerror!void {}
    };
    var fixture: u8 = 0;
    var backend = display_mod.Display{
        .context = &fixture,
        .mode = .{
            .width = 4,
            .height = 4,
            .stride = 4,
            .format = .xrgb8888,
        },
        .present_fn = Fixture.present,
    };
    try backend.init(16);
    var a_pixels = [_]u32{0} ** 4;
    var b_pixels = [_]u32{0} ** 4;
    var output_pixels = [_]u32{0} ** 16;
    var a = try surface_mod.Surface.init(&a_pixels, 2, 2, 2, .xrgb8888);
    var b = try surface_mod.Surface.init(&b_pixels, 2, 2, 2, .xrgb8888);
    var output = try surface_mod.Surface.init(&output_pixels, 4, 4, 4, .xrgb8888);
    var compositor = Compositor.init(&output, &backend, 0);
    const first = try compositor.windows.create(0, 0, &a);
    const second = try compositor.windows.create(1, 1, &b);
    try t.expectEqual(second, compositor.focusAt(1, 1).?);
    try compositor.windows.setVisible(second, false);
    try t.expectEqual(first, compositor.focusAt(1, 1).?);
    try t.expectEqual(@as(?u16, null), compositor.focusAt(3, 3));
}
