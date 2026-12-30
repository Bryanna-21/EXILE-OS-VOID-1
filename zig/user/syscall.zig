const builtin = @import("builtin");
const abi = @import("abi.zig");

/// Invoke the verified two-argument kernel ABI.
///
/// AArch64: x8=number, x0=arg0, x1=arg1, result x0.
/// ARMv7-A: r7=number, r0=arg0, r1=arg1, result r1:r0 (AAPCS EABI).
/// The kernel handles SVC and validates user pointers for SYS_WRITE.
pub fn invoke(number: u64, arg0: u64, arg1: u64) u64 {
    if (comptime builtin.cpu.arch == .aarch64) {
        return asm volatile ("svc #0"
            : [result] "={x0}" (-> u64),
            : [number] "{x8}" (number),
              [arg0] "0" (arg0),
              [arg1] "{x1}" (arg1),
            : "memory"
        );
    } else if (comptime builtin.cpu.arch == .arm) {
        // The Rust trap frame returns the 64-bit result in r1:r0. Store both
        // words through a caller-provided pointer because Zig inline assembly supports one output.
        var result: u64 = undefined;
        asm volatile (
            \\mov r0, r4
            \\mov r1, r5
            \\mov r7, r6
            \\svc #0
            \\str r0, [r3]
            \\str r1, [r3, #4]
            :
            : [arg0] "{r4}" (@as(u32, @truncate(arg0))),
              [arg1] "{r5}" (@as(u32, @truncate(arg1))),
              [number] "{r6}" (@as(u32, @truncate(number))),
              [result_ptr] "{r3}" (&result),
            : "r0", "r1", "r7", "memory"
        );
        return result;
    } else {
        @compileError("Nebula userspace supports only AArch64 and ARMv7-A");
    }
}

pub fn abiVersion() u64 {
    return invoke(abi.SYS_ABI_VERSION, 0, 0);
}

/// Read one kernel-validated VirtIO input event. Returns false when no event is queued.
pub fn inputEvent(output: *abi.InputEvent) abi.Error!bool {
    const result = try abi.decode(invoke(abi.SYS_INPUT_READ, @intCast(@intFromPtr(output)), 0));
    if (result == 0) return false;
    if (result != @as(u64, @intCast(@sizeOf(abi.InputEvent)))) return error.KernelRejected;
    return true;
}

/// Send one Ethernet frame through the process-owned network write capability.
pub fn networkSend(frame: []const u8) abi.Error!usize {
    if (frame.len < 14 or frame.len > abi.MAX_NETWORK_FRAME_BYTES) return error.InvalidLength;
    return @intCast(try abi.decode(invoke(
        abi.SYS_NET_SEND,
        @intCast(@intFromPtr(frame.ptr)),
        @intCast(frame.len),
    )));
}

/// Poll one Ethernet frame through the process-owned network read capability.
pub fn networkReceive(output: []u8) abi.Error!?usize {
    if (output.len < 14 or output.len > abi.MAX_NETWORK_FRAME_BYTES) return error.InvalidLength;
    const result = try abi.decode(invoke(
        abi.SYS_NET_RECV,
        @intCast(@intFromPtr(output.ptr)),
        @intCast(output.len),
    ));
    return if (result == 0) null else @as(usize, @intCast(result));
}

/// Read the validated DHCP lease through the process-owned network-config capability.
pub fn networkConfig(output: *abi.NetworkConfig) abi.Error!void {
    const result = try abi.decode(invoke(abi.SYS_NET_CONFIG, @intCast(@intFromPtr(output)), 0));
    if (result != @as(u64, @intCast(@sizeOf(abi.NetworkConfig)))) return error.KernelRejected;
}

/// Update the kernel's active lease after a validated DHCPACK.
pub fn networkConfigUpdate(configuration: *const abi.NetworkConfig) abi.Error!void {
    const result = try abi.decode(invoke(
        abi.SYS_NET_CONFIG_UPDATE,
        @intCast(@intFromPtr(configuration)),
        0,
    ));
    if (result != @as(u64, @intCast(@sizeOf(abi.NetworkConfig)))) return error.KernelRejected;
}

/// Submit one complete logical XRGB8888 frame; the kernel retains DMA and scanout ownership.
pub fn gpuPresent(pixels: []const u32) abi.Error!void {
    if (pixels.len != abi.GPU_FRAME_PIXELS) return error.InvalidLength;
    const result = try abi.decode(invoke(
        abi.SYS_GPU_PRESENT,
        @intCast(@intFromPtr(pixels.ptr)),
        @intCast(abi.GPU_FRAME_BYTES),
    ));
    if (result != @as(u64, @intCast(abi.GPU_FRAME_BYTES))) return error.KernelRejected;
}

/// Load and launch a statically linked ELF from the mounted VFS.
/// The kernel requires the caller's block READ capability and validates the
/// complete ELF before publishing the child process.
pub fn execFile(path: []const u8) abi.Error!u64 {
    if (path.len == 0 or path.len >= abi.MAX_PATH) return error.InvalidLength;
    var terminated: [abi.MAX_PATH]u8 = [_]u8{0} ** abi.MAX_PATH;
    @memcpy(terminated[0..path.len], path);
    return try abi.decode(invoke(
        abi.SYS_EXEC_FILE,
        @intCast(@intFromPtr(&terminated)),
        0,
    ));
}

pub fn spawn(entry: usize, arg: usize) abi.Error!u64 {
    return abi.decode(invoke(abi.SYS_SPAWN, @intCast(entry), @intCast(arg)));
}

/// Block until the direct child exits, then return its encoded exit status.
/// Terminate a direct child that has failed its supervisor heartbeat deadline.
pub fn terminateChild(pid: u64, exit_code: u32) abi.Error!void {
    _ = try abi.decode(invoke(abi.SYS_TERMINATE_CHILD, pid, exit_code));
}

pub fn wait(pid: u64) abi.Error!?u64 {
    const result = try abi.decode(invoke(abi.SYS_WAIT, pid, 0));
    return if (result == 0) null else result;
}

/// Poll a direct child without blocking; null means the child is still running.
pub fn waitNonblocking(pid: u64) abi.Error!?u64 {
    const result = try abi.decode(invoke(abi.SYS_WAIT_NONBLOCK, pid, 0));
    return if (result == 0) null else result;
}

pub fn mmap() abi.Error![*]u8 {
    const result = try abi.decode(invoke(abi.SYS_MMAP, 0, 0));
    return @ptrFromInt(@as(usize, @intCast(result)));
}

/// Read one 512-byte sector from the initialized kernel VirtIO block device.
/// The kernel validates the complete writable user buffer before copying data.
pub fn readBlockSector(sector: u64, output: *[abi.BLOCK_SECTOR_BYTES]u8) abi.Error!void {
    const result = try abi.decode(invoke(abi.SYS_BLOCK_READ_SECTOR, sector, @intCast(@intFromPtr(output))));
    if (result != abi.BLOCK_SECTOR_BYTES) return error.KernelRejected;
}

/// Write one 512-byte sector through the kernel-owned VirtIO block queue.
pub fn writeBlockSector(sector: u64, input: *const [abi.BLOCK_SECTOR_BYTES]u8) abi.Error!void {
    const result = try abi.decode(invoke(abi.SYS_BLOCK_WRITE_SECTOR, sector, @intCast(@intFromPtr(input))));
    if (result != abi.BLOCK_SECTOR_BYTES) return error.KernelRejected;
}

/// Open a path using a bounded, NUL-terminated kernel ABI buffer.
pub fn open(path: []const u8, flags: u32) abi.Error!usize {
    if (path.len == 0 or path.len >= abi.MAX_PATH) return error.InvalidLength;
    var terminated: [abi.MAX_PATH]u8 = [_]u8{0} ** abi.MAX_PATH;
    @memcpy(terminated[0..path.len], path);
    const result = try abi.decode(invoke(abi.SYS_FILE_OPEN, @intCast(@intFromPtr(&terminated)), @intCast(flags)));
    return @intCast(result);
}

/// Read through the fixed two-word file-I/O request ABI.
pub fn read(fd: usize, output: []u8) abi.Error!usize {
    if (output.len == 0) return 0;
    if (output.len > abi.MAX_FILE_BYTES) return error.InvalidLength;
    const request = abi.FileIoRequest{ .buffer = @intCast(@intFromPtr(output.ptr)), .length = @intCast(output.len) };
    return @intCast(try abi.decode(invoke(abi.SYS_FILE_READ, @intCast(fd), @intCast(@intFromPtr(&request)))));
}

/// Write through the fixed two-word file-I/O request ABI.
pub fn writeFile(fd: usize, input: []const u8) abi.Error!usize {
    if (input.len == 0) return 0;
    if (input.len > abi.MAX_FILE_BYTES) return error.InvalidLength;
    const request = abi.FileIoRequest{ .buffer = @intCast(@intFromPtr(input.ptr)), .length = @intCast(input.len) };
    return @intCast(try abi.decode(invoke(abi.SYS_FILE_WRITE, @intCast(fd), @intCast(@intFromPtr(&request)))));
}

pub fn seek(fd: usize, offset: u32) abi.Error!u32 {
    return @intCast(try abi.decode(invoke(abi.SYS_FILE_SEEK, @intCast(fd), @intCast(offset))));
}

pub fn close(fd: usize) abi.Error!void {
    _ = try abi.decode(invoke(abi.SYS_FILE_CLOSE, @intCast(fd), 0));
}

pub fn readDir(fd: usize, output: *abi.DirectoryEntry) abi.Error!bool {
    const result = try abi.decode(invoke(abi.SYS_FILE_READ_DIR, @intCast(fd), @intCast(@intFromPtr(output))));
    if (result > 1) return error.KernelRejected;
    return result == 1;
}

/// Enumerate one process-owned capability. Pass the returned cursor to the next call.
pub fn capabilityNext(cursor: usize, output: *abi.CapabilityInfo) abi.Error!?usize {
    const result = try abi.decode(invoke(
        abi.SYS_CAP_ENUM,
        @intCast(cursor),
        @intCast(@intFromPtr(output)),
    ));
    return if (result == 0) null else @as(usize, @intCast(result));
}

/// Inspect a capability owned by the calling process without exposing its object ID.
pub fn capabilityInfo(handle: u64, output: *abi.CapabilityInfo) abi.Error!void {
    _ = try abi.decode(invoke(
        abi.SYS_CAP_INFO,
        handle,
        @intCast(@intFromPtr(output)),
    ));
}

/// Return the public device class for a capability owned by the caller.
pub fn capabilityDeviceClass(handle: u64) abi.Error!u32 {
    return @intCast(try abi.decode(invoke(abi.SYS_CAP_DEVICE_CLASS, handle, 0)));
}

/// Duplicate a transferable capability while retaining the caller's original grant.
pub fn capabilityDuplicate(handle: u64, rights: u32) abi.Error!u64 {
    return try abi.decode(invoke(abi.SYS_CAP_DUPLICATE, handle, rights));
}

/// Revoke a capability. Closing a file capability also closes its VFS descriptor.
pub fn capabilityClose(handle: u64) abi.Error!void {
    _ = try abi.decode(invoke(abi.SYS_CAP_CLOSE, handle, 0));
}

/// Move a transferable capability to a live direct parent or child, attenuating rights.
pub fn capabilityTransfer(handle: u64, transfer: *const abi.CapabilityTransfer) abi.Error!u64 {
    return try abi.decode(invoke(
        abi.SYS_CAP_TRANSFER,
        handle,
        @intCast(@intFromPtr(transfer)),
    ));
}

pub fn munmap() abi.Error!void {
    _ = try abi.decode(invoke(abi.SYS_MUNMAP, 0, 0));
}

pub fn currentPid() u64 {
    return invoke(abi.SYS_GETPID, 0, 0);
}

/// Return the generation-tagged 64-bit PID of the direct parent process.
pub fn parentPid() u64 {
    return invoke(abi.SYS_GETPPID, 0, 0);
}

pub fn send(pid: u64, message: *const abi.IpcMessage) abi.Error!usize {
    const result = try abi.decode(invoke(abi.SYS_SEND, pid, @intCast(@intFromPtr(message))));
    return @intCast(result);
}

/// Block until a message is available, then copy it into the caller's buffer.
pub fn receive(message: *abi.IpcMessage) abi.Error!?usize {
    const result = try abi.decode(invoke(abi.SYS_RECV, @intCast(@intFromPtr(message)), 0));
    return if (result == 0) null else @as(usize, @intCast(result));
}

/// Poll the direct-child IPC queue without blocking the calling service.
pub fn receiveNonblocking(message: *abi.IpcMessage) abi.Error!?usize {
    const result = try abi.decode(invoke(abi.SYS_RECV_NONBLOCK, @intCast(@intFromPtr(message)), 0));
    return if (result == 0) null else @as(usize, @intCast(result));
}

pub fn yield() void {
    _ = invoke(abi.SYS_YIELD, 0, 0);
}

pub fn sleep(duration_ticks: u64) void {
    _ = invoke(abi.SYS_SLEEP, duration_ticks, 0);
}

pub fn ticks() u64 {
    return invoke(abi.SYS_TICKS, 0, 0);
}

pub fn write(bytes: []const u8) abi.Error!usize {
    if (bytes.len == 0 or bytes.len > abi.MAX_WRITE) return error.InvalidLength;
    const result = try abi.decode(invoke(abi.SYS_WRITE, @intCast(@intFromPtr(bytes.ptr)), @intCast(bytes.len)));
    return @intCast(result);
}

/// Exit the current user task. The kernel marks the task dead and schedules another task.
pub fn exit(code: u32) noreturn {
    _ = invoke(abi.SYS_EXIT, code, 0);
    while (true) {
        if (comptime builtin.cpu.arch == .aarch64 or builtin.cpu.arch == .arm) {
            asm volatile ("wfi");
        }
    }
}
