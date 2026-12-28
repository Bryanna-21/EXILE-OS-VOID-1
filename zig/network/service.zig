pub const types = @import("types");
const wifi = @import("wifi.zig");
const udp_sockets = @import("socket.zig");
const std = @import("std");

fn isUsableAddress(address: types.IPv4) bool {
    const first = address.octets[0];
    return first != 0 and first < 224 and !std.mem.allEqual(u8, &address.octets, 255);
}

pub const Error = error{ InterfaceUnavailable, InvalidConfiguration, UnsupportedOperation };
/// Fixed-capacity UDP endpoint API used by network services. Keep the table caller-owned.
pub const UdpSocketTable = udp_sockets.Table;
pub const Configuration = struct {
    address: types.IPv4,
    prefix: u8,
    gateway: ?types.IPv4 = null,
    dns: ?types.IPv4 = null,
};
pub const Manager = struct {
    interfaces: types.Registry = .{},
    routes: types.RouteTable = .{},
    wireless: wifi.Manager = .{},
    dns_server: ?types.IPv4 = null,

    pub fn configureStatic(self: *Manager, id: u8, config: Configuration) Error!void {
        if (config.prefix > 32) return error.InvalidConfiguration;
        const iface = self.interfaces.get(id) catch return error.InterfaceUnavailable;
        iface.address = config.address;
        iface.prefix = config.prefix;
        iface.state = .up;
        if (config.gateway) |gateway| {
            self.routes.add(.{ .network = .{ .octets = .{ 0, 0, 0, 0 } }, .prefix = 0, .gateway = gateway, .interface_id = id }) catch return error.InvalidConfiguration;
        }
        self.dns_server = config.dns;
    }
    /// Apply a validated DHCP lease to a registered interface and install its default route.
    pub fn configureDhcp(self: *Manager, id: u8, config: Configuration) Error!void {
        if (config.prefix > 32 or !isUsableAddress(config.address)) return error.InvalidConfiguration;
        const iface = self.interfaces.get(id) catch return error.InterfaceUnavailable;
        if (config.gateway) |gateway| {
            if (!isUsableAddress(gateway) or !gateway.inPrefix(config.address, config.prefix)) {
                return error.InvalidConfiguration;
            }
        }
        if (config.dns) |dns| {
            if (!isUsableAddress(dns)) return error.InvalidConfiguration;
        }
        if (config.gateway) |gateway| {
            self.routes.add(.{
                .network = .{ .octets = .{ 0, 0, 0, 0 } },
                .prefix = 0,
                .gateway = gateway,
                .interface_id = id,
            }) catch return error.InvalidConfiguration;
        }
        iface.address = config.address;
        iface.prefix = config.prefix;
        iface.state = .up;
        self.dns_server = config.dns;
    }
    pub fn interfaceStatus(
        self: *types.Registry,
        id: u8,
    ) Error!types.Interface {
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

test "network service applies DHCP lease address route and DNS" {
    const t = @import("std").testing;
    var manager = Manager{};
    try manager.interfaces.register(.{
        .id = 1,
        .name = "eth0",
        .mac = .{ .octets = .{ 2, 0, 0, 0, 0, 1 } },
    });
    try manager.configureDhcp(1, .{
        .address = .{ .octets = .{ 10, 0, 2, 15 } },
        .prefix = 24,
        .gateway = .{ .octets = .{ 10, 0, 2, 2 } },
        .dns = .{ .octets = .{ 10, 0, 2, 3 } },
    });
    const iface = try manager.interfaces.get(1);
    try t.expectEqual(types.InterfaceState.up, iface.state);
    try t.expect(iface.address.?.eql(.{ .octets = .{ 10, 0, 2, 15 } }));
    try t.expectEqual(@as(u8, 24), iface.prefix);
    try t.expect(manager.routes.lookup(.{ .octets = .{ 8, 8, 8, 8 } }) != null);
    try t.expect(manager.dns_server.?.eql(.{ .octets = .{ 10, 0, 2, 3 } }));
}

test "network service rejects a DHCP gateway outside the assigned subnet" {
    const t = @import("std").testing;
    var manager = Manager{};
    try manager.interfaces.register(.{
        .id = 1,
        .name = "eth0",
        .mac = .{ .octets = .{ 2, 0, 0, 0, 0, 1 } },
    });
    try t.expectError(error.InvalidConfiguration, manager.configureDhcp(1, .{
        .address = .{ .octets = .{ 10, 0, 2, 15 } },
        .prefix = 24,
        .gateway = .{ .octets = .{ 10, 0, 3, 1 } },
    }));
}
