const abi = @import("../user/abi.zig");
const runtime_mod = @import("../user/runtime.zig");

pub const Error = abi.Error || error{PartialWrite};
pub const WriteFn = *const fn (context: *anyopaque, bytes: []const u8) Error!usize;

pub fn writeChunks(context: *anyopaque, bytes: []const u8, writer: WriteFn) Error!usize {
    var offset: usize = 0;
    while (offset < bytes.len) {
        const chunk_len = @min(abi.MAX_WRITE, bytes.len - offset);
        const end = offset + chunk_len;
        const count = try writer(context, bytes[offset..end]);
        if (count != end - offset) return error.PartialWrite;
        offset = end;
    }
    return offset;
}

fn runtimeWrite(context: *anyopaque, bytes: []const u8) Error!usize {
    const runtime: *runtime_mod.Runtime = @ptrCast(@alignCast(context));
    return runtime.log(bytes);
}

/// Bounded serial diagnostics over the kernel's existing SYS_WRITE/UART ABI.
/// This does not map or drive the UART registers from userspace.
pub fn write(runtime: *runtime_mod.Runtime, bytes: []const u8) Error!usize {
    return writeChunks(runtime, bytes, runtimeWrite);
}

test "serial diagnostics split output at the kernel ABI limit" {
    const t = @import("std").testing;
    const Fixture = struct {
        output: [300]u8 = undefined,
        used: usize = 0,
        calls: usize = 0,
        fn append(context: *anyopaque, bytes: []const u8) Error!usize {
            const self: *@This() = @ptrCast(@alignCast(context));
            @memcpy(self.output[self.used .. self.used + bytes.len], bytes);
            self.used += bytes.len;
            self.calls += 1;
            return bytes.len;
        }
    };
    var fixture = Fixture{};
    const payload = [_]u8{0x5a} ** 300;
    try t.expectEqual(@as(usize, 300), try writeChunks(&fixture, &payload, Fixture.append));
    try t.expectEqual(@as(usize, 3), fixture.calls);
    try t.expectEqualSlices(u8, &payload, fixture.output[0..fixture.used]);
}
