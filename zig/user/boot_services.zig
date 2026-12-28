const abi = @import("abi.zig");
const syscall = @import("syscall.zig");
const supervisor_mod = @import("supervisor.zig");
const backend_mod = @import("kernel_backend.zig");

const service_count = 3;

fn sendCommand(pid: u64, command: u8, service_id: u8) bool {
    var message = abi.IpcMessage{
        .len = 2,
        .bytes = [_]u8{0} ** 64,
    };
    message.bytes[0] = command;
    message.bytes[1] = service_id;
    return (syscall.send(pid, &message) catch return false) == 2;
}

fn receiveCommand(command: u8, service_id: u8) bool {
    var message = abi.IpcMessage{
        .len = 0,
        .bytes = [_]u8{0} ** 64,
    };
    const length = (syscall.receive(&message) catch return false) orelse return false;
    return length == 2 and message.len == 2 and
        message.bytes[0] == command and message.bytes[1] == service_id;
}

/// Child service entrypoints are loaded from the same validated embedded ELF.
/// Each child has a private image/stack and only its kernel-created IPC grants.
fn serviceWorker(parent_pid: usize, service_id: u8) noreturn {
    const parent: u64 = @intCast(parent_pid);
    if (!receiveCommand('S', service_id)) syscall.exit(31);

    var ready = abi.IpcMessage{
        .len = 2,
        .bytes = [_]u8{0} ** 64,
    };
    ready.bytes[0] = 'R';
    ready.bytes[1] = service_id;
    if ((syscall.send(parent, &ready) catch syscall.exit(32)) != 2) syscall.exit(33);

    if (!receiveCommand('X', service_id)) syscall.exit(34);
    syscall.exit(0);
}

pub export fn runtimeServiceEntry(parent_pid: usize) noreturn {
    serviceWorker(parent_pid, 1);
}

pub export fn inputBrokerServiceEntry(parent_pid: usize) noreturn {
    serviceWorker(parent_pid, 2);
}

pub export fn systemUiServiceEntry(parent_pid: usize) noreturn {
    serviceWorker(parent_pid, 3);
}

/// Exercise the production spawn/wait backend and parent-child IPC authority at boot.
/// These are bounded lifecycle workers, not yet the persistent production service set.
pub fn run() bool {
    var supervisor = supervisor_mod.Supervisor{};
    const parent_pid = syscall.currentPid();
    const parent_argument: usize = @intCast(parent_pid);

    const runtime = supervisor.register(
        "runtime",
        &.{},
        .never,
        0,
        @intFromPtr(&runtimeServiceEntry),
        parent_argument,
    ) catch return false;
    const input = supervisor.register(
        "input-broker",
        &.{runtime},
        .never,
        0,
        @intFromPtr(&inputBrokerServiceEntry),
        parent_argument,
    ) catch return false;
    const system_ui = supervisor.register(
        "system-ui",
        &.{input},
        .never,
        0,
        @intFromPtr(&systemUiServiceEntry),
        parent_argument,
    ) catch return false;

    const backend = backend_mod.kernelBackend();
    var started: [service_count]supervisor_mod.Id = undefined;
    var started_count: usize = 0;
    while (started_count < service_count) {
        const next = supervisor.startNext(backend) catch return false;
        if (next) |id| {
            started[started_count] = id;
            started_count += 1;
        } else {
            break;
        }
    }
    if (started_count != service_count or started[0] != runtime or
        started[1] != input or started[2] != system_ui)
    {
        return false;
    }

    for (started, 0..) |id, index| {
        const pid = supervisor.processId(id) orelse return false;
        if (!sendCommand(pid, 'S', @intCast(index + 1))) return false;
    }

    var ready_mask: u8 = 0;
    var ready_count: usize = 0;
    while (ready_count < service_count) {
        var message = abi.IpcMessage{
            .len = 0,
            .bytes = [_]u8{0} ** 64,
        };
        const length = (syscall.receive(&message) catch return false) orelse return false;
        if (length != 2 or message.len != 2 or message.bytes[0] != 'R') return false;
        const service_id = message.bytes[1];
        if (service_id == 0 or service_id > service_count) return false;
        const bit = @as(u8, 1) << @intCast(service_id - 1);
        if ((ready_mask & bit) != 0) return false;
        ready_mask |= bit;
        ready_count += 1;
    }
    if (ready_mask != 0b111) return false;

    for (started, 0..) |id, index| {
        const pid = supervisor.processId(id) orelse return false;
        if (!sendCommand(pid, 'X', @intCast(index + 1))) return false;
    }

    for (started) |id| {
        const status = supervisor.reap(id, backend) catch return false;
        if (status != 0 or supervisor.state(id) != .stopped) return false;
    }
    return true;
}
