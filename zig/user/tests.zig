test "user ABI, runtime, and service manager primitives" {
    _ = @import("abi.zig");
    _ = @import("runtime.zig");
    _ = @import("service_manager.zig");
    _ = @import("supervisor.zig");
    _ = @import("kernel_backend.zig");
    _ = @import("service_manifest.zig");
    _ = @import("syscall.zig");
    _ = @import("stress_tests.zig");
}
