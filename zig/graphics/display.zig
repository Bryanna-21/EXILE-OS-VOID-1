const std = @import("std");
const surface_mod = @import("surface.zig");
pub const Error = error{ InvalidMode, BufferTooSmall, NotInitialized, BackendFailure };
pub const Mode = struct { width: u32, height: u32, stride: u32, format: surface_mod.PixelFormat };
pub const PresentFn = *const fn (context: *anyopaque, pixels: []const u32, mode: Mode) anyerror!void;
pub const Display = struct {
    context: *anyopaque,
    mode: Mode,
    present_fn: PresentFn,
    initialized: bool = false,

    pub fn init(self: *Display, framebuffer_words: usize) Error!void {
        if (self.mode.width == 0 or self.mode.height == 0 or self.mode.stride < self.mode.width) return error.InvalidMode;
        const needed = std.math.mul(usize, self.mode.stride, self.mode.height) catch return error.InvalidMode;
        if (framebuffer_words < needed) return error.BufferTooSmall;
        self.initialized = true;
    }

    pub fn present(self: *const Display, pixels: []const u32) Error!void {
        if (!self.initialized) return error.NotInitialized;
        const needed = std.math.mul(usize, self.mode.stride, self.mode.height) catch return error.InvalidMode;
        if (pixels.len < needed) return error.BufferTooSmall;
        self.present_fn(self.context, pixels[0..needed], self.mode) catch return error.BackendFailure;
    }
};

test "display validates mode and backend presentation" {
    const t = @import("std").testing;
    const Fixture = struct {
        calls: usize = 0,
        fn present(ctx: *anyopaque, _: []const u32, _: Mode) anyerror!void {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            self.calls += 1;
        }
    };
    var fixture = Fixture{};
    var display = Display{ .context = &fixture, .mode = .{ .width = 4, .height = 4, .stride = 4, .format = .xrgb8888 }, .present_fn = Fixture.present };
    try t.expectError(error.NotInitialized, display.present(&.{}));
    try display.init(16);
    const pixels = [_]u32{0} ** 16;
    try display.present(&pixels);
    try t.expectEqual(@as(usize, 1), fixture.calls);
}
