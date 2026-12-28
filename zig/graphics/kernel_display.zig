const display_mod = @import("display.zig");
const surface_mod = @import("surface.zig");
const syscall = @import("../user/syscall.zig");

pub const WIDTH: u32 = 320;
pub const HEIGHT: u32 = 240;
pub const PIXELS: usize = WIDTH * HEIGHT;

fn present(_: *anyopaque, pixels: []const u32, mode: display_mod.Mode) anyerror!void {
    if (mode.width != WIDTH or mode.height != HEIGHT or mode.stride != WIDTH or
        mode.format != .xrgb8888 or pixels.len != PIXELS)
    {
        return error.InvalidMode;
    }
    try syscall.gpuPresent(pixels);
}

/// Create a display callback backed by the kernel-owned VirtIO-GPU scanout resource.
pub fn create(context: *anyopaque) display_mod.Display {
    return .{
        .context = context,
        .mode = .{
            .width = WIDTH,
            .height = HEIGHT,
            .stride = WIDTH,
            .format = surface_mod.PixelFormat.xrgb8888,
        },
        .present_fn = present,
    };
}
