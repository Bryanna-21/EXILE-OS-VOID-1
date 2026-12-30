const builtin = @import("builtin");
const syscall = @import("syscall.zig");
const supervisor = @import("supervisor.zig");
const app_lifecycle = @import("../runtime/lifecycle.zig");
const app_manifest = @import("../runtime/manifest.zig");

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

/// Launch a validated application manifest through the kernel's VFS ELF loader.
/// Manifest permissions remain metadata; privileged access still requires kernel grants.
fn launchApplication(_: *anyopaque, manifest: *const app_manifest.Manifest) anyerror!u64 {
    if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
        return syscall.execFile(manifest.executableSlice()) catch error.ApplicationExecFailed;
    }
    return error.UnsupportedHost;
}

fn decodeApplicationOutcome(outcome: u64) anyerror!i32 {
    const kind = outcome & 0xffff_ffff_0000_0000;
    if (kind == process_exited) return @intCast(outcome & 0xffff_ffff);
    if (kind == process_faulted) return error.ApplicationFaulted;
    return error.InvalidApplicationOutcome;
}

/// Poll an app child without blocking the resident runtime service.
fn pollApplication(_: *anyopaque, pid: u64) anyerror!?i32 {
    if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
        const pending = syscall.waitNonblocking(pid) catch return error.ApplicationWaitFailed;
        const outcome = pending orelse return null;
        return try decodeApplicationOutcome(outcome);
    }
    return error.UnsupportedHost;
}

/// Stop and reap only an application process that is a direct child of this runtime.
fn stopApplication(_: *anyopaque, pid: u64) anyerror!void {
    if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
        try syscall.terminateChild(pid, 0);
        const outcome = (syscall.wait(pid) catch return error.ApplicationWaitFailed) orelse
            return error.ApplicationNotReaped;
        _ = try decodeApplicationOutcome(outcome);
        return;
    }
    return error.UnsupportedHost;
}

pub fn applicationBackend() app_lifecycle.Backend {
    return .{
        .context = &backend_context,
        .launch_fn = launchApplication,
        .stop_fn = stopApplication,
        .poll_fn = pollApplication,
    };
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
