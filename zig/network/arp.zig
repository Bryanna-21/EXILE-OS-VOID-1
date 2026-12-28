const types = @import("types.zig");
pub const capacity: usize = 32;
pub const Error = error{ InvalidAddress, CapacityExceeded, MalformedPacket };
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

/// Build a standard Ethernet/IPv4 ARP request payload.
pub fn buildRequest(sender_mac: types.MacAddress, sender_ip: types.IPv4, target_ip: types.IPv4, output: *[28]u8) void {
    @memset(output, 0);
    output[1] = 1;
    output[2] = 0x08;
    output[4] = 6;
    output[5] = 4;
    output[7] = 1;
    @memcpy(output[8..14], &sender_mac.octets);
    @memcpy(output[14..18], &sender_ip.octets);
    @memcpy(output[24..28], &target_ip.octets);
}

/// Validate that an ARP reply is addressed to this interface and answers its query.
pub fn isReply(payload: []const u8, sender_ip: types.IPv4, target_ip: types.IPv4, target_mac: types.MacAddress) Error!types.MacAddress {
    if (payload.len < 28 or payload[0] != 0 or payload[1] != 1 or
        payload[2] != 0x08 or payload[3] != 0 or payload[4] != 6 or
        payload[5] != 4 or payload[6] != 0 or payload[7] != 2)
    {
        return error.MalformedPacket;
    }
    var reply_mac: [6]u8 = undefined;
    @memcpy(&reply_mac, payload[8..14]);
    var reply_ip: [4]u8 = undefined;
    @memcpy(&reply_ip, payload[14..18]);
    var recipient_mac: [6]u8 = undefined;
    @memcpy(&recipient_mac, payload[18..24]);
    var recipient_ip: [4]u8 = undefined;
    @memcpy(&recipient_ip, payload[24..28]);
    const mac = types.MacAddress{ .octets = reply_mac };
    if (!mac.isUnicast() or !types.IPv4.eql(.{ .octets = reply_ip }, sender_ip) or
        !types.MacAddress.eql(.{ .octets = recipient_mac }, target_mac) or
        !types.IPv4.eql(.{ .octets = recipient_ip }, target_ip))
    {
        return error.MalformedPacket;
    }
    return mac;
}

test "ARP request encoding and reply validation bind both endpoints" {
    const t = @import("std").testing;
    const local_mac = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 1 } };
    const peer_mac = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 2 } };
    const local_ip = types.IPv4{ .octets = .{ 10, 0, 2, 15 } };
    const peer_ip = types.IPv4{ .octets = .{ 10, 0, 2, 2 } };
    var request: [28]u8 = undefined;
    buildRequest(local_mac, local_ip, peer_ip, &request);
    try t.expectEqual(@as(u16, 1), (@as(u16, request[6]) << 8) | request[7]);
    const reply = [_]u8{ 0, 1, 8, 0, 6, 4, 0, 2, 2, 0, 0, 0, 0, 2, 10, 0, 2, 2, 2, 0, 0, 0, 0, 1, 10, 0, 2, 15 };
    try t.expect(types.MacAddress.eql(peer_mac, try isReply(&reply, peer_ip, local_ip, local_mac)));
    var padded_reply = [_]u8{0} ** 46;
    @memcpy(padded_reply[0..reply.len], &reply);
    try t.expect(types.MacAddress.eql(peer_mac, try isReply(&padded_reply, peer_ip, local_ip, local_mac)));
}
