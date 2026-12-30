//! Bounded active TCP client sessions over the Ethernet/IPv4/TCP codec.
const std = @import("std");
const tcp = @import("tcp.zig");
const transport = @import("transport.zig");
const types = @import("types");

pub const MAX_CONNECTIONS: usize = 4;
pub const Error = tcp.ConnectionError || transport.Error || error{
    CapacityExceeded,
    InvalidHandle,
    WrongPeer,
    NoConnection,
};
pub const Handle = struct { slot: usize, generation: u32 };
const Slot = struct {
    active: bool = false,
    generation: u32 = 1,
    connection: tcp.Connection = .{},
    local_mac: types.MacAddress = .{ .octets = .{ 0, 0, 0, 0, 0, 0 } },
    remote_mac: types.MacAddress = .{ .octets = .{ 0, 0, 0, 0, 0, 0 } },
    ip_id: u16 = 1,
};
fn nextGeneration(value: u32) u32 {
    const next = value +% 1;
    return if (next == 0) 1 else next;
}
fn usableIp(ip: [4]u8) bool {
    return ip[0] != 0 and ip[0] < 224;
}
pub const Manager = struct {
    slots: [MAX_CONNECTIONS]Slot = [_]Slot{.{}} ** MAX_CONNECTIONS,
    /// Diagnostic counters let the service distinguish a peer reset from a
    /// local retransmission timeout without exposing internal slot identities.
    reset_count: u32 = 0,
    timeout_count: u32 = 0,

    pub fn activeCount(self: *const Manager) usize {
        var count: usize = 0;
        for (self.slots) |slot| {
            if (slot.active) count += 1;
        }
        return count;
    }

    fn get(self: *Manager, handle: Handle) Error!*Slot {
        if (handle.slot >= MAX_CONNECTIONS) return error.InvalidHandle;
        const slot = &self.slots[handle.slot];
        if (!slot.active or slot.generation != handle.generation) return error.InvalidHandle;
        return slot;
    }
    fn emit(
        slot: *Slot,
        seq: u32,
        ack: u32,
        flags: u9,
        output: []u8,
    ) Error![]const u8 {
        const c = &slot.connection;
        const frame = try transport.encode(
            slot.local_mac,
            slot.remote_mac,
            c.local_address,
            c.remote_address,
            c.local_port,
            c.remote_port,
            seq,
            ack,
            flags,
            @intCast(tcp.max_stream_payload),
            "",
            slot.ip_id,
            output,
        );
        slot.ip_id +%= 1;
        return frame;
    }

    /// Create an active-open session and return its initial SYN frame.
    pub fn connect(
        self: *Manager,
        local_mac: types.MacAddress,
        remote_mac: types.MacAddress,
        local_ip: [4]u8,
        remote_ip: [4]u8,
        local_port: u16,
        remote_port: u16,
        initial_sequence: u32,
        now: u64,
        output: []u8,
    ) Error!struct { handle: Handle, frame: []const u8 } {
        if (!usableIp(local_ip) or !usableIp(remote_ip) or local_port == 0 or remote_port == 0) return error.WrongPeer;
        for (&self.slots, 0..) |*slot, i| {
            if (slot.active) continue;
            slot.active = true;
            slot.local_mac = local_mac;
            slot.remote_mac = remote_mac;
            slot.ip_id = 1;
            _ = slot.connection.activeOpen(
                local_ip,
                remote_ip,
                local_port,
                remote_port,
                initial_sequence,
                now,
            ) catch {
                slot.active = false;
                return error.NoConnection;
            };
            const frame = emit(slot, initial_sequence, 0, 0x002, output) catch |err| {
                slot.active = false;
                slot.connection = .{};
                return err;
            };
            return .{ .handle = .{ .slot = i, .generation = slot.generation }, .frame = frame };
        }
        return error.CapacityExceeded;
    }

    /// Feed one received Ethernet frame. Matching SYN-ACK/data/FIN segments
    /// advance the connection and produce an ACK frame when required.
    pub fn ingest(self: *Manager, frame: []const u8, output: []u8, now: u64) Error!?[]const u8 {
        const packet = try transport.parse(frame);
        for (&self.slots) |*slot| {
            if (!slot.active) continue;
            const c = &slot.connection;
            if (!types.MacAddress.eql(packet.frame.source, slot.remote_mac) or
                !types.MacAddress.eql(packet.frame.destination, slot.local_mac))
            {
                continue;
            }
            if (!std.mem.eql(u8, &packet.ip.source, &c.remote_address) or
                !std.mem.eql(u8, &packet.ip.destination, &c.local_address) or
                packet.segment.source_port != c.remote_port or packet.segment.destination_port != c.local_port)
            {
                continue;
            }
            const action = c.onSegment(packet.ip.source, packet.ip.destination, packet.segment, now) catch |err| return err;
            switch (action) {
                .connected, .acknowledge_data, .acknowledge_peer_close, .send_ack, .duplicate_ack => return try emit(slot, c.send_next, c.receive_next, 0x010, output),
                .reset => {
                    slot.active = false;
                    slot.connection = .{};
                    slot.generation = nextGeneration(slot.generation);
                    self.reset_count +%= 1;
                    return null;
                },
                else => return null,
            }
        }
        return null;
    }

    /// Drive the bounded retransmission/TIME_WAIT clock from the resident
    /// network service's monotonic tick source.
    pub fn pollTimeouts(self: *Manager, now: u64, output: []u8) Error!?[]const u8 {
        for (&self.slots) |*slot| {
            if (!slot.active) continue;
            const c = &slot.connection;
            switch (c.onTimeout(now)) {
                .retransmit => {
                    const syn = c.state == .syn_sent;
                    return try emit(slot, if (syn) c.send_unacked else c.send_next -% 1, c.receive_next, if (syn) 0x002 else 0x011, output);
                },
                .timed_out, .closed, .reset => {
                    if (c.state == .reset) self.timeout_count +%= 1;
                    slot.active = false;
                    slot.connection = .{};
                    slot.generation = nextGeneration(slot.generation);
                },
                else => {},
            }
        }
        return null;
    }
    pub fn read(self: *Manager, handle: Handle, output: []u8) Error!usize {
        return (try get(self, handle)).connection.read(output);
    }
    pub fn state(self: *Manager, handle: Handle) Error!tcp.State {
        return (try get(self, handle)).connection.state;
    }
    pub fn close(self: *Manager, handle: Handle, now: u64, output: []u8) Error![]const u8 {
        const slot = try get(self, handle);
        _ = try slot.connection.close(now);
        return try emit(slot, slot.connection.send_next -% 1, slot.connection.receive_next, 0x011, output);
    }
    pub fn release(self: *Manager, handle: Handle) Error!void {
        const slot = try get(self, handle);
        slot.active = false;
        slot.connection = .{};
        slot.generation = nextGeneration(slot.generation);
    }
};

test "TCP session engine emits SYN, completes handshake and receives ordered data" {
    const t = std.testing;
    const lm = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 1 } };
    const rm = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 2 } };
    const lip = [4]u8{ 10, 0, 2, 15 };
    const rip = [4]u8{ 10, 0, 2, 2 };
    var manager = Manager{};
    var tx: [1600]u8 = undefined;
    var rx: [1600]u8 = undefined;
    const opened = try manager.connect(
        lm,
        rm,
        lip,
        rip,
        41000,
        443,
        100,
        0,
        &tx,
    );
    try t.expectEqual(@as(u9, 2), (try transport.parse(opened.frame)).segment.flags);
    const syn_ack = try transport.encode(
        rm,
        lm,
        rip,
        lip,
        443,
        41000,
        900,
        101,
        0x012,
        4096,
        "",
        2,
        &rx,
    );
    const ack = (try manager.ingest(syn_ack, &tx, 1)).?;
    const ack_packet = try transport.parse(ack);
    try t.expectEqual(@as(u9, 0x010), ack_packet.segment.flags);
    try t.expectEqual(@as(u32, 901), ack_packet.segment.acknowledgement);
    try t.expectEqual(tcp.State.established, try manager.state(opened.handle));
    const data = try transport.encode(
        rm,
        lm,
        rip,
        lip,
        443,
        41000,
        901,
        101,
        0x010,
        4096,
        "hello",
        3,
        &rx,
    );
    _ = (try manager.ingest(data, &tx, 2)).?;
    var received: [8]u8 = undefined;
    const count = try manager.read(opened.handle, &received);
    try t.expectEqualStrings("hello", received[0..count]);
}

test "TCP session engine retransmits SYN finitely and invalidates expired handle" {
    const t = std.testing;
    const lm = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 1 } };
    const rm = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 2 } };
    var manager = Manager{};
    var output: [1600]u8 = undefined;
    const opened = try manager.connect(
        lm,
        rm,
        .{ 10, 0, 2, 15 },
        .{ 10, 0, 2, 2 },
        42000,
        80,
        7,
        0,
        &output,
    );
    const retry = (try manager.pollTimeouts(tcp.initial_rto_ticks, &output)).?;
    try t.expectEqual(@as(u9, 2), (try transport.parse(retry)).segment.flags);
    var now: u64 = tcp.initial_rto_ticks;
    for (0..tcp.max_retries) |_| {
        now = manager.slots[opened.handle.slot].connection.retransmit_deadline;
        _ = try manager.pollTimeouts(now, &output);
    }
    now = manager.slots[opened.handle.slot].connection.retransmit_deadline;
    _ = try manager.pollTimeouts(now, &output);
    try t.expectError(error.InvalidHandle, manager.state(opened.handle));
}

test "peer RST retires a TCP session and invalidates its generation handle" {
    const t = std.testing;
    const lm = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 1 } };
    const rm = types.MacAddress{ .octets = .{ 2, 0, 0, 0, 0, 2 } };
    const lip = [4]u8{ 10, 0, 2, 15 };
    const rip = [4]u8{ 10, 0, 2, 2 };
    var manager = Manager{};
    var tx: [1600]u8 = undefined;
    var rx: [1600]u8 = undefined;
    const opened = try manager.connect(lm, rm, lip, rip, 43000, 65000, 123, 0, &tx);
    const rst = try transport.encode(rm, lm, rip, lip, 65000, 43000, 0, 124, 0x014, 0, "", 9, &rx);
    try t.expect((try manager.ingest(rst, &tx, 1)) == null);
    try t.expectEqual(@as(u32, 1), manager.reset_count);
    try t.expectEqual(@as(usize, 0), manager.activeCount());
    try t.expectError(error.InvalidHandle, manager.state(opened.handle));
}
