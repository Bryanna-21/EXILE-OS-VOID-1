const builtin = @import("builtin");
const syscall = @import("syscall.zig");
const supervisor = @import("supervisor.zig");

var backend_context: u8 = 0;
const process_exited: u64 = 1 << 32;
const process_faulted: u64 = 2 << 32;

/// Production adapter: services are direct children of the current supervisor process.
fn spawnChild(_: *anyopaque, entry: usize, argument: usize) anyerror!u64 {
    if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
        return syscall.spawn(entry, argument) catch error.SpawnFailed;
    }
    return error.UnsupportedHost;
}

fn waitChild(_: *anyopaque, pid: u64) anyerror!u64 {
    if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
        const outcome = (syscall.wait(pid) catch return error.WaitFailed) orelse return error.ChildNotReady;
        const kind = outcome & 0xffff_ffff_0000_0000;
        if (kind == process_exited) return outcome & 0xffff_ffff;
        if (kind == process_faulted) return error.ChildFault;
        return error.InvalidChildOutcome;
    }
    return error.UnsupportedHost;
}

fn pollChild(_: *anyopaque, pid: u64) anyerror!?u64 {
    if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
        const pending = syscall.waitNonblocking(pid) catch return error.WaitFailed;
        const outcome = pending orelse return null;
        const kind = outcome & 0xffff_ffff_0000_0000;
        if (kind == process_exited) return outcome & 0xffff_ffff;
        if (kind == process_faulted) return error.ChildFault;
        return error.InvalidChildOutcome;
    }
    return error.UnsupportedHost;
}

fn terminateChild(_: *anyopaque, pid: u64, exit_code: u32) anyerror!void {
    if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
        try syscall.terminateChild(pid, exit_code);
        return;
    }
    return error.UnsupportedHost;
}

pub fn kernelBackend() supervisor.Backend {
    return .{
        .context = &backend_context,
        .spawn = spawnChild,
        .wait = waitChild,
        .poll = pollChild,
        .terminate = terminateChild,
    };
}
