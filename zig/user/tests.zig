test "user ABI, runtime, and service manager primitives" {
    _ = @import("abi.zig");
    _ = @import("runtime.zig");
    _ = @import("service_manager.zig");
    _ = @import("syscall.zig");
}
