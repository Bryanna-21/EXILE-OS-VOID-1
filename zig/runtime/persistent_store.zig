const std = @import("std");
const manifest_mod = @import("manifest.zig");
const installer = @import("installer.zig");

pub const Error = error{
    Io,
    Corrupt,
    NoActivePackage,
    BufferTooSmall,
    PackageTooLarge,
    InvalidSequence,
    TransactionBusy,
};

pub const max_package_bytes: usize = 16 * 1024 * 1024 + 1104;
const max_index_bytes: usize = 320;
const index_magic = "NBLIDX1\x00";
pub const max_packages: usize = 24;
const catalog_magic = "NBLCAT1\x00";
const catalog_paths = [_][]const u8{ "/nebula-catalog-a", "/nebula-catalog-b" };
const O_RDONLY: u32 = 0;
const O_RDWR_CREATE_TRUNC: u32 = 0x40 | 2 | 0x200;

pub const Io = struct {
    context: *anyopaque,
    open_fn: *const fn (*anyopaque, []const u8, u32) anyerror!usize,
    read_fn: *const fn (*anyopaque, usize, []u8) anyerror!usize,
    write_fn: *const fn (*anyopaque, usize, []const u8) anyerror!usize,
    seek_fn: *const fn (*anyopaque, usize, u32) anyerror!u32,
    close_fn: *const fn (*anyopaque, usize) anyerror!void,
};

pub const Recovered = struct {
    manifest: manifest_mod.Manifest,
    payload_len: usize,
    generation: u32,
    slot: u8,
    payload_crc: u32,
};

pub const Store = struct {
    io: Io,
    storage_slot: u8 = 0,
    active: ?Recovered = null,
    active_index: u8 = 1,
    stage_fd: ?usize = null,
    stage_slot: u8 = 0,
    expected_len: usize = 0,
    written_len: usize = 0,
    stage_crc: u32 = 0xffff_ffff,
    staged_manifest: manifest_mod.Manifest = .{},

    pub fn init(io: Io) Store {
        return initSlot(io, 0);
    }

    pub fn initSlot(io: Io, storage_slot: u8) Store {
        return .{ .io = io, .storage_slot = storage_slot };
    }

    /// Select the newest valid index whose referenced payload file is complete.
    /// An interrupted stage or torn index write leaves the previous index usable.
    pub fn recover(self: *Store) Error!?Recovered {
        var best: ?Recovered = null;
        var best_index: u8 = 1;
        for (0..2) |index| {
            var path_buffer: [6]u8 = undefined;
            const path = storagePath("ni", self.storage_slot, @intCast(index), &path_buffer);
            const record = self.readIndex(path) catch continue;
            if (best == null or newer(record.generation, best.?.generation)) {
                if (self.validateSlot(record.slot, record.payload_len, record.payload_crc)) {
                    best = record;
                    best_index = @intCast(index);
                }
            }
        }
        self.active = best;
        self.active_index = best_index;
        return best;
    }

    pub fn backend(self: *Store) installer.Backend {
        return .{
            .context = self,
            .begin_fn = beginCallback,
            .write_fn = writeCallback,
            .commit_fn = commitCallback,
            .rollback_fn = rollbackCallback,
        };
    }

    pub fn loadActive(self: *Store, output: []u8) Error![]const u8 {
        const active = self.active orelse return error.NoActivePackage;
        if (active.payload_len > output.len) return error.BufferTooSmall;
        var path_buffer: [6]u8 = undefined;
        const path = storagePath("np", self.storage_slot, active.slot, &path_buffer);
        const fd = self.io.open_fn(self.io.context, path, O_RDONLY) catch return error.Io;
        defer self.io.close_fn(self.io.context, fd) catch {};
        var offset: usize = 0;
        var crc: u32 = 0xffff_ffff;
        while (offset < active.payload_len) {
            const count = self.io.read_fn(self.io.context, fd, output[offset..active.payload_len]) catch return error.Io;
            if (count == 0 or count > active.payload_len - offset) return error.Corrupt;
            crc = crc32Update(crc, output[offset .. offset + count]);
            offset += count;
        }
        var probe: [1]u8 = undefined;
        const extra = self.io.read_fn(self.io.context, fd, &probe) catch return error.Io;
        if (extra != 0 or ~crc != active.payload_crc) return error.Corrupt;
        return output[0..offset];
    }

    fn beginCallback(context: *anyopaque, manifest_value: *const manifest_mod.Manifest, payload_len: usize) anyerror!void {
        const self: *Store = @ptrCast(@alignCast(context));
        if (self.stage_fd != null) return error.TransactionBusy;
        if (self.active == null) _ = self.recover() catch return error.Io;
        if (payload_len == 0 or payload_len > max_package_bytes) return error.PackageTooLarge;
        const slot: u8 = if (self.active) |active| 1 - active.slot else 0;
        var path_buffer: [6]u8 = undefined;
        const path = storagePath("np", self.storage_slot, slot, &path_buffer);
        const fd = try self.io.open_fn(self.io.context, path, O_RDWR_CREATE_TRUNC);
        self.stage_fd = fd;
        self.stage_slot = slot;
        self.expected_len = payload_len;
        self.written_len = 0;
        self.stage_crc = 0xffff_ffff;
        self.staged_manifest = manifest_value.*;
    }

    fn writeCallback(context: *anyopaque, offset: usize, bytes: []const u8) anyerror!void {
        const self: *Store = @ptrCast(@alignCast(context));
        const fd = self.stage_fd orelse return error.InvalidSequence;
        if (offset != self.written_len or bytes.len > self.expected_len - self.written_len) return error.InvalidSequence;
        var written: usize = 0;
        while (written < bytes.len) {
            const count = try self.io.write_fn(self.io.context, fd, bytes[written..]);
            if (count == 0 or count > bytes.len - written) return error.Io;
            written += count;
        }
        self.stage_crc = crc32Update(self.stage_crc, bytes);
        self.written_len += written;
    }

    fn commitCallback(context: *anyopaque) anyerror!void {
        const self: *Store = @ptrCast(@alignCast(context));
        const fd = self.stage_fd orelse return error.InvalidSequence;
        if (self.written_len != self.expected_len) return error.InvalidSequence;
        try self.io.close_fn(self.io.context, fd);
        self.stage_fd = null;

        var record: [max_index_bytes]u8 = [_]u8{0} ** max_index_bytes;
        const length = encodeIndex(
            &record,
            self.nextGeneration(),
            self.stage_slot,
            self.expected_len,
            ~self.stage_crc,
            &self.staged_manifest,
        ) catch return error.Io;
        const next_index: u8 = 1 - self.active_index;
        var index_path_buffer: [6]u8 = undefined;
        const index_path = storagePath("ni", self.storage_slot, next_index, &index_path_buffer);
        const index_fd = try self.io.open_fn(self.io.context, index_path, O_RDWR_CREATE_TRUNC);
        const count = self.io.write_fn(self.io.context, index_fd, record[0..length]) catch {
            self.io.close_fn(self.io.context, index_fd) catch {};
            return error.Io;
        };
        if (count != length) {
            self.io.close_fn(self.io.context, index_fd) catch {};
            return error.Io;
        }
        self.io.close_fn(self.io.context, index_fd) catch return error.Io;

        self.active = .{
            .manifest = self.staged_manifest,
            .payload_len = self.expected_len,
            .generation = self.nextGeneration(),
            .slot = self.stage_slot,
            .payload_crc = ~self.stage_crc,
        };
        self.active_index = next_index;
        self.expected_len = 0;
        self.written_len = 0;
    }

    fn rollbackCallback(context: *anyopaque) anyerror!void {
        const self: *Store = @ptrCast(@alignCast(context));
        if (self.stage_fd) |fd| try self.io.close_fn(self.io.context, fd);
        self.stage_fd = null;
        self.expected_len = 0;
        self.written_len = 0;
        self.stage_crc = 0xffff_ffff;
    }

    fn nextGeneration(self: *const Store) u32 {
        return if (self.active) |active| active.generation +% 1 else 1;
    }

    fn readIndex(self: *Store, path: []const u8) Error!Recovered {
        const fd = self.io.open_fn(self.io.context, path, O_RDONLY) catch return error.Io;
        defer self.io.close_fn(self.io.context, fd) catch {};
        var bytes: [max_index_bytes]u8 = undefined;
        var length: usize = 0;
        while (length < bytes.len) {
            const read_count = self.io.read_fn(self.io.context, fd, bytes[length..]) catch return error.Io;
            if (read_count == 0) break;
            if (read_count > bytes.len - length) return error.Corrupt;
            length += read_count;
        }
        if (length == bytes.len) {
            var probe: [1]u8 = undefined;
            if ((self.io.read_fn(self.io.context, fd, &probe) catch return error.Io) != 0) return error.Corrupt;
        }
        return decodeIndex(bytes[0..length]);
    }

    fn validateSlot(self: *Store, slot: u8, expected_len: usize, expected_crc: u32) bool {
        if (slot > 1 or expected_len == 0 or expected_len > max_package_bytes) return false;
        var path_buffer: [6]u8 = undefined;
        const path = storagePath("np", self.storage_slot, slot, &path_buffer);
        const fd = self.io.open_fn(self.io.context, path, O_RDONLY) catch return false;
        defer self.io.close_fn(self.io.context, fd) catch {};
        var buffer: [2048]u8 = undefined;
        var total: usize = 0;
        var crc: u32 = 0xffff_ffff;
        while (total < expected_len) {
            const wanted = @min(buffer.len, expected_len - total);
            const count = self.io.read_fn(self.io.context, fd, buffer[0..wanted]) catch return false;
            if (count == 0 or count > wanted) return false;
            crc = crc32Update(crc, buffer[0..count]);
            total += count;
        }
        var probe: [1]u8 = undefined;
        return (self.io.read_fn(self.io.context, fd, &probe) catch return false) == 0 and ~crc == expected_crc;
    }
};

pub const CatalogEntry = struct {
    id: [manifest_mod.max_id]u8 = [_]u8{0} ** manifest_mod.max_id,
    id_len: u8 = 0,
    storage_slot: u8 = 0,

    pub fn idSlice(self: *const CatalogEntry) []const u8 {
        return self.id[0..self.id_len];
    }
};

const CatalogRecord = struct {
    generation: u32,
    count: usize,
    entries: [max_packages]CatalogEntry,
};

pub const Catalog = struct {
    io: Io,
    stores: [max_packages]Store,
    entries: [max_packages]?CatalogEntry,
    generation: u32 = 0,
    active_catalog_index: u8 = 1,
    transaction_slot: ?u8 = null,
    recovered: bool = false,

    pub fn init(io: Io) Catalog {
        var result = Catalog{
            .io = io,
            .stores = undefined,
            .entries = [_]?CatalogEntry{null} ** max_packages,
        };
        for (&result.stores, 0..) |*store, index| {
            store.* = Store.initSlot(io, @intCast(index));
        }
        return result;
    }

    /// Recover the newest catalog generation for which every package slot is
    /// itself valid. Corrupt newer catalogs fall back to the previous copy.
    pub fn recover(self: *Catalog) Error!usize {
        const first = self.readCatalog(catalog_paths[0]) catch null;
        const second = self.readCatalog(catalog_paths[1]) catch null;
        if (first != null and second != null) {
            if (newer(first.?.generation, second.?.generation)) {
                if (self.loadRecord(first.?, 0)) return self.count();
                if (self.loadRecord(second.?, 1)) return self.count();
            } else {
                if (self.loadRecord(second.?, 1)) return self.count();
                if (self.loadRecord(first.?, 0)) return self.count();
            }
        } else if (first) |record| {
            if (self.loadRecord(record, 0)) return self.count();
        } else if (second) |record| {
            if (self.loadRecord(record, 1)) return self.count();
        }
        self.reset();
        self.recovered = true;
        self.generation = 0;
        self.active_catalog_index = 1;
        return 0;
    }

    pub fn backend(self: *Catalog) installer.Backend {
        return .{
            .context = self,
            .begin_fn = beginCallback,
            .write_fn = writeCallback,
            .commit_fn = commitCallback,
            .rollback_fn = rollbackCallback,
        };
    }

    pub fn count(self: *const Catalog) usize {
        var total: usize = 0;
        for (self.entries) |entry| if (entry != null) {
            total += 1;
        };
        return total;
    }

    pub fn find(self: *const Catalog, id: []const u8) ?CatalogEntry {
        for (self.entries) |entry| {
            if (entry) |value| {
                if (std.mem.eql(u8, value.idSlice(), id)) return value;
            }
        }
        return null;
    }

    pub fn load(self: *Catalog, id: []const u8, output: []u8) Error![]const u8 {
        const entry = self.find(id) orelse return error.NoActivePackage;
        return self.stores[entry.storage_slot].loadActive(output);
    }

    pub fn manifest(self: *const Catalog, id: []const u8) ?manifest_mod.Manifest {
        const entry = self.find(id) orelse return null;
        const active = self.stores[entry.storage_slot].active orelse return null;
        return active.manifest;
    }

    fn reset(self: *Catalog) void {
        self.entries = [_]?CatalogEntry{null} ** max_packages;
        for (&self.stores, 0..) |*store, index| store.* = Store.initSlot(self.io, @intCast(index));
    }

    fn loadRecord(self: *Catalog, record: CatalogRecord, index: u8) bool {
        self.reset();
        for (record.entries[0..record.count]) |entry| {
            var store = Store.initSlot(self.io, entry.storage_slot);
            const active = store.recover() catch return false;
            const recovered = active orelse return false;
            if (!std.mem.eql(u8, recovered.manifest.idSlice(), entry.idSlice())) return false;
            self.stores[entry.storage_slot] = store;
            self.entries[entry.storage_slot] = entry;
        }
        self.generation = record.generation;
        self.active_catalog_index = index;
        self.recovered = true;
        return true;
    }

    fn readCatalog(self: *Catalog, path: []const u8) Error!CatalogRecord {
        const fd = self.io.open_fn(self.io.context, path, O_RDONLY) catch return error.Io;
        defer self.io.close_fn(self.io.context, fd) catch {};
        var bytes: [max_catalog_bytes]u8 = undefined;
        var length: usize = 0;
        while (length < bytes.len) {
            const read_count = self.io.read_fn(self.io.context, fd, bytes[length..]) catch return error.Io;
            if (read_count == 0) break;
            if (read_count > bytes.len - length) return error.Corrupt;
            length += read_count;
        }
        if (length == bytes.len) {
            var probe: [1]u8 = undefined;
            if ((self.io.read_fn(self.io.context, fd, &probe) catch return error.Io) != 0) return error.Corrupt;
        }
        return decodeCatalog(bytes[0..length]);
    }

    fn saveCatalog(self: *Catalog) Error!void {
        var bytes: [max_catalog_bytes]u8 = [_]u8{0} ** max_catalog_bytes;
        const next_generation = self.generation +% 1;
        const length = encodeCatalog(&bytes, next_generation, &self.entries) catch return error.Io;
        const next_index: u8 = 1 - self.active_catalog_index;
        const fd = self.io.open_fn(self.io.context, catalog_paths[next_index], O_RDWR_CREATE_TRUNC) catch return error.Io;
        const written_count = self.io.write_fn(self.io.context, fd, bytes[0..length]) catch {
            self.io.close_fn(self.io.context, fd) catch {};
            return error.Io;
        };
        if (written_count != length) {
            self.io.close_fn(self.io.context, fd) catch {};
            return error.Io;
        }
        self.io.close_fn(self.io.context, fd) catch return error.Io;
        self.generation = next_generation;
        self.active_catalog_index = next_index;
    }

    fn findOrAllocateSlot(self: *Catalog, id: []const u8) ?u8 {
        for (self.entries, 0..) |entry, index| {
            if (entry) |value| {
                if (std.mem.eql(u8, value.idSlice(), id)) return @intCast(index);
            }
        }
        for (self.entries, 0..) |entry, index| if (entry == null) return @intCast(index);
        return null;
    }

    fn beginCallback(context: *anyopaque, manifest_value: *const manifest_mod.Manifest, payload_len: usize) anyerror!void {
        const self: *Catalog = @ptrCast(@alignCast(context));
        if (self.transaction_slot != null) return error.TransactionBusy;
        if (!self.recovered) _ = self.recover() catch return error.Io;
        const slot = self.findOrAllocateSlot(manifest_value.idSlice()) orelse return error.PackageTooLarge;
        const store_backend = self.stores[slot].backend();
        try store_backend.begin_fn(store_backend.context, manifest_value, payload_len);
        self.transaction_slot = slot;
    }

    fn writeCallback(context: *anyopaque, offset: usize, bytes: []const u8) anyerror!void {
        const self: *Catalog = @ptrCast(@alignCast(context));
        const slot = self.transaction_slot orelse return error.InvalidSequence;
        const store_backend = self.stores[slot].backend();
        try store_backend.write_fn(store_backend.context, offset, bytes);
    }

    fn commitCallback(context: *anyopaque) anyerror!void {
        const self: *Catalog = @ptrCast(@alignCast(context));
        const slot = self.transaction_slot orelse return error.InvalidSequence;
        const store_backend = self.stores[slot].backend();
        try store_backend.commit_fn(store_backend.context);
        const active = self.stores[slot].active orelse return error.Io;
        var entry = CatalogEntry{ .storage_slot = slot };
        const id = active.manifest.idSlice();
        if (id.len == 0 or id.len > entry.id.len) return error.Io;
        @memcpy(entry.id[0..id.len], id);
        entry.id_len = @intCast(id.len);
        const previous = self.entries[slot];
        const is_new = previous == null;
        self.entries[slot] = entry;
        if (is_new) self.saveCatalog() catch {
            self.entries[slot] = previous;
            return error.Io;
        };
        self.transaction_slot = null;
    }

    fn rollbackCallback(context: *anyopaque) anyerror!void {
        const self: *Catalog = @ptrCast(@alignCast(context));
        if (self.transaction_slot) |slot| {
            const store_backend = self.stores[slot].backend();
            try store_backend.rollback_fn(store_backend.context);
        }
        self.transaction_slot = null;
    }
};

const max_catalog_bytes: usize = 1600;

fn encodeCatalog(output: []u8, generation: u32, entries: *const [max_packages]?CatalogEntry) Error!usize {
    @memcpy(output[0..8], catalog_magic);
    write32(output, 8, generation);
    var count: usize = 0;
    for (entries) |entry| if (entry != null) {
        count += 1;
    };
    output[12] = @intCast(count);
    var cursor: usize = 16;
    for (entries, 0..) |entry, slot| {
        if (entry) |value| {
            const id = value.idSlice();
            if (id.len == 0 or id.len > manifest_mod.max_id or slot != value.storage_slot) return error.Corrupt;
            output[cursor] = value.storage_slot;
            output[cursor + 1] = @intCast(id.len);
            cursor += 2;
            @memcpy(output[cursor .. cursor + id.len], id);
            cursor += id.len;
        }
    }
    if (cursor + 4 > output.len) return error.Corrupt;
    write32(output, cursor, crc32(output[0..cursor]));
    return cursor + 4;
}

fn decodeCatalog(bytes: []const u8) Error!CatalogRecord {
    if (bytes.len < 20 or !std.mem.eql(u8, bytes[0..8], catalog_magic)) return error.Corrupt;
    const count: usize = bytes[12];
    if (count > max_packages) return error.Corrupt;
    var record = CatalogRecord{
        .generation = read32(bytes, 8),
        .count = count,
        .entries = [_]CatalogEntry{.{}} ** max_packages,
    };
    var used_slots = [_]bool{false} ** max_packages;
    var cursor: usize = 16;
    for (0..count) |entry_index| {
        if (cursor + 2 > bytes.len - 4) return error.Corrupt;
        const slot = bytes[cursor];
        const id_len: usize = bytes[cursor + 1];
        cursor += 2;
        if (slot >= max_packages or used_slots[slot] or id_len == 0 or id_len > manifest_mod.max_id or cursor + id_len > bytes.len - 4) return error.Corrupt;
        used_slots[slot] = true;
        var entry = CatalogEntry{ .storage_slot = slot };
        @memcpy(entry.id[0..id_len], bytes[cursor .. cursor + id_len]);
        entry.id_len = @intCast(id_len);
        cursor += id_len;
        for (record.entries[0..entry_index]) |existing| {
            if (std.mem.eql(u8, existing.idSlice(), entry.idSlice())) return error.Corrupt;
        }
        record.entries[entry_index] = entry;
    }
    if (cursor + 4 != bytes.len or crc32(bytes[0..cursor]) != read32(bytes, cursor)) return error.Corrupt;
    return record;
}

fn fakePathIndex(path: []const u8) ?usize {
    if (std.mem.eql(u8, path, catalog_paths[0])) return 96;
    if (std.mem.eql(u8, path, catalog_paths[1])) return 97;
    if (path.len != 6 or path[0] != '/' or path[1] != 'n') return null;
    const slot_tens = path[3] -| '0';
    const slot_ones = path[4] -| '0';
    if (slot_tens > 2 or slot_ones > 9) return null;
    const storage_slot: usize = @as(usize, slot_tens) * 10 + slot_ones;
    if (storage_slot >= max_packages) return null;
    const bank: usize = if (path[5] == 'a') 0 else if (path[5] == 'b') 1 else return null;
    const kind: usize = if (path[2] == 'p') 0 else if (path[2] == 'i') 2 else return null;
    return storage_slot * 4 + kind + bank;
}

fn storagePath(prefix: []const u8, storage_slot: u8, bank: u8, output: *[6]u8) []const u8 {
    output[0] = '/';
    output[1] = prefix[0];
    output[2] = prefix[1];
    output[3] = '0' + storage_slot / 10;
    output[4] = '0' + storage_slot % 10;
    output[5] = if (bank == 0) 'a' else 'b';
    return output[0..];
}

fn write32(bytes: []u8, offset: usize, value: u32) void {
    bytes[offset] = @truncate(value);
    bytes[offset + 1] = @truncate(value >> 8);
    bytes[offset + 2] = @truncate(value >> 16);
    bytes[offset + 3] = @truncate(value >> 24);
}

fn read32(bytes: []const u8, offset: usize) u32 {
    return @as(u32, bytes[offset]) |
        (@as(u32, bytes[offset + 1]) << 8) |
        (@as(u32, bytes[offset + 2]) << 16) |
        (@as(u32, bytes[offset + 3]) << 24);
}

fn crc32Update(initial: u32, bytes: []const u8) u32 {
    var crc = initial;
    for (bytes) |byte| {
        crc ^= byte;
        for (0..8) |_| {
            const mask = @as(u32, 0) -% (crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    return crc;
}

fn crc32(bytes: []const u8) u32 {
    return ~crc32Update(0xffff_ffff, bytes);
}

fn newer(a: u32, b: u32) bool {
    return @as(i32, @bitCast(a -% b)) > 0;
}

fn encodeIndex(output: []u8, generation: u32, slot: u8, payload_len: usize, payload_crc: u32, manifest: *const manifest_mod.Manifest) Error!usize {
    const id = manifest.idSlice();
    const name = manifest.nameSlice();
    const version = manifest.versionSlice();
    const executable = manifest.executableSlice();
    const length = 28 + id.len + name.len + version.len + executable.len + 4;
    if (length > output.len or slot > 1 or payload_len > max_package_bytes) return error.Io;
    @memcpy(output[0..8], index_magic);
    write32(output, 8, generation);
    output[12] = slot;
    output[13] = @intCast(id.len);
    output[14] = @intCast(name.len);
    output[15] = @intCast(version.len);
    output[16] = @intCast(executable.len);
    output[17] = manifest.permissions;
    write32(output, 20, @intCast(payload_len));
    write32(output, 24, payload_crc);
    var cursor: usize = 28;
    for ([_][]const u8{ id, name, version, executable }) |field| {
        @memcpy(output[cursor .. cursor + field.len], field);
        cursor += field.len;
    }
    write32(output, cursor, crc32(output[0..cursor]));
    return cursor + 4;
}

fn decodeIndex(bytes: []const u8) Error!Recovered {
    if (bytes.len < 32 or !std.mem.eql(u8, bytes[0..8], index_magic)) return error.Corrupt;
    const id_len: usize = bytes[13];
    const name_len: usize = bytes[14];
    const version_len: usize = bytes[15];
    const executable_len: usize = bytes[16];
    const expected = 28 + id_len + name_len + version_len + executable_len + 4;
    if (bytes[12] > 1 or id_len == 0 or id_len > manifest_mod.max_id or
        name_len == 0 or name_len > manifest_mod.max_name or
        version_len == 0 or version_len > manifest_mod.max_version or
        executable_len < 2 or executable_len > manifest_mod.max_executable or
        expected != bytes.len or crc32(bytes[0 .. expected - 4]) != read32(bytes, expected - 4))
    {
        return error.Corrupt;
    }
    var manifest = manifest_mod.Manifest{};
    var cursor: usize = 28;
    @memcpy(manifest.id[0..id_len], bytes[cursor .. cursor + id_len]);
    manifest.id_len = @intCast(id_len);
    cursor += id_len;
    @memcpy(manifest.name[0..name_len], bytes[cursor .. cursor + name_len]);
    manifest.name_len = @intCast(name_len);
    cursor += name_len;
    @memcpy(manifest.version[0..version_len], bytes[cursor .. cursor + version_len]);
    manifest.version_len = @intCast(version_len);
    cursor += version_len;
    @memcpy(manifest.executable[0..executable_len], bytes[cursor .. cursor + executable_len]);
    manifest.executable_len = @intCast(executable_len);
    manifest.permissions = bytes[17];
    return .{
        .manifest = manifest,
        .payload_len = read32(bytes, 20),
        .generation = read32(bytes, 8),
        .slot = bytes[12],
        .payload_crc = read32(bytes, 24),
    };
}

test "persistent package slots recover the last committed package after an interrupted stage" {
    const testing = std.testing;
    const Fake = struct {
        files: [98][512]u8 = [_][512]u8{[_]u8{0} ** 512} ** 98,
        lengths: [98]usize = [_]usize{0} ** 98,
        offsets: [98]usize = [_]usize{0} ** 98,
        present: [98]bool = [_]bool{false} ** 98,

        fn slot(path: []const u8) ?usize {
            return fakePathIndex(path);
        }
        fn open(ctx: *anyopaque, path: []const u8, flags: u32) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            const index = slot(path) orelse return error.NotFound;
            if (!self.present[index] and (flags & 0x40) == 0) return error.NotFound;
            if ((flags & 0x40) != 0) self.present[index] = true;
            if ((flags & 0x200) != 0) self.lengths[index] = 0;
            self.offsets[index] = 0;
            return index;
        }
        fn read(ctx: *anyopaque, fd: usize, output: []u8) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (fd >= 98 or !self.present[fd]) return error.BadFd;
            const count = @min(output.len, self.lengths[fd] -| self.offsets[fd]);
            @memcpy(output[0..count], self.files[fd][self.offsets[fd] .. self.offsets[fd] + count]);
            self.offsets[fd] += count;
            return count;
        }
        fn write(ctx: *anyopaque, fd: usize, input: []const u8) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (fd >= 98 or !self.present[fd] or input.len > self.files[fd].len -| self.offsets[fd]) return error.NoSpace;
            @memcpy(self.files[fd][self.offsets[fd] .. self.offsets[fd] + input.len], input);
            self.offsets[fd] += input.len;
            self.lengths[fd] = @max(self.lengths[fd], self.offsets[fd]);
            return input.len;
        }
        fn seek(ctx: *anyopaque, fd: usize, offset: u32) anyerror!u32 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (fd >= 98 or offset > self.files[fd].len) return error.BadFd;
            self.offsets[fd] = offset;
            return offset;
        }
        fn close(_: *anyopaque, _: usize) anyerror!void {}
    };

    var fake = Fake{};
    const io = Io{
        .context = &fake,
        .open_fn = Fake.open,
        .read_fn = Fake.read,
        .write_fn = Fake.write,
        .seek_fn = Fake.seek,
        .close_fn = Fake.close,
    };
    const manifest = try manifest_mod.parse("id=org.nebula.persist\nname=Persistent Test\nversion=1.0.0\nexecutable=/apps/persist.elf\n");
    var first = Store.init(io);
    const backend = first.backend();
    try backend.begin_fn(backend.context, &manifest, 21);
    try backend.write_fn(backend.context, 0, "signed-envelope-first");
    try backend.commit_fn(backend.context);

    var interrupted = Store.init(io);
    const interrupted_backend = interrupted.backend();
    try interrupted_backend.begin_fn(interrupted_backend.context, &manifest, 22);
    try interrupted_backend.write_fn(interrupted_backend.context, 0, "partial-envelope");
    try interrupted_backend.rollback_fn(interrupted_backend.context);

    var recovered = Store.init(io);
    const active = (try recovered.recover()) orelse return error.TestExpectedEqual;
    try testing.expectEqualStrings("org.nebula.persist", active.manifest.idSlice());
    try testing.expectEqual(@as(usize, 21), active.payload_len);
    var output: [64]u8 = undefined;
    const loaded = try recovered.loadActive(&output);
    try testing.expectEqualStrings("signed-envelope-first", loaded);
}

test "new package generation leaves the previous active slot recoverable" {
    const testing = std.testing;
    const Fake = struct {
        files: [98][512]u8 = [_][512]u8{[_]u8{0} ** 512} ** 98,
        lengths: [98]usize = [_]usize{0} ** 98,
        offsets: [98]usize = [_]usize{0} ** 98,
        present: [98]bool = [_]bool{false} ** 98,
        fn slot(path: []const u8) ?usize {
            return fakePathIndex(path);
        }
        fn open(ctx: *anyopaque, path: []const u8, flags: u32) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            const index = slot(path) orelse return error.NotFound;
            if (!self.present[index] and (flags & 0x40) == 0) return error.NotFound;
            if ((flags & 0x40) != 0) self.present[index] = true;
            if ((flags & 0x200) != 0) self.lengths[index] = 0;
            self.offsets[index] = 0;
            return index;
        }
        fn read(ctx: *anyopaque, fd: usize, output: []u8) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            const count = @min(output.len, self.lengths[fd] -| self.offsets[fd]);
            @memcpy(output[0..count], self.files[fd][self.offsets[fd] .. self.offsets[fd] + count]);
            self.offsets[fd] += count;
            return count;
        }
        fn write(ctx: *anyopaque, fd: usize, input: []const u8) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (input.len > self.files[fd].len -| self.offsets[fd]) return error.NoSpace;
            @memcpy(self.files[fd][self.offsets[fd] .. self.offsets[fd] + input.len], input);
            self.offsets[fd] += input.len;
            self.lengths[fd] = @max(self.lengths[fd], self.offsets[fd]);
            return input.len;
        }
        fn seek(ctx: *anyopaque, fd: usize, offset: u32) anyerror!u32 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            self.offsets[fd] = offset;
            return offset;
        }
        fn close(_: *anyopaque, _: usize) anyerror!void {}
    };
    var fake = Fake{};
    const io = Io{ .context = &fake, .open_fn = Fake.open, .read_fn = Fake.read, .write_fn = Fake.write, .seek_fn = Fake.seek, .close_fn = Fake.close };
    const manifest_a = try manifest_mod.parse("id=org.nebula.persist\nname=Persistent Test\nversion=1.0.0\nexecutable=/apps/persist.elf\n");
    const manifest_b = try manifest_mod.parse("id=org.nebula.persist\nname=Persistent Test\nversion=1.1.0\nexecutable=/apps/persist.elf\n");
    var store = Store.init(io);
    var backend = store.backend();
    try backend.begin_fn(backend.context, &manifest_a, 5);
    try backend.write_fn(backend.context, 0, "first");
    try backend.commit_fn(backend.context);
    try backend.begin_fn(backend.context, &manifest_b, 6);
    try backend.write_fn(backend.context, 0, "second");
    try backend.commit_fn(backend.context);
    var recovered = Store.init(io);
    const active = (try recovered.recover()) orelse return error.TestExpectedEqual;
    try testing.expectEqualStrings("1.1.0", active.manifest.versionSlice());
    var output: [16]u8 = undefined;
    try testing.expectEqualStrings("second", try recovered.loadActive(&output));
}

test "package catalog persists multiple applications and recovers upgrades" {
    const testing = std.testing;
    const Fake = struct {
        files: [98][512]u8 = [_][512]u8{[_]u8{0} ** 512} ** 98,
        lengths: [98]usize = [_]usize{0} ** 98,
        offsets: [98]usize = [_]usize{0} ** 98,
        present: [98]bool = [_]bool{false} ** 98,
        fn open(ctx: *anyopaque, path: []const u8, flags: u32) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            const index = fakePathIndex(path) orelse return error.NotFound;
            if (!self.present[index] and (flags & 0x40) == 0) return error.NotFound;
            if ((flags & 0x40) != 0) self.present[index] = true;
            if ((flags & 0x200) != 0) self.lengths[index] = 0;
            self.offsets[index] = 0;
            return index;
        }
        fn read(ctx: *anyopaque, fd: usize, output: []u8) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (fd >= 98 or !self.present[fd]) return error.BadFd;
            const count = @min(output.len, self.lengths[fd] -| self.offsets[fd]);
            @memcpy(output[0..count], self.files[fd][self.offsets[fd] .. self.offsets[fd] + count]);
            self.offsets[fd] += count;
            return count;
        }
        fn write(ctx: *anyopaque, fd: usize, input: []const u8) anyerror!usize {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (fd >= 98 or !self.present[fd] or input.len > self.files[fd].len -| self.offsets[fd]) return error.NoSpace;
            @memcpy(self.files[fd][self.offsets[fd] .. self.offsets[fd] + input.len], input);
            self.offsets[fd] += input.len;
            self.lengths[fd] = @max(self.lengths[fd], self.offsets[fd]);
            return input.len;
        }
        fn seek(ctx: *anyopaque, fd: usize, offset: u32) anyerror!u32 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (fd >= 98 or offset > self.files[fd].len) return error.BadFd;
            self.offsets[fd] = offset;
            return offset;
        }
        fn close(_: *anyopaque, _: usize) anyerror!void {}
    };
    var fake = Fake{};
    const io = Io{
        .context = &fake,
        .open_fn = Fake.open,
        .read_fn = Fake.read,
        .write_fn = Fake.write,
        .seek_fn = Fake.seek,
        .close_fn = Fake.close,
    };
    const alpha_v1 = try manifest_mod.parse("id=org.nebula.alpha\nname=Alpha\nversion=1.0.0\nexecutable=/apps/alpha.elf\n");
    const beta_v1 = try manifest_mod.parse("id=org.nebula.beta\nname=Beta\nversion=1.0.0\nexecutable=/apps/beta.elf\n");
    const alpha_v2 = try manifest_mod.parse("id=org.nebula.alpha\nname=Alpha\nversion=2.0.0\nexecutable=/apps/alpha.elf\n");
    var catalog = Catalog.init(io);
    try testing.expectEqual(@as(usize, 0), try catalog.recover());
    var backend = catalog.backend();
    try backend.begin_fn(backend.context, &alpha_v1, 9);
    try backend.write_fn(backend.context, 0, "pkg-alpha");
    try backend.commit_fn(backend.context);
    try backend.begin_fn(backend.context, &beta_v1, 8);
    try backend.write_fn(backend.context, 0, "pkg-beta");
    try backend.commit_fn(backend.context);
    try testing.expectEqual(@as(usize, 2), catalog.count());

    var recovered = Catalog.init(io);
    try testing.expectEqual(@as(usize, 2), try recovered.recover());
    var output: [64]u8 = undefined;
    try testing.expectEqualStrings("pkg-alpha", try recovered.load("org.nebula.alpha", &output));
    try testing.expectEqualStrings("pkg-beta", try recovered.load("org.nebula.beta", &output));

    backend = recovered.backend();
    try backend.begin_fn(backend.context, &alpha_v2, 12);
    try backend.write_fn(backend.context, 0, "pkg-alpha-v2");
    try backend.commit_fn(backend.context);
    var after_upgrade = Catalog.init(io);
    try testing.expectEqual(@as(usize, 2), try after_upgrade.recover());
    const alpha_entry = after_upgrade.find("org.nebula.alpha") orelse return error.TestExpectedEqual;
    try testing.expectEqualStrings("org.nebula.alpha", alpha_entry.idSlice());
    try testing.expectEqualStrings("pkg-alpha-v2", try after_upgrade.load("org.nebula.alpha", &output));
}
