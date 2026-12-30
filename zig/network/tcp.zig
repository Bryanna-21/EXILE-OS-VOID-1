const checksum = @import("checksum.zig");
pub const Error = error{ Truncated, InvalidHeaderLength, InvalidChecksum, OutputTooSmall, PayloadTooLarge };
pub const Segment = struct { source_port: u16, destination_port: u16, sequence: u32, acknowledgement: u32, flags: u9, window: u16, payload: []const u8 };
fn read16(b: []const u8, i: usize) u16 {
    return (@as(u16, b[i]) << 8) | b[i + 1];
}
fn read32(b: []const u8, i: usize) u32 {
    return (@as(u32, b[i]) << 24) | (@as(u32, b[i + 1]) << 16) | (@as(u32, b[i + 2]) << 8) | b[i + 3];
}
fn accumulate(initial: u64, bytes: []const u8) u64 {
    var sum = initial;
    var i: usize = 0;
    while (i + 1 < bytes.len) : (i += 2) sum += (@as(u16, bytes[i]) << 8) | bytes[i + 1];
    if (i < bytes.len) sum += @as(u16, bytes[i]) << 8;
    return sum;
}
fn write16(b: []u8, i: usize, value: u16) void {
    b[i] = @truncate(value >> 8);
    b[i + 1] = @truncate(value);
}
fn write32(b: []u8, i: usize, value: u32) void {
    b[i] = @truncate(value >> 24);
    b[i + 1] = @truncate(value >> 16);
    b[i + 2] = @truncate(value >> 8);
    b[i + 3] = @truncate(value);
}

/// Encode a bounded TCP segment with a 20-byte header and a valid IPv4
/// pseudo-header checksum. Options are intentionally not emitted.
pub fn encode(
    source_port: u16,
    destination_port: u16,
    sequence: u32,
    acknowledgement: u32,
    flags: u9,
    window: u16,
    payload: []const u8,
    source: [4]u8,
    destination: [4]u8,
    output: []u8,
) Error![]const u8 {
    if (payload.len > 65515) return error.PayloadTooLarge;
    const total = 20 + payload.len;
    if (output.len < total) return error.OutputTooSmall;
    @memset(output[0..total], 0);
    write16(output, 0, source_port);
    write16(output, 2, destination_port);
    write32(output, 4, sequence);
    write32(output, 8, acknowledgement);
    output[12] = 0x50 | @as(u8, @truncate(flags >> 8));
    output[13] = @truncate(flags);
    write16(output, 14, window);
    @memcpy(output[20..total], payload);

    var pseudo: [12]u8 = undefined;
    @memcpy(pseudo[0..4], &source);
    @memcpy(pseudo[4..8], &destination);
    pseudo[8] = 0;
    pseudo[9] = 6;
    pseudo[10] = @truncate(total >> 8);
    pseudo[11] = @truncate(total);
    var sum = accumulate(0, &pseudo);
    sum = accumulate(sum, output[0..total]);
    while (sum >> 16 != 0) sum = (sum & 0xffff) + (sum >> 16);
    write16(output, 16, @truncate(~sum));
    return output[0..total];
}

pub fn parse(packet: []const u8, source: [4]u8, destination: [4]u8) Error!Segment {
    if (packet.len < 20) return error.Truncated;
    const header_len: usize = @as(usize, packet[12] >> 4) * 4;
    if (header_len < 20 or header_len > packet.len) return error.InvalidHeaderLength;
    var pseudo: [12]u8 = undefined;
    @memcpy(pseudo[0..4], &source);
    @memcpy(pseudo[4..8], &destination);
    pseudo[8] = 0;
    pseudo[9] = 6;
    pseudo[10] = @truncate(packet.len >> 8);
    pseudo[11] = @truncate(packet.len);
    var sum = accumulate(0, &pseudo);
    sum = accumulate(sum, packet);
    while (sum >> 16 != 0) sum = (sum & 0xffff) + (sum >> 16);
    if (@as(u16, @truncate(~sum)) != 0) return error.InvalidChecksum;
    const flags: u9 = (@as(u9, packet[12] & 1) << 8) | packet[13];
    return .{ .source_port = read16(packet, 0), .destination_port = read16(packet, 2), .sequence = read32(packet, 4), .acknowledgement = read32(packet, 8), .flags = flags, .window = read16(packet, 14), .payload = packet[header_len..] };
}
test "TCP parser rejects truncated and malformed headers" {
    const t = @import("std").testing;
    const packet = [_]u8{0} ** 19;
    try t.expectError(error.Truncated, parse(&packet, .{ 0, 0, 0, 0 }, .{ 0, 0, 0, 0 }));
}

pub const State = enum {
    closed,
    syn_sent,
    established,
    fin_wait_1,
    fin_wait_2,
    closing,
    close_wait,
    last_ack,
    time_wait,
    reset,
};

pub const Action = enum {
    none,
    send_syn,
    send_syn_ack,
    send_ack,
    connected,
    data_received,
    acknowledge_data,
    acknowledge_peer_close,
    send_fin,
    closed,
    retransmit,
    timed_out,
    reset,
    duplicate_ack,
};

pub const ConnectionError = error{
    InvalidState,
    WrongPeer,
    UnexpectedSyn,
    InvalidAcknowledgement,
    ReceiveWindowFull,
    PayloadTooLarge,
};

pub const max_stream_payload: usize = 1024;
pub const max_retries: u8 = 4;
pub const initial_rto_ticks: u64 = 10;

const flag_fin: u9 = 0x001;
const flag_syn: u9 = 0x002;
const flag_rst: u9 = 0x004;
const flag_ack: u9 = 0x010;

fn sequenceBefore(left: u32, right: u32) bool {
    return @as(i32, @bitCast(left -% right)) < 0;
}

fn sequenceBetween(value: u32, first: u32, last: u32) bool {
    return !sequenceBefore(value, first) and !sequenceBefore(last, value);
}

/// Bounded TCP endpoint state. Packet I/O is deliberately supplied by the
/// network service; this object owns protocol state and stream buffering only.
pub const Connection = struct {
    state: State = .closed,
    local_address: [4]u8 = .{ 0, 0, 0, 0 },
    remote_address: [4]u8 = .{ 0, 0, 0, 0 },
    local_port: u16 = 0,
    remote_port: u16 = 0,
    send_unacked: u32 = 0,
    send_next: u32 = 0,
    receive_next: u32 = 0,
    receive_buffer: [max_stream_payload]u8 = [_]u8{0} ** max_stream_payload,
    receive_head: usize = 0,
    receive_count: usize = 0,
    retries: u8 = 0,
    retransmit_deadline: u64 = 0,
    time_wait_deadline: u64 = 0,

    pub fn activeOpen(
        self: *Connection,
        local_address: [4]u8,
        remote_address: [4]u8,
        local_port: u16,
        remote_port: u16,
        initial_sequence: u32,
        now: u64,
    ) ConnectionError!Action {
        if (self.state != .closed or local_port == 0 or remote_port == 0) {
            return error.InvalidState;
        }
        self.local_address = local_address;
        self.remote_address = remote_address;
        self.local_port = local_port;
        self.remote_port = remote_port;
        self.send_unacked = initial_sequence;
        self.send_next = initial_sequence +% 1;
        self.receive_next = 0;
        self.retries = 0;
        self.retransmit_deadline = now + initial_rto_ticks;
        self.receive_head = 0;
        self.receive_count = 0;
        self.state = .syn_sent;
        return .send_syn;
    }

    pub fn onSegment(
        self: *Connection,
        source_address: [4]u8,
        destination_address: [4]u8,
        segment: Segment,
        now: u64,
    ) ConnectionError!Action {
        if (!sameAddress(source_address, self.remote_address) or
            !sameAddress(destination_address, self.local_address) or
            segment.source_port != self.remote_port or
            segment.destination_port != self.local_port)
        {
            return error.WrongPeer;
        }
        if ((segment.flags & flag_rst) != 0) {
            self.state = .reset;
            self.receive_count = 0;
            return .reset;
        }

        if (self.state == .syn_sent) {
            if ((segment.flags & (flag_syn | flag_ack)) != (flag_syn | flag_ack)) {
                return error.InvalidState;
            }
            if (segment.acknowledgement != self.send_next) {
                return error.InvalidAcknowledgement;
            }
            self.receive_next = segment.sequence +% 1;
            self.send_unacked = segment.acknowledgement;
            self.retries = 0;
            self.retransmit_deadline = 0;
            self.state = .established;
            return .connected;
        }

        if (self.state == .fin_wait_1 or self.state == .fin_wait_2 or
            self.state == .closing or self.state == .close_wait or
            self.state == .last_ack or self.state == .time_wait)
        {
            return self.handleClosingSegment(segment, now);
        }
        if (self.state != .established) return error.InvalidState;
        if ((segment.flags & flag_syn) != 0) return error.UnexpectedSyn;

        if ((segment.flags & flag_ack) != 0) {
            if (!sequenceBetween(segment.acknowledgement, self.send_unacked, self.send_next)) {
                return error.InvalidAcknowledgement;
            }
            self.send_unacked = segment.acknowledgement;
        }
        if (segment.sequence != self.receive_next) {
            return .duplicate_ack;
        }
        if (segment.payload.len > max_stream_payload - self.receive_count) {
            return error.ReceiveWindowFull;
        }
        for (segment.payload) |byte| {
            const tail = (self.receive_head + self.receive_count) % max_stream_payload;
            self.receive_buffer[tail] = byte;
            self.receive_count += 1;
        }
        self.receive_next +%= @intCast(segment.payload.len);

        if ((segment.flags & flag_fin) != 0) {
            self.receive_next +%= 1;
            self.state = .close_wait;
            return .acknowledge_peer_close;
        }
        if (segment.payload.len != 0) return .acknowledge_data;
        return .none;
    }

    fn handleClosingSegment(self: *Connection, segment: Segment, now: u64) ConnectionError!Action {
        const ack_fin = (segment.flags & flag_ack) != 0 and
            segment.acknowledgement == self.send_next;
        const has_fin = (segment.flags & flag_fin) != 0;
        if (ack_fin) self.send_unacked = segment.acknowledgement;
        switch (self.state) {
            .fin_wait_1 => {
                if (ack_fin and has_fin and segment.sequence == self.receive_next) {
                    self.receive_next +%= 1;
                    self.retransmit_deadline = 0;
                    self.state = .time_wait;
                    self.time_wait_deadline = now + 2 * initial_rto_ticks;
                    return .acknowledge_peer_close;
                }
                if (ack_fin) {
                    self.retransmit_deadline = 0;
                    self.state = .fin_wait_2;
                    return .send_ack;
                }
                if (has_fin and segment.sequence == self.receive_next) {
                    self.receive_next +%= 1;
                    self.state = .closing;
                    return .acknowledge_peer_close;
                }
            },
            .fin_wait_2 => if (has_fin and segment.sequence == self.receive_next) {
                self.receive_next +%= 1;
                self.state = .time_wait;
                self.time_wait_deadline = now + 2 * initial_rto_ticks;
                return .acknowledge_peer_close;
            },
            .closing => if (ack_fin) {
                self.retransmit_deadline = 0;
                self.state = .time_wait;
                self.time_wait_deadline = now + 2 * initial_rto_ticks;
                return .send_ack;
            },
            .close_wait => return .none,
            .last_ack => if (ack_fin) {
                self.retransmit_deadline = 0;
                self.state = .closed;
                return .closed;
            },
            .time_wait => {
                if (has_fin) {
                    self.time_wait_deadline = now + 2 * initial_rto_ticks;
                    return .acknowledge_peer_close;
                }
            },
            else => return error.InvalidState,
        }
        return .duplicate_ack;
    }

    pub fn close(self: *Connection, now: u64) ConnectionError!Action {
        if (self.state == .established) {
            self.state = .fin_wait_1;
            self.send_next +%= 1;
            self.retries = 0;
            self.retransmit_deadline = now + initial_rto_ticks;
            return .send_fin;
        }
        if (self.state == .close_wait) {
            self.state = .last_ack;
            self.send_next +%= 1;
            self.retries = 0;
            self.retransmit_deadline = now + initial_rto_ticks;
            return .send_fin;
        }
        return error.InvalidState;
    }

    pub fn read(self: *Connection, output: []u8) usize {
        const count = @min(output.len, self.receive_count);
        for (0..count) |index| {
            output[index] = self.receive_buffer[(self.receive_head + index) % max_stream_payload];
        }
        self.receive_head = (self.receive_head + count) % max_stream_payload;
        self.receive_count -= count;
        return count;
    }

    pub fn onTimeout(self: *Connection, now: u64) Action {
        if (self.retransmit_deadline != 0 and now >= self.retransmit_deadline and
            (self.state == .syn_sent or self.state == .fin_wait_1 or self.state == .closing or self.state == .last_ack))
        {
            if (self.retries >= max_retries) {
                self.state = .reset;
                return .timed_out;
            }
            self.retries += 1;
            const shift: u6 = @intCast(@min(self.retries, 5));
            self.retransmit_deadline = now + (initial_rto_ticks << shift);
            return .retransmit;
        }
        if (self.state == .time_wait and now >= self.time_wait_deadline) {
            self.state = .closed;
            return .closed;
        }
        return .none;
    }

    fn sameAddress(left: [4]u8, right: [4]u8) bool {
        return left[0] == right[0] and left[1] == right[1] and
            left[2] == right[2] and left[3] == right[3];
    }
};

test "TCP connection performs bounded handshake and ordered stream delivery" {
    const t = @import("std").testing;
    var connection = Connection{};
    const local = [4]u8{ 192, 0, 2, 10 };
    const remote = [4]u8{ 192, 0, 2, 20 };
    try t.expectEqual(
        Action.send_syn,
        try connection.activeOpen(local, remote, 40000, 443, 100, 0),
    );
    const syn_ack = Segment{
        .source_port = 443,
        .destination_port = 40000,
        .sequence = 900,
        .acknowledgement = 101,
        .flags = flag_syn | flag_ack,
        .window = 4096,
        .payload = "",
    };
    try t.expectEqual(Action.connected, try connection.onSegment(remote, local, syn_ack, 1));
    try t.expectEqual(State.established, connection.state);
    const data = Segment{
        .source_port = 443,
        .destination_port = 40000,
        .sequence = 901,
        .acknowledgement = 101,
        .flags = flag_ack,
        .window = 4096,
        .payload = "nebula",
    };
    try t.expectEqual(Action.acknowledge_data, try connection.onSegment(remote, local, data, 2));
    var output: [8]u8 = undefined;
    const count = connection.read(&output);
    try t.expectEqual(@as(usize, 6), count);
    try t.expectEqualStrings("nebula", output[0..count]);
    try t.expectEqual(Action.duplicate_ack, try connection.onSegment(remote, local, data, 3));
}

test "TCP close handshake and time-wait expiry are bounded" {
    const t = @import("std").testing;
    var connection = Connection{};
    const local = [4]u8{ 198, 51, 100, 1 };
    const remote = [4]u8{ 198, 51, 100, 2 };
    _ = try connection.activeOpen(local, remote, 41000, 80, 10, 0);
    _ = try connection.onSegment(remote, local, .{
        .source_port = 80,
        .destination_port = 41000,
        .sequence = 50,
        .acknowledgement = 11,
        .flags = flag_syn | flag_ack,
        .window = 1024,
        .payload = "",
    }, 1);
    try t.expectEqual(Action.send_fin, try connection.close(2));
    try t.expectEqual(State.fin_wait_1, connection.state);
    const peer_fin = Segment{
        .source_port = 80,
        .destination_port = 41000,
        .sequence = 51,
        .acknowledgement = 12,
        .flags = flag_fin | flag_ack,
        .window = 1024,
        .payload = "",
    };
    try t.expectEqual(
        Action.acknowledge_peer_close,
        try connection.onSegment(remote, local, peer_fin, 2),
    );
    try t.expectEqual(State.time_wait, connection.state);
    try t.expectEqual(Action.none, connection.onTimeout(21));
    try t.expectEqual(Action.closed, connection.onTimeout(22));
}

test "TCP retransmission budget expires instead of retrying forever" {
    const t = @import("std").testing;
    var connection = Connection{};
    _ = try connection.activeOpen(.{ 192, 0, 2, 1 }, .{ 192, 0, 2, 2 }, 42000, 80, 1, 0);
    var now: u64 = initial_rto_ticks;
    for (0..max_retries) |_| {
        try t.expectEqual(Action.retransmit, connection.onTimeout(now));
        now = connection.retransmit_deadline;
    }
    try t.expectEqual(Action.timed_out, connection.onTimeout(now));
    try t.expectEqual(State.reset, connection.state);
}

test "TCP simultaneous close retains FIN retransmission until acknowledgement" {
    const t = @import("std").testing;
    var connection = Connection{};
    const local = [4]u8{ 203, 0, 113, 1 };
    const remote = [4]u8{ 203, 0, 113, 2 };
    _ = try connection.activeOpen(local, remote, 43000, 80, 10, 0);
    _ = try connection.onSegment(remote, local, .{
        .source_port = 80,
        .destination_port = 43000,
        .sequence = 50,
        .acknowledgement = 11,
        .flags = flag_syn | flag_ack,
        .window = 1024,
        .payload = "",
    }, 1);
    try t.expectEqual(Action.send_fin, try connection.close(2));
    const peer_fin = Segment{
        .source_port = 80,
        .destination_port = 43000,
        .sequence = 51,
        .acknowledgement = 11,
        .flags = flag_fin | flag_ack,
        .window = 1024,
        .payload = "",
    };
    try t.expectEqual(Action.acknowledge_peer_close, try connection.onSegment(remote, local, peer_fin, 3));
    try t.expectEqual(State.closing, connection.state);
    try t.expectEqual(Action.retransmit, connection.onTimeout(12));
    const peer_ack = Segment{
        .source_port = 80,
        .destination_port = 43000,
        .sequence = 52,
        .acknowledgement = 12,
        .flags = flag_ack,
        .window = 1024,
        .payload = "",
    };
    try t.expectEqual(Action.send_ack, try connection.onSegment(remote, local, peer_ack, 13));
    try t.expectEqual(State.time_wait, connection.state);
}

test "TCP wire encoder and parser preserve tuple sequence flags and payload" {
    const t = @import("std").testing;
    const source = [4]u8{ 192, 0, 2, 10 };
    const destination = [4]u8{ 192, 0, 2, 20 };
    var bytes: [64]u8 = undefined;
    const encoded = try encode(41000, 443, 0x10203040, 0x50607080, 0x112, 4096, "nebula", source, destination, &bytes);
    const parsed = try parse(encoded, source, destination);
    try t.expectEqual(@as(u16, 41000), parsed.source_port);
    try t.expectEqual(@as(u16, 443), parsed.destination_port);
    try t.expectEqual(@as(u32, 0x10203040), parsed.sequence);
    try t.expectEqual(@as(u32, 0x50607080), parsed.acknowledgement);
    try t.expectEqual(@as(u9, 0x112), parsed.flags);
    try t.expectEqualStrings("nebula", parsed.payload);
    try t.expectError(error.OutputTooSmall, encode(1, 2, 3, 4, 2, 1024, "payload", source, destination, bytes[0..8]));
}

test "TCP wire parser rejects a modified payload checksum" {
    const t = @import("std").testing;
    const source = [4]u8{ 10, 0, 2, 15 };
    const destination = [4]u8{ 10, 0, 2, 2 };
    var bytes: [32]u8 = undefined;
    const encoded = try encode(40000, 80, 1, 0, 2, 1024, "x", source, destination, &bytes);
    var damaged = [_]u8{0} ** 32;
    @memcpy(damaged[0..encoded.len], encoded);
    damaged[20] ^= 1;
    try t.expectError(error.InvalidChecksum, parse(damaged[0..encoded.len], source, destination));
}
