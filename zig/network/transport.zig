//! Bounded Ethernet/IPv4/TCP wire-path codec. It owns no DMA buffers and
//! does not claim to provide a socket syscall or a running TCP service.
const ethernet = @import("ethernet.zig");
const ipv4 = @import("ipv4.zig");
const tcp = @import("tcp.zig");
const types = @import("types");

pub const Error = ethernet.Error || ipv4.Error || tcp.Error || error{
    UnsupportedEtherType,
    UnsupportedProtocol,
};

pub const Parsed = struct {
    frame: ethernet.Frame,
    ip: ipv4.Header,
    segment: tcp.Segment,
};

pub const max_tcp_packet_bytes: usize = 20 + tcp.max_stream_payload;
pub const max_ethernet_frame_bytes: usize = ethernet.header_len + 20 + max_tcp_packet_bytes;

/// Build one Ethernet-II / IPv4 / TCP frame into caller-owned storage.
pub fn encode(
    source_mac: types.MacAddress,
    destination_mac: types.MacAddress,
    source_ip: [4]u8,
    destination_ip: [4]u8,
    source_port: u16,
    destination_port: u16,
    sequence: u32,
    acknowledgement: u32,
    flags: u9,
    window: u16,
    payload: []const u8,
    identification: u16,
    output: []u8,
) Error![]const u8 {
    var tcp_bytes: [max_tcp_packet_bytes]u8 = undefined;
    const segment = try tcp.encode(
        source_port,
        destination_port,
        sequence,
        acknowledgement,
        flags,
        window,
        payload,
        source_ip,
        destination_ip,
        &tcp_bytes,
    );
    var ip_bytes: [20 + max_tcp_packet_bytes]u8 = undefined;
    const packet = try ipv4.encode(source_ip, destination_ip, 6, segment, identification, &ip_bytes);
    return try ethernet.encode(destination_mac, source_mac, 0x0800, packet, output);
}

/// Validate every encapsulation layer before exposing the TCP payload slice.
pub fn parse(bytes: []const u8) Error!Parsed {
    const frame = try ethernet.parse(bytes);
    if (frame.ether_type != 0x0800) return error.UnsupportedEtherType;
    const ip = try ipv4.parse(frame.payload);
    if (ip.protocol != 6) return error.UnsupportedProtocol;
    const segment = try tcp.parse(ip.payload, ip.source, ip.destination);
    return .{ .frame = frame, .ip = ip, .segment = segment };
}

test "TCP packet path roundtrips Ethernet IPv4 and TCP with checksums" {
    const t = @import("std").testing;
    const local_mac = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 1 } };
    const peer_mac = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 2 } };
    const local_ip = [4]u8{ 10, 0, 2, 15 };
    const peer_ip = [4]u8{ 10, 0, 2, 2 };
    var bytes: [max_ethernet_frame_bytes]u8 = undefined;
    const encoded = try encode(
        local_mac,
        peer_mac,
        local_ip,
        peer_ip,
        40000,
        443,
        100,
        0,
        0x002,
        4096,
        "syn-payload",
        0x1234,
        &bytes,
    );
    const parsed = try parse(encoded);
    try t.expect(types.MacAddress.eql(peer_mac, parsed.frame.destination));
    try t.expect(types.MacAddress.eql(local_mac, parsed.frame.source));
    try t.expectEqualSlices(u8, &local_ip, &parsed.ip.source);
    try t.expectEqualSlices(u8, &peer_ip, &parsed.ip.destination);
    try t.expectEqual(@as(u8, 6), parsed.ip.protocol);
    try t.expectEqual(@as(u16, 40000), parsed.segment.source_port);
    try t.expectEqual(@as(u16, 443), parsed.segment.destination_port);
    try t.expectEqual(@as(u9, 2), parsed.segment.flags);
    try t.expectEqualStrings("syn-payload", parsed.segment.payload);
}

test "TCP packet path rejects non-IPv4 Ethernet frames" {
    const t = @import("std").testing;
    const local_mac = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 1 } };
    const peer_mac = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 2 } };
    var bytes: [64]u8 = undefined;
    const encoded = try ethernet.encode(local_mac, peer_mac, 0x86dd, "ipv6", &bytes);
    try t.expectError(error.UnsupportedEtherType, parse(encoded));
}
