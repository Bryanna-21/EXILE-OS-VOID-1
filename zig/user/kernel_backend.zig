const builtin = @import("builtin");
const syscall = @import("syscall.zig");
const supervisor = @import("supervisor.zig");

var backend_context: u8 = 0;

/// Production adapter: services are direct children of the current supervisor process.
fn spawnChild(_: *anyopaque, entry: usize, argument: usize) anyerror!u64 {
    if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
        return syscall.spawn(entry, argument) catch error.SpawnFailed;
    }
    return error.UnsupportedHost;
}

fn waitChild(_: *anyopaque, pid: u64) anyerror!u64 {
    if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
        const status = syscall.wait(pid) catch return error.WaitFailed;
        return status orelse error.ChildNotReady;
    }
    return error.UnsupportedHost;
}

pub fn kernelBackend() supervisor.Backend {
    return .{
        .context = &backend_context,
        .spawn = spawnChild,
        .wait = waitChild,
    };
}
