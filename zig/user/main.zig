const syscall = @import("syscall.zig");

/// U1 init entry point. The Rust kernel validates, maps and executes this ELF in EL0/PL0.
pub export fn _start() noreturn {
    _ = syscall.write("NEBULA-INIT: Zig userspace entered\\n") catch {};
    syscall.exit(0);
}
