/// RFC 1071 one's-complement checksum over network-order bytes.
pub fn internet(data: []const u8) u16 {
    var sum: u64 = 0;
    var i: usize = 0;
    while (i + 1 < data.len) : (i += 2) {
        sum += (@as(u16, data[i]) << 8) | data[i + 1];
    }
    if (i < data.len) sum += @as(u16, data[i]) << 8;
    while (sum >> 16 != 0) sum = (sum & 0xffff) + (sum >> 16);
    return ~@as(u16, @truncate(sum));
}

pub fn valid(data: []const u8) bool {
    return internet(data) == 0;
}

test "internet checksum handles even and odd payloads" {
    const t = @import("std").testing;
    const header = [_]u8{ 0x45, 0, 0, 20, 0, 1, 0, 0, 64, 17, 0, 0, 192, 0, 2, 1, 198, 51, 100, 2 };
    const sum = internet(&header);
    var checked = header;
    checked[10] = @truncate(sum >> 8);
    checked[11] = @truncate(sum);
    try t.expect(valid(&checked));
    try t.expect(internet("abc") != 0);
}
