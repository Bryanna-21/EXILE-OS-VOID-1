const types = @import("types.zig");
const wifi = @import("wifi.zig");
pub const Error = error{ InterfaceUnavailable, InvalidConfiguration, UnsupportedOperation };
pub const Configuration = struct { address: types.IPv4, prefix: u8, gateway: ?types.IPv4 = null, dns: ?types.IPv4 = null };
pub const Manager = struct {
    interfaces: types.Registry = .{},
    routes: types.RouteTable = .{},
    wireless: wifi.Manager = .{},
    pub fn configureStatic(self: *Manager, id: u8, config: Configuration) Error!void {
        if (config.prefix > 32) return error.InvalidConfiguration;
        const iface = self.interfaces.get(id) catch return error.InterfaceUnavailable;
        iface.address = config.address;
        iface.prefix = config.prefix;
        iface.state = .up;
        if (config.gateway) |gateway| {
            self.routes.add(.{ .network = .{ .octets = .{ 0, 0, 0, 0 } }, .prefix = 0, .gateway = gateway, .interface_id = id }) catch return error.InvalidConfiguration;
        }
    }
    pub fn interfaceStatus(self: *types.Registry, id: u8) Error!types.Interface {
        const iface = self.get(id) catch return error.InterfaceUnavailable;
        return iface.*;
    }
};
test "network service configures only registered interfaces" {
    const t = @import("std").testing;
    var manager = Manager{};
    try t.expectError(error.InterfaceUnavailable, manager.configureStatic(1, .{ .address = .{ .octets = .{ 192, 0, 2, 4 } }, .prefix = 24 }));
    try manager.interfaces.register(.{ .id = 1, .name = "eth0", .mac = .{ .octets = .{ 2, 0, 0, 0, 0, 1 } } });
    try manager.configureStatic(1, .{ .address = .{ .octets = .{ 192, 0, 2, 4 } }, .prefix = 24, .gateway = .{ .octets = .{ 192, 0, 2, 1 } } });
    try t.expectEqual(types.InterfaceState.up, (try manager.interfaces.get(1)).state);
}
