test "supported target names are explicit" {
    const supported = [_][]const u8{ "aarch64", "x86_64" };
    try @import("std").testing.expectEqual(@as(usize, 2), supported.len);
}
