const network = @import("../network/service.zig");
const types = @import("../network/types.zig");
pub const Error = network.Error;
pub const Manager = struct {
    service: *network.Manager,
    pub fn interface(self: *Manager, id: u8) Error!types.Interface {
        const iface = self.service.interfaces.get(id) catch return error.InterfaceUnavailable;
        return iface.*;
    }
    pub fn configure(self: *Manager, id: u8, config: network.Configuration) Error!void {
        return self.service.configureStatic(id, config);
    }
};
test "network settings facade uses registered interface information" {
    const t = @import("std").testing;
    var service = network.Manager{};
    try service.interfaces.register(.{ .id = 1, .name = "eth0", .mac = .{ .octets = .{ 2, 0, 0, 0, 0, 1 } } });
    var manager = Manager{ .service = &service };
    try t.expectEqualStrings("eth0", (try manager.interface(1)).name);
}
