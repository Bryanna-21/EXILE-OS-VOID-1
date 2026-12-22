/// Optional fields remain absent unless a real provider supplies them.
pub const Snapshot = struct {
    uptime_ticks: ?u64 = null,
    memory_total_bytes: ?u64 = null,
    memory_free_bytes: ?u64 = null,
    process_count: ?u32 = null,
    service_count: ?u32 = null,
    storage_total_bytes: ?u64 = null,
    storage_free_bytes: ?u64 = null,
    network_interfaces: ?u8 = null,
    devices: ?u8 = null,
};
pub const Provider = *const fn (context: *anyopaque) Snapshot;
pub const Monitor = struct {
    context: ?*anyopaque = null,
    provider: ?Provider = null,
    pub fn attach(self: *Monitor, context: *anyopaque, provider: Provider) void {
        self.context = context;
        self.provider = provider;
    }
    pub fn read(self: *const Monitor) ?Snapshot {
        const provider = self.provider orelse return null;
        return provider(self.context.?);
    }
};
test "system monitor does not invent unavailable kernel metrics" {
    const t = @import("std").testing;
    const monitor = Monitor{};
    try t.expect(monitor.read() == null);
}
