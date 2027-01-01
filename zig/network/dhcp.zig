const std = @import("std");

pub const Configuration = struct {
    address: [4]u8,
    prefix: u8,
    gateway: [4]u8,
    dns: [4]u8,
    mac: [6]u8,
    lease_seconds: u32,
    server: [4]u8,
};

pub const Lease = struct {
    config: Configuration,
    acquired_at: u64,
};

pub const ReplyError = error{ Truncated, InvalidPacket, Nak, MissingLease, WrongTransaction, WrongClient };

pub const Action = enum { none, renew, rebind, expired, discover, request };
pub const retry_interval_ticks: u64 = 1000;
pub const ticks_per_second: u64 = 100;

const eth_len = 14;
const ip_len = 20;
const udp_len = 8;
const bootp_len = 236;
const cookie = [_]u8{ 99, 130, 83, 99 };

fn read16(bytes: []const u8, offset: usize) u16 {
    return (@as(u16, bytes[offset]) << 8) | bytes[offset + 1];
}
fn read32(bytes: []const u8, offset: usize) u32 {
    return (@as(u32, bytes[offset]) << 24) | (@as(u32, bytes[offset + 1]) << 16) |
        (@as(u32, bytes[offset + 2]) << 8) | bytes[offset + 3];
}
fn write16(bytes: []u8, offset: usize, value: u16) void {
    bytes[offset] = @truncate(value >> 8);
    bytes[offset + 1] = @truncate(value);
}
fn write32(bytes: []u8, offset: usize, value: u32) void {
    bytes[offset] = @truncate(value >> 24);
    bytes[offset + 1] = @truncate(value >> 16);
    bytes[offset + 2] = @truncate(value >> 8);
    bytes[offset + 3] = @truncate(value);
}
fn checksum(bytes: []const u8) u16 {
    var sum: u32 = 0;
    var index: usize = 0;
    while (index + 1 < bytes.len) : (index += 2) sum += read16(bytes, index);
    if (index < bytes.len) sum += @as(u32, bytes[index]) << 8;
    while (sum >> 16 != 0) sum = (sum & 0xffff) + (sum >> 16);
    return @truncate(~sum);
}

pub fn buildRequest(
    lease: Configuration,
    transaction_id: u32,
    gateway_mac: [6]u8,
    rebind: bool,
    output: []u8,
) ?usize {
    const option_bytes: usize = 4;
    const dhcp_bytes = bootp_len + 4 + option_bytes;
    const frame_len = eth_len + ip_len + udp_len + dhcp_bytes;
    if (output.len < frame_len or lease.lease_seconds == 0) return null;
    @memset(output[0..frame_len], 0);

    if (rebind) @memset(output[0..6], 0xff) else @memcpy(output[0..6], &gateway_mac);
    @memcpy(output[6..12], &lease.mac);
    write16(output, 12, 0x0800);

    const ip = eth_len;
    output[ip] = 0x45;
    write16(output, ip + 2, @intCast(ip_len + udp_len + dhcp_bytes));
    write16(output, ip + 4, @truncate(transaction_id));
    write16(output, ip + 6, if (rebind) 0x4000 else 0);
    output[ip + 8] = 64;
    output[ip + 9] = 17;
    @memcpy(output[ip + 12 .. ip + 16], &lease.address);
    if (rebind) {
        @memset(output[ip + 16 .. ip + 20], 0xff);
    } else {
        @memcpy(output[ip + 16 .. ip + 20], &lease.server);
    }
    write16(output, ip + 10, checksum(output[ip .. ip + ip_len]));

    const udp = ip + ip_len;
    write16(output, udp, 68);
    write16(output, udp + 2, 67);
    write16(output, udp + 4, @intCast(udp_len + dhcp_bytes));

    const bootp = udp + udp_len;
    output[bootp] = 1;
    output[bootp + 1] = 1;
    output[bootp + 2] = 6;
    write32(output, bootp + 4, transaction_id);
    @memcpy(output[bootp + 12 .. bootp + 16], &lease.address);
    @memcpy(output[bootp + 28 .. bootp + 34], &lease.mac);
    @memcpy(output[bootp + bootp_len .. bootp + bootp_len + 4], &cookie);
    var cursor: usize = bootp + bootp_len + 4;
    output[cursor] = 53;
    output[cursor + 1] = 1;
    output[cursor + 2] = 3; // DHCPREQUEST
    cursor += 3;
    output[cursor] = 255;
    return frame_len;
}

/// Parse only DHCPACK/NAK packets for the outstanding transaction and client.
/// Missing subnet/router/DNS options retain the last accepted values.
fn parseMessage(
    frame: []const u8,
    transaction_id: u32,
    current: Configuration,
    expected_type: u8,
) ReplyError!Configuration {
    if (frame.len < eth_len + ip_len + udp_len + bootp_len + 4) return error.Truncated;
    if (read16(frame, 12) != 0x0800) return error.InvalidPacket;
    const is_local = std.mem.eql(u8, frame[0..6], &current.mac);
    const is_broadcast = std.mem.eql(u8, frame[0..6], &[_]u8{ 255, 255, 255, 255, 255, 255 });
    if (!is_local and !is_broadcast) return error.InvalidPacket;
    const ip = eth_len;
    if (frame[ip] >> 4 != 4) return error.InvalidPacket;
    const ihl: usize = @as(usize, frame[ip] & 0x0f) * 4;
    if (ihl < ip_len or frame.len < eth_len + ihl + udp_len or frame[ip + 9] != 17) return error.InvalidPacket;
    if (checksum(frame[ip .. ip + ihl]) != 0) return error.InvalidPacket;
    const ip_total: usize = read16(frame, ip + 2);
    if (ip_total < ihl + udp_len + bootp_len + 4 or ip_total > frame.len - eth_len) return error.InvalidPacket;
    if ((read16(frame, ip + 6) & 0x3fff) != 0) return error.InvalidPacket;
    const udp = ip + ihl;
    if (read16(frame, udp) != 67 or read16(frame, udp + 2) != 68) return error.InvalidPacket;
    const udp_bytes: usize = read16(frame, udp + 4);
    if (udp_bytes < udp_len + bootp_len + 4 or udp_bytes > ip_total - ihl or udp + udp_bytes > frame.len) return error.InvalidPacket;
    const bootp = udp + udp_len;
    if (frame[bootp] != 2 or frame[bootp + 1] != 1 or frame[bootp + 2] != 6) return error.InvalidPacket;
    if (read32(frame, bootp + 4) != transaction_id) return error.WrongTransaction;
    if (!std.mem.eql(u8, frame[bootp + 28 .. bootp + 34], &current.mac)) return error.WrongClient;
    if (!std.mem.eql(u8, frame[bootp + bootp_len .. bootp + bootp_len + 4], &cookie)) return error.InvalidPacket;

    var result = current;
    const yiaddr = frame[bootp + 16 .. bootp + 20];
    if (!std.mem.eql(u8, yiaddr, &[_]u8{ 0, 0, 0, 0 })) @memcpy(&result.address, yiaddr);
    @memcpy(&result.server, frame[ip + 12 .. ip + 16]);
    var message_type: u8 = 0;
    var have_lease = false;
    var have_server = false;
    var cursor = bootp + bootp_len + 4;
    const end = udp + udp_bytes;
    while (cursor < end) {
        const kind = frame[cursor];
        cursor += 1;
        if (kind == 0) continue;
        if (kind == 255) break;
        if (cursor >= end) return error.InvalidPacket;
        const length: usize = frame[cursor];
        cursor += 1;
        if (length > end - cursor) return error.InvalidPacket;
        const option = frame[cursor .. cursor + length];
        switch (kind) {
            53 => {
                if (length != 1) return error.InvalidPacket;
                message_type = option[0];
            },
            51 => {
                if (length != 4) return error.InvalidPacket;
                result.lease_seconds = read32(option, 0);
                have_lease = result.lease_seconds != 0;
            },
            54 => {
                if (length != 4) return error.InvalidPacket;
                @memcpy(&result.server, option);
                have_server = !std.mem.eql(u8, &result.server, &[_]u8{ 0, 0, 0, 0 });
            },
            1 => {
                if (length != 4) return error.InvalidPacket;
                const mask = read32(option, 0);
                const prefix: u8 = @intCast(@clz(~mask));
                const all_ones: u32 = std.math.maxInt(u32);
                const shift: u5 = @intCast(32 - prefix);
                const expected: u32 = if (prefix == 0) 0 else all_ones << shift;
                if (mask != expected) return error.InvalidPacket;
                result.prefix = prefix;
            },
            3 => {
                if (length < 4 or length % 4 != 0) return error.InvalidPacket;
                @memcpy(&result.gateway, option[0..4]);
            },
            6 => {
                if (length < 4 or length % 4 != 0) return error.InvalidPacket;
                @memcpy(&result.dns, option[0..4]);
            },
            else => {},
        }
        cursor += length;
    }
    if (message_type == 6) return error.Nak;
    if (message_type != expected_type or !have_lease or !have_server) return error.MissingLease;
    if (std.mem.eql(u8, &result.address, &[_]u8{ 0, 0, 0, 0 }) or result.address[0] >= 224) return error.InvalidPacket;
    return result;
}

/// Parse a DHCPOFFER for the outstanding discovery transaction and client.
pub fn parseOffer(
    frame: []const u8,
    transaction_id: u32,
    client: Configuration,
) ReplyError!Configuration {
    return parseMessage(frame, transaction_id, client, 2);
}

/// Parse a DHCPACK for the outstanding request transaction and client.
pub fn parseReply(
    frame: []const u8,
    transaction_id: u32,
    current: Configuration,
) ReplyError!Configuration {
    return parseMessage(frame, transaction_id, current, 5);
}

/// Build the broadcast DHCPREQUEST that selects one validated DHCPOFFER.
pub fn buildSelectRequest(
    offered: Configuration,
    transaction_id: u32,
    output: []u8,
) ?usize {
    const options = [_]u8{
        53,                 1,                  3, // DHCPREQUEST
        50,                 4,                  offered.address[0],
        offered.address[1], offered.address[2], offered.address[3],
        54,                 4,                  offered.server[0],
        offered.server[1],  offered.server[2],  offered.server[3],
        55,                 4,                  1,
        3,                  6,                  51,
        255,
    };
    const dhcp_bytes = bootp_len + 4 + options.len;
    const frame_len = eth_len + ip_len + udp_len + dhcp_bytes;
    if (output.len < frame_len) return null;
    @memset(output[0..frame_len], 0);
    @memset(output[0..6], 0xff);
    @memcpy(output[6..12], &offered.mac);
    write16(output, 12, 0x0800);
    const ip = eth_len;
    output[ip] = 0x45;
    write16(output, ip + 2, @intCast(ip_len + udp_len + dhcp_bytes));
    write16(output, ip + 4, @truncate(transaction_id));
    write16(output, ip + 6, 0x4000);
    output[ip + 8] = 64;
    output[ip + 9] = 17;
    @memset(output[ip + 12 .. ip + 20], 0);
    write16(output, ip + 10, checksum(output[ip .. ip + ip_len]));
    const udp = ip + ip_len;
    write16(output, udp, 68);
    write16(output, udp + 2, 67);
    write16(output, udp + 4, @intCast(udp_len + dhcp_bytes));
    const bootp = udp + udp_len;
    output[bootp] = 1;
    output[bootp + 1] = 1;
    output[bootp + 2] = 6;
    write32(output, bootp + 4, transaction_id);
    write16(output, bootp + 10, 0x8000);
    @memcpy(output[bootp + 28 .. bootp + 34], &offered.mac);
    @memcpy(output[bootp + bootp_len .. bootp + bootp_len + 4], &cookie);
    @memcpy(output[bootp + bootp_len + 4 .. bootp + bootp_len + 4 + options.len], &options);
    return frame_len;
}

/// Build a broadcast DHCPDISCOVER frame with a bounded parameter request list.
pub fn buildDiscover(mac: [6]u8, transaction_id: u32, output: []u8) ?usize {
    const options = [_]u8{
        53, 1, 1, // DHCP message type: DISCOVER
        55,  4, 1, 3, 6, 51, // subnet, router, DNS, lease time
        255,
    };
    const dhcp_bytes = bootp_len + 4 + options.len;
    const frame_len = eth_len + ip_len + udp_len + dhcp_bytes;
    if (output.len < frame_len) return null;
    @memset(output[0..frame_len], 0);
    @memset(output[0..6], 0xff);
    @memcpy(output[6..12], &mac);
    write16(output, 12, 0x0800);
    const ip = eth_len;
    output[ip] = 0x45;
    write16(output, ip + 2, @intCast(ip_len + udp_len + dhcp_bytes));
    write16(output, ip + 4, @truncate(transaction_id));
    write16(output, ip + 6, 0x4000);
    output[ip + 8] = 64;
    output[ip + 9] = 17;
    @memset(output[ip + 12 .. ip + 20], 0);
    write16(output, ip + 10, checksum(output[ip .. ip + ip_len]));
    const udp = ip + ip_len;
    write16(output, udp, 68);
    write16(output, udp + 2, 67);
    write16(output, udp + 4, @intCast(udp_len + dhcp_bytes));
    const bootp = udp + udp_len;
    output[bootp] = 1;
    output[bootp + 1] = 1;
    output[bootp + 2] = 6;
    write32(output, bootp + 4, transaction_id);
    write16(output, bootp + 10, 0x8000);
    @memcpy(output[bootp + 28 .. bootp + 34], &mac);
    @memcpy(output[bootp + bootp_len .. bootp + bootp_len + 4], &cookie);
    @memcpy(output[bootp + bootp_len + 4 .. bootp + bootp_len + 4 + options.len], &options);
    return frame_len;
}

pub const LeaseManager = struct {
    lease: Lease,
    last_request: u64,
    phase: enum { bound, renewing, rebinding, expired, discovering, requesting } = .bound,

    pub fn init(configuration: Configuration, now: u64) LeaseManager {
        return .{ .lease = .{ .config = configuration, .acquired_at = now }, .last_request = now };
    }

    pub fn poll(self: *LeaseManager, now: u64) Action {
        if (self.phase == .expired) {
            self.phase = .discovering;
            self.last_request = now;
            return .discover;
        }
        if (self.phase == .discovering) {
            if (now -| self.last_request >= retry_interval_ticks) return .discover;
            return .none;
        }
        if (self.phase == .requesting) {
            if (now -| self.last_request >= retry_interval_ticks) return .request;
            return .none;
        }
        const duration = @as(u64, self.lease.config.lease_seconds) * ticks_per_second;
        const elapsed = now -| self.lease.acquired_at;
        if (elapsed >= duration) {
            self.phase = .expired;
            return .expired;
        }
        const t1 = @max(@as(u64, 1), duration / 2);
        const t2 = @max(t1 + 1, duration -| duration / 8);
        if (elapsed >= t2) {
            self.phase = .rebinding;
            if (now -| self.last_request >= retry_interval_ticks) return .rebind;
            return .none;
        }
        if (elapsed >= t1) {
            self.phase = .renewing;
            if (now -| self.last_request >= retry_interval_ticks) return .renew;
        }
        return .none;
    }

    pub fn expire(self: *LeaseManager) void {
        self.phase = .expired;
    }

    pub fn requestSent(self: *LeaseManager, now: u64) void {
        self.last_request = now;
    }

    pub fn beginRequest(self: *LeaseManager, now: u64) void {
        self.phase = .requesting;
        self.last_request = now;
    }

    pub fn apply(self: *LeaseManager, configuration: Configuration, now: u64) void {
        self.lease = .{ .config = configuration, .acquired_at = now };
        self.last_request = now;
        self.phase = .bound;
    }
};

test "DHCP renewal and rebinding requests carry the existing client address" {
    const testing = std.testing;
    const config = Configuration{
        .address = .{ 10, 0, 2, 15 },
        .prefix = 24,
        .gateway = .{ 10, 0, 2, 2 },
        .dns = .{ 10, 0, 2, 3 },
        .mac = .{ 0x52, 0x54, 0, 0x12, 0x34, 0x56 },
        .lease_seconds = 120,
        .server = .{ 10, 0, 2, 2 },
    };
    var frame: [600]u8 = undefined;
    const gateway_mac = [_]u8{ 0x52, 0x55, 0x0a, 0, 2, 2 };
    const renew_len = buildRequest(config, 0x12345678, gateway_mac, false, &frame).?;
    try testing.expectEqual(@as(u16, 68), read16(&frame, 34));
    try testing.expectEqual(@as(u16, 67), read16(&frame, 36));
    try testing.expectEqualSlices(u8, &config.address, frame[42 + 12 .. 42 + 16]);
    try testing.expectEqualSlices(u8, &config.server, frame[26 + 16 .. 26 + 20]);
    try testing.expectEqual(@as(u8, 3), frame[42 + bootp_len + 6]);
    const rebind_len = buildRequest(config, 0x12345678, gateway_mac, true, &frame).?;
    try testing.expect(rebind_len < renew_len);
    try testing.expectEqualSlices(u8, &[_]u8{0xff} ** 6, frame[0..6]);
    try testing.expectEqualSlices(u8, &[_]u8{0xff} ** 4, frame[30..34]);
}

test "lease manager follows T1 renewal T2 rebinding and expiry with bounded retries" {
    const testing = std.testing;
    const config = Configuration{
        .address = .{ 10, 0, 2, 15 },
        .prefix = 24,
        .gateway = .{ 10, 0, 2, 2 },
        .dns = .{ 10, 0, 2, 3 },
        .mac = .{ 2, 0, 0, 0, 0, 1 },
        .lease_seconds = 100,
        .server = .{ 10, 0, 2, 2 },
    };
    var manager = LeaseManager.init(config, 100);
    try testing.expectEqual(Action.none, manager.poll(5099));
    try testing.expectEqual(Action.renew, manager.poll(5100));
    manager.requestSent(5100);
    try testing.expectEqual(Action.none, manager.poll(6000));
    try testing.expectEqual(Action.rebind, manager.poll(8850));
    manager.requestSent(8850);
    try testing.expectEqual(Action.expired, manager.poll(10100));
    manager.apply(config, 10100);
    try testing.expectEqual(Action.none, manager.poll(10101));
}

test "DHCPACK parser validates transaction and client then refreshes lease parameters" {
    const testing = std.testing;
    const current = Configuration{
        .address = .{ 10, 0, 2, 15 },
        .prefix = 24,
        .gateway = .{ 10, 0, 2, 2 },
        .dns = .{ 10, 0, 2, 3 },
        .mac = .{ 0x52, 0x54, 0, 0x12, 0x34, 0x56 },
        .lease_seconds = 60,
        .server = .{ 10, 0, 2, 2 },
    };
    var frame: [400]u8 = [_]u8{0} ** 400;
    @memset(frame[0..6], 0xff);
    @memcpy(frame[6..12], &current.mac);
    write16(&frame, 12, 0x0800);
    const ip: usize = 14;
    frame[ip] = 0x45;
    frame[ip + 8] = 64;
    frame[ip + 9] = 17;
    @memcpy(frame[ip + 12 .. ip + 16], &current.server);
    @memcpy(frame[ip + 16 .. ip + 20], &current.address);
    const udp: usize = ip + 20;
    write16(&frame, udp, 67);
    write16(&frame, udp + 2, 68);
    const bootp: usize = udp + 8;
    frame[bootp] = 2;
    frame[bootp + 1] = 1;
    frame[bootp + 2] = 6;
    write32(&frame, bootp + 4, 0x12345678);
    @memcpy(frame[bootp + 16 .. bootp + 20], &current.address);
    @memcpy(frame[bootp + 28 .. bootp + 34], &current.mac);
    @memcpy(frame[bootp + bootp_len .. bootp + bootp_len + 4], &cookie);
    var cursor = bootp + bootp_len + 4;
    const options = [_]u8{
        53,  1,   5,
        51,  4,   0,
        0,   0,   120,
        54,  4,   10,
        0,   2,   2,
        1,   4,   255,
        255, 255, 0,
        3,   4,   10,
        0,   2,   2,
        6,   4,   10,
        0,   2,   3,
        255,
    };
    @memcpy(frame[cursor .. cursor + options.len], &options);
    cursor += options.len;
    const udp_bytes = cursor - udp;
    const ip_bytes = 20 + udp_bytes;
    write16(&frame, udp + 4, @intCast(udp_bytes));
    write16(&frame, ip + 2, @intCast(ip_bytes));
    write16(&frame, ip + 10, checksum(frame[ip .. ip + 20]));
    const parsed = try parseReply(frame[0 .. 14 + ip_bytes], 0x12345678, current);
    try testing.expectEqual(@as(u32, 120), parsed.lease_seconds);
    try testing.expectEqual(@as(u8, 24), parsed.prefix);
    try testing.expectEqualSlices(u8, &current.gateway, &parsed.gateway);
    try testing.expectError(error.WrongTransaction, parseReply(frame[0 .. 14 + ip_bytes], 0x12345679, current));

    frame[bootp + bootp_len + 6] = 6; // DHCPNAK message type
    try testing.expectError(error.Nak, parseReply(frame[0 .. 14 + ip_bytes], 0x12345678, current));
}

test "DHCP rediscovery emits a broadcast DHCPDISCOVER with client identity" {
    const testing = std.testing;
    const mac = [_]u8{ 0x52, 0x54, 0, 0x12, 0x34, 0x56 };
    var frame: [400]u8 = undefined;
    const length = buildDiscover(mac, 0xabcdef01, &frame) orelse return error.TestUnexpectedResult;
    try testing.expectEqualSlices(u8, &[_]u8{255} ** 6, frame[0..6]);
    try testing.expectEqual(@as(u16, 68), read16(&frame, 34));
    try testing.expectEqual(@as(u16, 67), read16(&frame, 36));
    try testing.expectEqual(@as(u32, 0xabcdef01), read32(&frame, 42 + 4));
    try testing.expectEqualSlices(u8, &mac, frame[42 + 28 .. 42 + 34]);
    try testing.expectEqual(@as(u8, 1), frame[42 + bootp_len + 6]);
    try testing.expectEqual(@as(u16, 0), checksum(frame[14..34]));
    try testing.expect(length <= frame.len);
}

test "expired DHCP lease enters bounded rediscovery retry state" {
    const testing = std.testing;
    const config = Configuration{
        .address = .{ 10, 0, 2, 15 },
        .prefix = 24,
        .gateway = .{ 10, 0, 2, 2 },
        .dns = .{ 10, 0, 2, 3 },
        .mac = .{ 2, 0, 0, 0, 0, 1 },
        .lease_seconds = 10,
        .server = .{ 10, 0, 2, 2 },
    };
    var manager = LeaseManager.init(config, 100);
    try testing.expectEqual(Action.expired, manager.poll(1100));
    try testing.expectEqual(Action.discover, manager.poll(1101));
    manager.requestSent(1101);
    try testing.expectEqual(Action.none, manager.poll(2100));
    try testing.expectEqual(Action.discover, manager.poll(2101));
    manager.requestSent(2101);
    manager.beginRequest(2200);
    try testing.expectEqual(Action.none, manager.poll(3199));
    try testing.expectEqual(Action.request, manager.poll(3200));
    manager.requestSent(3200);
    manager.apply(config, 3300);
    try testing.expectEqual(Action.none, manager.poll(3301));
}

test "DHCP selecting request broadcasts requested address and server identifier" {
    const testing = std.testing;
    const offered = Configuration{
        .address = .{ 10, 0, 2, 77 },
        .prefix = 24,
        .gateway = .{ 10, 0, 2, 2 },
        .dns = .{ 10, 0, 2, 3 },
        .mac = .{ 2, 0, 0, 0, 0, 1 },
        .lease_seconds = 120,
        .server = .{ 10, 0, 2, 2 },
    };
    var frame: [400]u8 = undefined;
    const length = buildSelectRequest(offered, 0x12345678, &frame) orelse return error.TestUnexpectedResult;
    try testing.expect(length <= frame.len);
    try testing.expectEqualSlices(u8, &[_]u8{255} ** 6, frame[0..6]);
    try testing.expectEqualSlices(u8, &offered.address, frame[42 + bootp_len + 4 + 5 .. 42 + bootp_len + 4 + 9]);
    try testing.expectEqualSlices(u8, &offered.server, frame[42 + bootp_len + 4 + 11 .. 42 + bootp_len + 4 + 15]);
    try testing.expectEqual(@as(u8, 3), frame[42 + bootp_len + 4 + 2]);
}

test "DHCP offer parser validates discovery transaction and extracts offered configuration" {
    const testing = std.testing;
    const client = Configuration{
        .address = .{ 0, 0, 0, 0 },
        .prefix = 0,
        .gateway = .{ 0, 0, 0, 0 },
        .dns = .{ 0, 0, 0, 0 },
        .mac = .{ 0x52, 0x54, 0, 0x12, 0x34, 0x56 },
        .lease_seconds = 0,
        .server = .{ 0, 0, 0, 0 },
    };
    var frame: [400]u8 = [_]u8{0} ** 400;
    @memset(frame[0..6], 0xff);
    @memcpy(frame[6..12], &client.mac);
    write16(&frame, 12, 0x0800);
    const ip: usize = 14;
    frame[ip] = 0x45;
    frame[ip + 8] = 64;
    frame[ip + 9] = 17;
    const server = [_]u8{ 10, 0, 2, 2 };
    @memcpy(frame[ip + 12 .. ip + 16], &server);
    @memcpy(frame[ip + 16 .. ip + 20], &[_]u8{ 255, 255, 255, 255 });
    const udp: usize = ip + 20;
    write16(&frame, udp, 67);
    write16(&frame, udp + 2, 68);
    const bootp: usize = udp + 8;
    frame[bootp] = 2;
    frame[bootp + 1] = 1;
    frame[bootp + 2] = 6;
    write32(&frame, bootp + 4, 0x11223344);
    @memcpy(frame[bootp + 16 .. bootp + 20], &[_]u8{ 10, 0, 2, 77 });
    @memcpy(frame[bootp + 28 .. bootp + 34], &client.mac);
    @memcpy(frame[bootp + bootp_len .. bootp + bootp_len + 4], &cookie);
    const options = [_]u8{
        53,  1,   2,  51, 4, 0,  0,   0, 120,
        54,  4,   10, 0,  2, 2,  1,   4, 255,
        255, 255, 0,  3,  4, 10, 0,   2, 2,
        6,   4,   10, 0,  2, 3,  255,
    };
    const option_start = bootp + bootp_len + 4;
    @memcpy(frame[option_start .. option_start + options.len], &options);
    const udp_bytes = 8 + bootp_len + 4 + options.len;
    const ip_bytes = 20 + udp_bytes;
    write16(&frame, udp + 4, @intCast(udp_bytes));
    write16(&frame, ip + 2, @intCast(ip_bytes));
    write16(&frame, ip + 10, checksum(frame[ip .. ip + 20]));
    const offered = try parseOffer(frame[0 .. 14 + ip_bytes], 0x11223344, client);
    try testing.expectEqualSlices(u8, &[_]u8{ 10, 0, 2, 77 }, &offered.address);
    try testing.expectEqualSlices(u8, &server, &offered.server);
    try testing.expectEqual(@as(u32, 120), offered.lease_seconds);
    try testing.expectEqual(@as(u8, 24), offered.prefix);
    try testing.expectError(error.WrongTransaction, parseOffer(frame[0 .. 14 + ip_bytes], 0x11223345, client));
}
