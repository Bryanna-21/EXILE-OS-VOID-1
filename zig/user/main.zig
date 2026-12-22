const runtime_mod = @import("runtime.zig");
const syscall = @import("syscall.zig");

/// U1 executable entry point. The Rust kernel now validates ELF images and exposes
/// process creation for statically linked user-text entries, but it does not yet map
/// separate ELF segments into isolated address spaces or launch this standalone ELF.
pub export fn _start() noreturn {
    var runtime = runtime_mod.Runtime.init(null);
    const now = runtime.currentTicks();
    _ = now;
    syscall.exit(0);
}
