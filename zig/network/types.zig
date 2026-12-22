const std = @import("std");

pub const Error = error{ InvalidAddress, InvalidName, DuplicateInterface, CapacityExceeded, UnknownInterface, InvalidMtu, InvalidPrefix, DuplicateRoute };

pub const MacAddress = struct {
    octets: [6]u8,
    pub fn isUnicast(self: MacAddress) bool {
        return (self.octets[0] & 1) == 0 and !self.isZero();
    }
    pub fn isZero(self: MacAddress) bool {
        return std.mem.allEqual(u8, &self.octets, 0);
    }
    pub fn eql(a: MacAddress, b: MacAddress) bool {
        return std.mem.eql(u8, &a.octets, &b.octets);
    }
};

pub const IPv4 = struct {
    octets: [4]u8,
    pub fn value(self: IPv4) u32 {
        return (@as(u32, self.octets[0]) << 24) | (@as(u32, self.octets[1]) << 16) | (@as(u32, self.octets[2]) << 8) | self.octets[3];
    }
    pub fn eql(a: IPv4, b: IPv4) bool {
        return a.value() == b.value();
    }
    pub fn inPrefix(self: IPv4, network: IPv4, prefix: u8) bool {
        if (prefix > 32) return false;
        const mask: u32 = if (prefix == 0) 0 else (~@as(u32, 0)) << @as(u5, @intCast(32 - prefix));
        return (self.value() & mask) == (network.value() & mask);
    }
};

pub const IPv6 = struct { octets: [16]u8 };

pub const InterfaceState = enum { down, configuring, up, failed };

pub const Interface = struct {
    id: u8,
    name: []const u8,
    mac: MacAddress,
    mtu: u16 = 1500,
    state: InterfaceState = .down,
    address: ?IPv4 = null,
    prefix: u8 = 0,
};

pub const max_interfaces: usize = 8;
pub const Registry = struct {
    entries: [max_interfaces]?Interface = [_]?Interface{null} ** max_interfaces,
    pub fn register(self: *Registry, iface: Interface) Error!void {
        if (iface.id == 0 or iface.name.len == 0 or iface.name.len > 15 or std.mem.indexOfScalar(u8, iface.name, 0) != null) return error.InvalidName;
        if (iface.mtu < 576 or iface.mtu > 9000) return error.InvalidMtu;
        if (iface.prefix > 32) return error.InvalidPrefix;
        if (!iface.mac.isUnicast()) return error.InvalidAddress;
        for (self.entries) |entry| if (entry) |old| {
            if (old.id == iface.id or std.mem.eql(u8, old.name, iface.name)) return error.DuplicateInterface;
        };
        for (&self.entries) |*entry| if (entry.* == null) {
            entry.* = iface;
            return;
        };
        return error.CapacityExceeded;
    }
    pub fn get(self: *Registry, id: u8) Error!*Interface {
        for (&self.entries) |*entry| if (entry.*) |*iface| {
            if (iface.id == id) return iface;
        };
        return error.UnknownInterface;
    }
    pub fn setState(self: *Registry, id: u8, state: InterfaceState) Error!void {
        const iface = try self.get(id);
        iface.state = state;
    }
    pub fn count(self: *const Registry) usize {
        var n: usize = 0;
        for (self.entries) |entry| if (entry != null) {
            n += 1;
        };
        return n;
    }
};

pub const Route = struct { network: IPv4, prefix: u8, gateway: ?IPv4 = null, interface_id: u8, metric: u16 = 0 };
pub const max_routes: usize = 16;
pub const RouteTable = struct {
    entries: [max_routes]?Route = [_]?Route{null} ** max_routes,
    pub fn add(self: *RouteTable, route: Route) Error!void {
        if (route.prefix > 32 or route.interface_id == 0) return error.InvalidPrefix;
        for (self.entries) |entry| if (entry) |old| {
            if (old.network.eql(route.network) and old.prefix == route.prefix and old.metric == route.metric) return error.DuplicateRoute;
        };
        for (&self.entries) |*entry| if (entry.* == null) {
            entry.* = route;
            return;
        };
        return error.CapacityExceeded;
    }
    pub fn lookup(self: *const RouteTable, destination: IPv4) ?Route {
        var best: ?Route = null;
        for (self.entries) |entry| if (entry) |route| {
            if (!destination.inPrefix(route.network, route.prefix)) continue;
            if (best == null or route.prefix > best.?.prefix or (route.prefix == best.?.prefix and route.metric < best.?.metric)) best = route;
        };
        return best;
    }
};

test "interface registry validates and tracks lifecycle" {
    const t = std.testing;
    var registry = Registry{};
    const iface = Interface{ .id = 1, .name = "eth0", .mac = .{ .octets = .{ 2, 0, 0, 0, 0, 1 } } };
    try registry.register(iface);
    try t.expectEqual(@as(usize, 1), registry.count());
    try registry.setState(1, .up);
    try t.expectEqual(InterfaceState.up, (try registry.get(1)).state);
    try t.expectError(error.DuplicateInterface, registry.register(iface));
    try t.expectError(error.InvalidMtu, registry.register(.{ .id = 2, .name = "bad0", .mac = iface.mac, .mtu = 100 }));
}

test "route lookup uses longest prefix then metric" {
    const t = std.testing;
    var routes = RouteTable{};
    try routes.add(.{ .network = .{ .octets = .{ 10, 0, 0, 0 } }, .prefix = 8, .interface_id = 1 });
    try routes.add(.{ .network = .{ .octets = .{ 10, 1, 0, 0 } }, .prefix = 16, .interface_id = 2, .metric = 20 });
    try routes.add(.{ .network = .{ .octets = .{ 10, 1, 0, 0 } }, .prefix = 16, .interface_id = 3, .metric = 5 });
    const route = routes.lookup(.{ .octets = .{ 10, 1, 2, 3 } }).?;
    try t.expectEqual(@as(u8, 3), route.interface_id);
}
