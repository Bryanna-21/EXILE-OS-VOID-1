const syscall = @import("syscall.zig");

/// U2 bootstrap entry point. The Rust kernel validates, maps and executes this ELF in EL0/PL0.
pub export fn _start() noreturn {
    _ = syscall.write("NEBULA-INIT: Zig userspace entered\\n") catch {};

    // Exercise the real user-to-kernel storage boundary without assuming that
    // a freshly-created disk contains a test marker or writing to the medium.
    var sector: [512]u8 = undefined;
    if (syscall.readBlockSector(0, &sector)) |_| {
        _ = syscall.write("NEBULA-INIT: validated block read\\n") catch {};
    } else |_| {
        _ = syscall.write("NEBULA-INIT: block read unavailable\\n") catch {};
    }
    syscall.exit(0);
}
