//! Fixed-capacity UDP endpoint demultiplexer for the Zig userspace network service.
//! Callers pass bounded IPv4/UDP payloads; this module never owns device DMA buffers.
const udp = @import("udp");

pub const MAX_SOCKETS: usize = 8;
pub const QUEUE_DEPTH: usize = 4;
pub const MAX_PAYLOAD: usize = 1400;

pub const Error = error{
    CapacityExceeded,
    InvalidHandle,
    InvalidAddress,
    InvalidPort,
    AddressInUse,
    Truncated,
    InvalidLength,
    BadChecksum,
    OutputTooSmall,
    NotBound,
    AlreadyConnected,
    QueueFull,
    PayloadTooLarge,
    NoMatchingSocket,
};

pub const Handle = struct { slot: usize, generation: u32 };

pub const ReceivedDatagram = struct {
    source_address: [4]u8,
    source_port: u16,
    length: usize,
    payload: [MAX_PAYLOAD]u8,
};

const QueuedDatagram = struct {
    source_address: [4]u8 = .{ 0, 0, 0, 0 },
    source_port: u16 = 0,
    length: usize = 0,
    payload: [MAX_PAYLOAD]u8 = [_]u8{0} ** MAX_PAYLOAD,
};

const Slot = struct {
    active: bool = false,
    generation: u32 = 1,
    bound: bool = false,
    local_address: [4]u8 = .{ 0, 0, 0, 0 },
    local_port: u16 = 0,
    peer_address: ?[4]u8 = null,
    peer_port: ?u16 = null,
    queue: [QUEUE_DEPTH]QueuedDatagram = [_]QueuedDatagram{.{}} ** QUEUE_DEPTH,
    head: usize = 0,
    count: usize = 0,
    dropped: u32 = 0,
};

fn allZero(address: [4]u8) bool {
    return address[0] == 0 and address[1] == 0 and address[2] == 0 and address[3] == 0;
}

fn equalAddress(left: [4]u8, right: [4]u8) bool {
    return left[0] == right[0] and left[1] == right[1] and
        left[2] == right[2] and left[3] == right[3];
}

fn usableUnicast(address: [4]u8) bool {
    return address[0] != 0 and address[0] < 224 and !allZero(address);
}

fn nextGeneration(current: u32) u32 {
    const next = current +% 1;
    return if (next == 0) 1 else next;
}

pub const Table = struct {
    slots: [MAX_SOCKETS]Slot = [_]Slot{.{}} ** MAX_SOCKETS,

    pub fn open(self: *Table) Error!Handle {
        for (&self.slots, 0..) |*slot, index| {
            if (slot.active) continue;
            slot.active = true;
            slot.bound = false;
            slot.local_address = .{ 0, 0, 0, 0 };
            slot.local_port = 0;
            slot.peer_address = null;
            slot.peer_port = null;
            slot.queue = [_]QueuedDatagram{.{}} ** QUEUE_DEPTH;
            slot.head = 0;
            slot.count = 0;
            slot.dropped = 0;
            return .{ .slot = index, .generation = slot.generation };
        }
        return error.CapacityExceeded;
    }

    fn get(self: *Table, handle: Handle) Error!*Slot {
        if (handle.slot >= MAX_SOCKETS) return error.InvalidHandle;
        const slot = &self.slots[handle.slot];
        if (!slot.active or slot.generation != handle.generation) return error.InvalidHandle;
        return slot;
    }

    pub fn bind(self: *Table, handle: Handle, address: [4]u8, port: u16) Error!void {
        if (port == 0) return error.InvalidPort;
        if (!allZero(address) and !usableUnicast(address)) return error.InvalidAddress;
        const slot = try self.get(handle);
        if (slot.bound) return error.AddressInUse;
        for (&self.slots, 0..) |*other, index| {
            if (index == handle.slot or !other.active or !other.bound or other.local_port != port) continue;
            const overlaps = allZero(address) or allZero(other.local_address) or
                equalAddress(address, other.local_address);
            if (overlaps) return error.AddressInUse;
        }
        slot.bound = true;
        slot.local_address = address;
        slot.local_port = port;
    }

    pub fn connect(self: *Table, handle: Handle, address: [4]u8, port: u16) Error!void {
        if (!usableUnicast(address)) return error.InvalidAddress;
        if (port == 0) return error.InvalidPort;
        const slot = try self.get(handle);
        if (!slot.bound) return error.NotBound;
        if (slot.peer_address != null) return error.AlreadyConnected;
        slot.peer_address = address;
        slot.peer_port = port;
    }

    /// Copy one validated UDP datagram into the first matching endpoint queue.
    pub fn deliver(
        self: *Table,
        source: [4]u8,
        destination: [4]u8,
        packet: []const u8,
    ) Error!Handle {
        const datagram = try udp.parse(packet, source, destination);
        if (datagram.payload.len > MAX_PAYLOAD) return error.PayloadTooLarge;
        for (&self.slots, 0..) |*slot, index| {
            if (!slot.active or !slot.bound or slot.local_port != datagram.destination_port) continue;
            if (!allZero(slot.local_address) and !equalAddress(slot.local_address, destination)) continue;
            if (slot.peer_address) |peer| {
                if (!equalAddress(peer, source) or slot.peer_port.? != datagram.source_port) continue;
            }
            if (slot.count == QUEUE_DEPTH) {
                slot.dropped +%= 1;
                return error.QueueFull;
            }
            const tail = (slot.head + slot.count) % QUEUE_DEPTH;
            var queued = QueuedDatagram{
                .source_address = source,
                .source_port = datagram.source_port,
                .length = datagram.payload.len,
            };
            @memcpy(queued.payload[0..datagram.payload.len], datagram.payload);
            slot.queue[tail] = queued;
            slot.count += 1;
            return .{ .slot = index, .generation = slot.generation };
        }
        return error.NoMatchingSocket;
    }

    pub fn receive(self: *Table, handle: Handle) Error!?ReceivedDatagram {
        const slot = try self.get(handle);
        if (!slot.bound) return error.NotBound;
        if (slot.count == 0) return null;
        const queued = slot.queue[slot.head];
        slot.head = (slot.head + 1) % QUEUE_DEPTH;
        slot.count -= 1;
        return .{
            .source_address = queued.source_address,
            .source_port = queued.source_port,
            .length = queued.length,
            .payload = queued.payload,
        };
    }

    pub fn close(self: *Table, handle: Handle) Error!void {
        const slot = try self.get(handle);
        const generation = nextGeneration(slot.generation);
        slot.* = .{ .generation = generation };
    }

    pub fn droppedCount(self: *Table, handle: Handle) Error!u32 {
        return (try self.get(handle)).dropped;
    }
};

test "UDP sockets bind, demultiplex, and receive bounded datagrams" {
    const t = @import("std").testing;
    var table = Table{};
    const handle = try table.open();
    const local = [4]u8{ 192, 0, 2, 10 };
    const peer = [4]u8{ 192, 0, 2, 53 };
    try table.bind(handle, local, 53000);
    try table.connect(handle, peer, 53);
    var bytes: [64]u8 = undefined;
    const packet = try udp.encode(53, 53000, "reply", peer, local, &bytes);
    const delivered = try table.deliver(peer, local, packet);
    try t.expectEqual(handle.slot, delivered.slot);
    const received = (try table.receive(handle)).?;
    try t.expectEqual(@as(u16, 53), received.source_port);
    try t.expectEqualStrings("reply", received.payload[0..received.length]);
    try t.expect((try table.receive(handle)) == null);
}

test "UDP sockets reject conflicting binds and unrelated connected peers" {
    const t = @import("std").testing;
    var table = Table{};
    const first = try table.open();
    const second = try table.open();
    const local = [4]u8{ 10, 0, 2, 15 };
    try table.bind(first, .{ 0, 0, 0, 0 }, 4000);
    try t.expectError(error.AddressInUse, table.bind(second, local, 4000));
    try table.bind(second, local, 4001);
    try table.connect(second, .{ 10, 0, 2, 2 }, 53);
    var bytes: [64]u8 = undefined;
    const packet = try udp.encode(53, 4001, "ignored", .{ 10, 0, 2, 99 }, local, &bytes);
    try t.expectError(error.NoMatchingSocket, table.deliver(.{ 10, 0, 2, 99 }, local, packet));
}

test "UDP socket queue is bounded and reports drops" {
    const t = @import("std").testing;
    var table = Table{};
    const handle = try table.open();
    const local = [4]u8{ 192, 0, 2, 10 };
    const peer = [4]u8{ 192, 0, 2, 53 };
    try table.bind(handle, local, 53000);
    var bytes: [64]u8 = undefined;
    const packet = try udp.encode(53, 53000, "x", peer, local, &bytes);
    for (0..QUEUE_DEPTH) |_| _ = try table.deliver(peer, local, packet);
    try t.expectError(error.QueueFull, table.deliver(peer, local, packet));
    try t.expectEqual(@as(u32, 1), try table.droppedCount(handle));
}

test "UDP socket close invalidates stale generations" {
    const t = @import("std").testing;
    var table = Table{};
    const old = try table.open();
    try table.bind(old, .{ 0, 0, 0, 0 }, 5000);
    try table.close(old);
    try t.expectError(error.InvalidHandle, table.receive(old));
    const replacement = try table.open();
    try t.expectEqual(old.slot, replacement.slot);
    try t.expect(old.generation != replacement.generation);
}
