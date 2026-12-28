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
fn serviceWorker(_: usize, service_id: u8) noreturn {
    const parent = syscall.parentPid();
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

/// One init instance sequentially qualifies all bounded service entrypoints.
/// Sequential launch keeps peak child-process use within the small QEMU process budget.
/// Dependency ordering and restart policy are independently exercised by supervisor host tests.
pub fn run() ?bool {
    // Two identical init ELFs boot for isolation qualification. Only the odd-PID
    // instance owns this service lifecycle test, avoiding duplicate child trees.
    if ((syscall.currentPid() & 1) == 0) return null;

    var supervisor = supervisor_mod.Supervisor{};
    const runtime = supervisor.register(
        "runtime",
        &.{},
        .never,
        0,
        @intFromPtr(&runtimeServiceEntry),
        0,
    ) catch return false;
    const input = supervisor.register(
        "input-broker",
        &.{},
        .never,
        0,
        @intFromPtr(&inputBrokerServiceEntry),
        0,
    ) catch return false;
    const system_ui = supervisor.register(
        "system-ui",
        &.{},
        .never,
        0,
        @intFromPtr(&systemUiServiceEntry),
        0,
    ) catch return false;

    const backend = backend_mod.kernelBackend();
    const services = [_]supervisor_mod.Id{ runtime, input, system_ui };
    for (services, 0..) |expected_id, index| {
        const next = supervisor.startNext(backend) catch return false;
        const id = next orelse return false;
        if (id != expected_id) return false;

        const pid = supervisor.processId(id) orelse return false;
        const service_id: u8 = @intCast(index + 1);
        if (!sendCommand(pid, 'S', service_id)) return false;

        var message = abi.IpcMessage{
            .len = 0,
            .bytes = [_]u8{0} ** 64,
        };
        const length = (syscall.receive(&message) catch return false) orelse return false;
        if (length != 2 or message.len != 2 or message.bytes[0] != 'R' or
            message.bytes[1] != service_id)
        {
            return false;
        }

        if (!sendCommand(pid, 'X', service_id)) return false;
        const status = supervisor.reap(id, backend) catch return false;
        if (status != 0) return false;
        const state = supervisor.state(id) orelse return false;
        if (state != .stopped) return false;
    }
    return true;
}
