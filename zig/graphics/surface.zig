const std = @import("std");
pub const PixelFormat = enum { xrgb8888, argb8888 };
pub const Error = error{ InvalidDimensions, BufferTooSmall, OutOfBounds };
pub const Surface = struct {
    pixels: []u32,
    width: u32,
    height: u32,
    stride: u32,
    format: PixelFormat,

    pub fn init(pixels: []u32, width: u32, height: u32, stride: u32, format: PixelFormat) Error!Surface {
        if (width == 0 or height == 0 or stride < width) return error.InvalidDimensions;
        const required = std.math.mul(usize, @intCast(stride), @intCast(height)) catch return error.InvalidDimensions;
        if (pixels.len < required) return error.BufferTooSmall;
        return .{ .pixels = pixels, .width = width, .height = height, .stride = stride, .format = format };
    }

    pub fn clear(self: *Surface, color: u32) void {
        for (0..@as(usize, self.height)) |y| @memset(self.pixels[y * @as(usize, self.stride) .. y * @as(usize, self.stride) + @as(usize, self.width)], normalize(self.format, color));
    }

    pub fn pixel(self: *Surface, x: i32, y: i32, color: u32) Error!void {
        if (x < 0 or y < 0 or @as(i64, x) >= self.width or @as(i64, y) >= self.height) return error.OutOfBounds;
        self.pixels[@as(usize, @intCast(y)) * @as(usize, self.stride) + @as(usize, @intCast(x))] = normalize(self.format, color);
    }

    pub fn rect(self: *Surface, x: i32, y: i32, w: u32, h: u32, color: u32) void {
        if (w == 0 or h == 0) return;
        const left = @max(@as(i64, 0), x);
        const top = @max(@as(i64, 0), y);
        const right = @min(@as(i64, self.width), @as(i64, x) + @as(i64, w));
        const bottom = @min(@as(i64, self.height), @as(i64, y) + @as(i64, h));
        if (left >= right or top >= bottom) return;
        const c = normalize(self.format, color);
        for (@as(usize, @intCast(top))..@as(usize, @intCast(bottom))) |row|
            @memset(self.pixels[row * @as(usize, self.stride) + @as(usize, @intCast(left)) .. row * @as(usize, self.stride) + @as(usize, @intCast(right))], c);
    }

    pub fn blit(self: *Surface, source: *const Surface, dst_x: i32, dst_y: i32) void {
        for (0..@as(usize, source.height)) |sy| {
            const dy = @as(i64, dst_y) + @as(i64, @intCast(sy));
            if (dy < 0 or dy >= @as(i64, self.height)) continue;
            for (0..@as(usize, source.width)) |sx| {
                const dx = @as(i64, dst_x) + @as(i64, @intCast(sx));
                if (dx < 0 or dx >= @as(i64, self.width)) continue;
                const src = source.pixels[sy * @as(usize, source.stride) + sx];
                self.pixels[@as(usize, @intCast(dy)) * @as(usize, self.stride) + @as(usize, @intCast(dx))] = normalize(self.format, src);
            }
        }
    }

    fn normalize(format: PixelFormat, color: u32) u32 {
        return switch (format) {
            .xrgb8888 => color & 0x00ffffff,
            .argb8888 => color,
        };
    }
};

pub const GlyphFn = *const fn (codepoint: u21, row: u3) u8;
pub fn drawText(surface: *Surface, x: i32, y: i32, text: []const u8, color: u32, glyph: GlyphFn) void {
    var cursor = x;
    for (text) |byte| {
        if (byte == '\n') {
            cursor = x;
            continue;
        }
        for (0..7) |row| {
            const bits = glyph(byte, @intCast(row));
            for (0..5) |col| if ((bits & (@as(u8, 1) << @intCast(4 - col))) != 0) {
                surface.pixel(cursor + @as(i32, @intCast(col)), y + @as(i32, @intCast(row)), color) catch {};
            };
        }
        cursor += 6;
    }
}

test "surface clips rectangles, validates pixels and blits" {
    const t = std.testing;
    var pixels: [32]u32 = [_]u32{0} ** 32;
    var s = try Surface.init(&pixels, 8, 4, 8, .xrgb8888);
    s.rect(-2, 1, 5, 2, 0xff123456);
    try t.expectEqual(@as(u32, 0x00123456), pixels[8]);
    try t.expectEqual(@as(u32, 0), pixels[13]);
    try t.expectError(error.OutOfBounds, s.pixel(8, 0, 1));
    var other_pixels: [4]u32 = .{ 1, 2, 3, 4 };
    var other = try Surface.init(&other_pixels, 2, 2, 2, .argb8888);
    s.blit(&other, 6, 2);
    try t.expectEqual(@as(u32, 3), pixels[30]);
}
