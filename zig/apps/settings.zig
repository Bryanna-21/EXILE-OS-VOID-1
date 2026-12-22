pub const Error = error{ InvalidKey, CapacityExceeded, NotFound, PersistenceUnavailable, PersistenceFailed };
pub const max_entries: usize = 32;
pub const max_key: usize = 31;
pub const max_value: usize = 95;
pub const PersistFn = *const fn (context: *anyopaque, key: []const u8, value: []const u8) anyerror!void;
pub const Backend = struct { context: *anyopaque, persist_fn: PersistFn };
const Entry = struct { key: [max_key]u8, key_len: u8, value: [max_value]u8, value_len: u8 };
pub const Store = struct {
    entries: [max_entries]?Entry = [_]?Entry{null} ** max_entries,
    backend: ?Backend = null,
    pub fn attach(self: *Store, backend: Backend) void {
        self.backend = backend;
    }
    pub fn set(self: *Store, key: []const u8, value: []const u8) Error!void {
        if (key.len == 0 or key.len > max_key or value.len > max_value) return error.InvalidKey;
        for (&self.entries) |*slot| if (slot.*) |*entry| {
            if (@import("std").mem.eql(u8, entry.key[0..entry.key_len], key)) {
                @memcpy(entry.value[0..value.len], value);
                entry.value_len = @intCast(value.len);
                return;
            }
        };
        for (&self.entries) |*slot| if (slot.* == null) {
            var entry = Entry{ .key = [_]u8{0} ** max_key, .key_len = @intCast(key.len), .value = [_]u8{0} ** max_value, .value_len = @intCast(value.len) };
            @memcpy(entry.key[0..key.len], key);
            @memcpy(entry.value[0..value.len], value);
            slot.* = entry;
            return;
        };
        return error.CapacityExceeded;
    }
    pub fn get(self: *const Store, key: []const u8) ?[]const u8 {
        for (&self.entries) |*slot| {
            if (slot.*) |*entry| {
                if (@import("std").mem.eql(u8, entry.key[0..entry.key_len], key)) return entry.value[0..entry.value_len];
            }
        }
        return null;
    }
    pub fn persist(self: *const Store) Error!void {
        const backend = self.backend orelse return error.PersistenceUnavailable;
        for (self.entries) |slot| if (slot) |entry| {
            backend.persist_fn(backend.context, entry.key[0..entry.key_len], entry.value[0..entry.value_len]) catch return error.PersistenceFailed;
        };
    }
};
test "settings store validates values and reports missing persistence backend" {
    const t = @import("std").testing;
    var store = Store{};
    try store.set("display.brightness", "70");
    try t.expectEqualStrings("70", store.get("display.brightness").?);
    try t.expectError(error.PersistenceUnavailable, store.persist());
}
