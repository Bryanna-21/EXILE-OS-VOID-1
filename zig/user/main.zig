const runtime_mod = @import("runtime.zig");
const syscall = @import("syscall.zig");

/// U1 executable entry point. This image is linkable, but the current Rust kernel
/// has no ELF loader or process-create syscall, so it is not yet launchable by init.
pub export fn _start() noreturn {
    var runtime = runtime_mod.Runtime.init(null);
    const now = runtime.currentTicks();
    _ = now;
    syscall.exit(0);
}
