const types = @import("types.zig");
pub const capacity: usize = 32;
pub const Error = error{ InvalidAddress, CapacityExceeded };
const Entry = struct { address: types.IPv4, mac: types.MacAddress, valid: bool = false, updated_at: u64 = 0 };
pub const Cache = struct {
    entries: [capacity]Entry = [_]Entry{.{ .address = .{ .octets = .{ 0, 0, 0, 0 } }, .mac = .{ .octets = .{ 0, 0, 0, 0, 0, 0 } }, .valid = false }} ** capacity,
    pub fn learn(self: *Cache, address: types.IPv4, mac: types.MacAddress, now: u64) Error!void {
        if (address.value() == 0 or !mac.isUnicast()) return error.InvalidAddress;
        var free: ?usize = null;
        for (&self.entries, 0..) |*entry, i| {
            if (entry.valid and entry.address.eql(address)) {
                entry.mac = mac;
                entry.updated_at = now;
                return;
            }
            if (!entry.valid and free == null) free = i;
        }
        const slot = free orelse return error.CapacityExceeded;
        self.entries[slot] = .{ .address = address, .mac = mac, .valid = true, .updated_at = now };
    }
    pub fn lookup(self: *const Cache, address: types.IPv4) ?types.MacAddress {
        for (self.entries) |entry| if (entry.valid and entry.address.eql(address)) return entry.mac;
        return null;
    }
};

test "ARP neighbor cache updates and resolves only valid unicast mappings" {
    const t = @import("std").testing;
    var cache = Cache{};
    const ip = types.IPv4{ .octets = .{ 192, 0, 2, 5 } };
    const mac = types.MacAddress{ .octets = .{ 2, 1, 2, 3, 4, 5 } };
    try cache.learn(ip, mac, 10);
    try t.expect(types.MacAddress.eql(mac, cache.lookup(ip).?));
    try t.expectError(error.InvalidAddress, cache.learn(ip, .{ .octets = .{ 0, 0, 0, 0, 0, 0 } }, 11));
}
