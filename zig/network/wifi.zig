pub const Error = error{ InvalidState, InvalidNetwork, CapacityExceeded, BackendUnavailable, AuthenticationFailed };
pub const State = enum { unavailable, idle, scanning, associating, connected, disconnecting, failed };
pub const max_networks: usize = 24;
pub const Network = struct { ssid: [32]u8, ssid_len: u8, bssid: [6]u8, channel: u8, signal_dbm: i8, secured: bool };
pub const Credentials = struct { ssid: []const u8, passphrase: []const u8 };
pub const ScanFn = *const fn (context: *anyopaque, output: []Network) Error!usize;
pub const ConnectFn = *const fn (context: *anyopaque, credentials: Credentials) Error!void;
pub const DisconnectFn = *const fn (context: *anyopaque) Error!void;
pub const Backend = struct { context: *anyopaque, scan_fn: ScanFn, connect_fn: ConnectFn, disconnect_fn: DisconnectFn };
pub const Manager = struct {
    backend: ?Backend = null,
    state: State = .unavailable,
    pub fn attach(self: *Manager, backend: Backend) void {
        self.backend = backend;
        self.state = .idle;
    }
    pub fn scan(self: *Manager, output: []Network) Error!usize {
        const backend = self.backend orelse return error.BackendUnavailable;
        if (self.state != .idle and self.state != .connected) return error.InvalidState;
        self.state = .scanning;
        const count = backend.scan_fn(backend.context, output) catch |err| {
            self.state = .failed;
            return err;
        };
        if (count > output.len) {
            self.state = .failed;
            return error.CapacityExceeded;
        }
        self.state = .idle;
        return count;
    }
    pub fn connect(self: *Manager, credentials: Credentials) Error!void {
        if (self.state != .idle) return error.InvalidState;
        if (credentials.ssid.len == 0 or credentials.ssid.len > 32 or credentials.passphrase.len > 63) return error.InvalidNetwork;
        const backend = self.backend orelse return error.BackendUnavailable;
        self.state = .associating;
        backend.connect_fn(backend.context, credentials) catch |err| {
            self.state = .failed;
            return err;
        };
        self.state = .connected;
    }
    pub fn disconnect(self: *Manager) Error!void {
        if (self.state != .connected) return error.InvalidState;
        const backend = self.backend orelse return error.BackendUnavailable;
        self.state = .disconnecting;
        try backend.disconnect_fn(backend.context);
        self.state = .idle;
    }
};
test "Wi-Fi manager is backend-driven and reports unavailable hardware honestly" {
    const t = @import("std").testing;
    var manager = Manager{};
    var output: [4]Network = undefined;
    try t.expectError(error.BackendUnavailable, manager.scan(&output));
    try t.expectEqual(State.unavailable, manager.state);
}
