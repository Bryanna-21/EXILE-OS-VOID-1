# Zig Process Runtime Integration

**Status: ABI v1 wrappers exist; R6 lifecycle and handle integration outstanding.**

zig/user/syscall.zig currently wraps ABI version, spawn, wait, exit, PID, mmap/munmap, IPC, yield, sleep and write. The ABI constants are mirrored in zig/user/abi.zig.

Current limitations:
- Spawn accepts a linked user-text entry point, not an executable buffer or manifest.
- Wait is a polling operation over the existing child lifecycle.
- mmap/munmap are fixed single-page operations, not multi-page region management.
- No resource-handle wrappers exist because kernel handle syscalls are not yet integrated.
- zig/user/service_manager.zig is a host-testable state machine; markRunning is called by its orchestration client and is not yet driven by a kernel process-state query.

The R6 integration must make service state transitions depend on confirmed kernel process events, and must test the Zig ABI against the exact Rust constants and layouts.
