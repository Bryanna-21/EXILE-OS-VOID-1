# Zig Process Runtime Integration

**Status: ABI v1 wrappers exist; R6 lifecycle and handle integration outstanding.**

zig/user/syscall.zig wraps ABI version, spawn, wait, exit, PID, mmap/munmap, IPC, yield, sleep, UART write, and file open/read/write/seek/close/directory iteration. ABI constants and fixed request layouts are mirrored in zig/user/abi.zig.

Current limitations:
- Spawn accepts a linked user-text entry point, not an executable buffer or manifest.
- Wait is a polling operation over the existing child lifecycle.
- mmap/munmap are fixed single-page operations, not multi-page region management.
- File descriptors are bounded and owned by the scheduler process slot; exit and fault paths close every descriptor owned by the terminating process. The current filesystem backend is NebulaFS v1.
- zig/user/service_manager.zig is a host-testable state machine; markRunning is called by its orchestration client and is not yet driven by a kernel process-state query.

The R6 integration must make service state transitions depend on confirmed kernel process events, and must test the Zig ABI against the exact Rust constants and layouts.
