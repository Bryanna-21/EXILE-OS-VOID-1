const runtime_mod = @import("../user/runtime.zig");

/// Scheduler-backed clock service. Time units are kernel ticks, not wall-clock
/// milliseconds; the kernel's configured tick rate is currently 100 Hz.
pub const Service = struct {
    runtime: *runtime_mod.Runtime,

    pub fn ticks(self: *const Service) u64 {
        return self.runtime.currentTicks();
    }

    pub fn sleep(self: *Service, duration_ticks: u64) void {
        self.runtime.pause(duration_ticks);
    }

    pub fn yield(self: *Service) void {
        self.runtime.cooperativeYield();
    }
};
