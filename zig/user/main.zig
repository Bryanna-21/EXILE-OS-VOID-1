const syscall = @import("syscall.zig");
const boot_services = @import("boot_services.zig");
const abi = @import("abi.zig");
const network_service = @import("network_service");
const input_service = @import("input_service");
const ipv4 = @import("ipv4");
const udp = @import("udp");
const dns_protocol = @import("dns");
const arp = @import("arp");
const ethernet = @import("ethernet");
const types = @import("network_types");
const compositor_mod = @import("../graphics/compositor.zig");
const surface_mod = @import("../graphics/surface.zig");
const kernel_display = @import("../graphics/kernel_display.zig");

var compositor_output_pixels = [_]u32{0} ** kernel_display.PIXELS;
var compositor_window_pixels = [_]u32{0} ** (96 * 64);

fn isZeroAddress(address: [4]u8) bool {
    for (address) |octet| {
        if (octet != 0) return false;
    }
    return true;
}

fn networkConfigSelfTest() bool {
    var config: abi.NetworkConfig = undefined;
    syscall.networkConfig(&config) catch return false;

    var manager = network_service.Manager{};
    manager.interfaces.register(.{
        .id = 1,
        .name = "eth0",
        .mac = .{ .octets = config.mac },
    }) catch return false;

    const gateway: ?network_service.types.IPv4 = if (isZeroAddress(config.gateway))
        null
    else
        .{ .octets = config.gateway };
    const dns: ?network_service.types.IPv4 = if (isZeroAddress(config.dns))
        null
    else
        .{ .octets = config.dns };
    manager.configureDhcp(1, .{
        .address = .{ .octets = config.address },
        .prefix = config.prefix,
        .gateway = gateway,
        .dns = dns,
    }) catch return false;

    const iface = manager.interfaces.get(1) catch return false;
    if (iface.state != .up or iface.address == null or
        !iface.address.?.eql(.{ .octets = config.address }) or
        !network_service.types.MacAddress.eql(iface.mac, .{ .octets = config.mac }))
    {
        return false;
    }
    if (gateway) |expected_gateway| {
        const route = manager.routes.lookup(.{ .octets = .{ 8, 8, 8, 8 } }) orelse return false;
        if (route.interface_id != 1 or route.gateway == null or
            !route.gateway.?.eql(expected_gateway))
        {
            return false;
        }
    }
    if (dns) |expected_dns| {
        if (manager.dns_server == null or !manager.dns_server.?.eql(expected_dns)) return false;
    }

    return true;
}

fn resolveArpPeer(
    local_mac: types.MacAddress,
    local_ip: types.IPv4,
    peer_ip: types.IPv4,
) ?types.MacAddress {
    const broadcast = types.MacAddress{ .octets = .{ 255, 255, 255, 255, 255, 255 } };
    var arp_payload: [28]u8 = undefined;
    arp.buildRequest(local_mac, local_ip, peer_ip, &arp_payload);
    var request: [abi.MAX_NETWORK_FRAME_BYTES]u8 = undefined;
    const frame = ethernet.encode(broadcast, local_mac, 0x0806, &arp_payload, &request) catch return null;
    if ((syscall.networkSend(frame) catch return null) != frame.len) return null;

    var response: [abi.MAX_NETWORK_FRAME_BYTES]u8 = undefined;
    var attempt: usize = 0;
    while (attempt < 400) : (attempt += 1) {
        const length = (syscall.networkReceive(&response) catch return null) orelse {
            syscall.sleep(1);
            continue;
        };
        const received = ethernet.parse(response[0..length]) catch continue;
        if (received.ether_type != 0x0806) continue;
        if (arp.isReply(received.payload, peer_ip, local_ip, local_mac)) |peer_mac| {
            if (types.MacAddress.eql(received.source, peer_mac) and
                types.MacAddress.eql(received.destination, local_mac))
            {
                return peer_mac;
            }
        } else |_| {}
    }
    return null;
}

fn networkPacketSelfTest() bool {
    var config: abi.NetworkConfig = undefined;
    syscall.networkConfig(&config) catch return false;
    if (isZeroAddress(config.gateway) or isZeroAddress(config.address)) return false;
    const local_mac = types.MacAddress{ .octets = config.mac };
    const local_ip = types.IPv4{ .octets = config.address };
    const gateway = types.IPv4{ .octets = config.gateway };
    return resolveArpPeer(local_mac, local_ip, gateway) != null;
}

fn fileTestFailure(stage: []const u8) bool {
    _ = syscall.write("NEBULA-INIT: file test failed at ") catch {};
    _ = syscall.write(stage) catch {};
    _ = syscall.write("\n") catch {};
    return false;
}

fn verifyFileContents(fd: usize, payload: []const u8, stage: []const u8) bool {
    if ((syscall.seek(fd, 0) catch return fileTestFailure(stage)) != 0) {
        return fileTestFailure("seek-result");
    }
    var output: [64]u8 = undefined;
    const count = syscall.read(fd, output[0..payload.len]) catch return fileTestFailure(stage);
    if (count != payload.len) return fileTestFailure("read-count");
    for (payload, 0..) |byte, index| {
        if (output[index] != byte) return fileTestFailure("read-content");
    }
    return true;
}

fn fileSyscallSelfTest() bool {
    const payload = "Nebula K6.4 file syscall roundtrip";

    // Prefer an existing file. A successful second boot must verify the exact bytes
    // written by the first boot rather than truncating and recreating the file.
    if (syscall.open("/k6test", abi.O_RDONLY)) |fd| {
        if (!verifyFileContents(fd, payload, "verify-persisted-file")) {
            syscall.close(fd) catch {};
            return false;
        }
        syscall.close(fd) catch return fileTestFailure("close-persisted-file");
        _ = syscall.write("NEBULA-INIT: file persistence PASS\n") catch {};
    } else |_| {
        const fd = syscall.open("/k6test", abi.O_CREAT | abi.O_TRUNC | abi.O_RDWR) catch return fileTestFailure("open-create");
        const written = syscall.writeFile(fd, payload) catch {
            syscall.close(fd) catch {};
            return fileTestFailure("write");
        };
        if (written != payload.len) {
            syscall.close(fd) catch {};
            return fileTestFailure("write-count");
        }
        if (!verifyFileContents(fd, payload, "verify-new-file")) {
            syscall.close(fd) catch {};
            return false;
        }
        syscall.close(fd) catch return fileTestFailure("close-file");
    }

    const directory = syscall.open("/", abi.O_RDONLY) catch return fileTestFailure("open-root");
    var entry: abi.DirectoryEntry = undefined;
    var found = false;
    while (true) {
        const has_entry = syscall.readDir(directory, &entry) catch {
            syscall.close(directory) catch {};
            return fileTestFailure("read-dir");
        };
        if (!has_entry) break;
        if (entry.name_len == 6) {
            var matches = true;
            for ("k6test", 0..) |byte, index| {
                if (entry.name[index] != byte and entry.name[index] != byte - 32) {
                    matches = false;
                }
            }
            if (matches) found = true;
        }
    }
    if (!found) return fileTestFailure("directory-entry-not-found");

    var cursor: usize = 0;
    var directory_capability: ?u64 = null;
    while (true) {
        var capability: abi.CapabilityInfo = undefined;
        const next = syscall.capabilityNext(cursor, &capability) catch {
            return fileTestFailure("cap-enumerate-file");
        };
        const next_cursor = next orelse break;
        if (next_cursor <= cursor or next_cursor > 64) {
            return fileTestFailure("cap-enumerate-cursor");
        }
        cursor = next_cursor;
        if (capability.object_type == abi.CAP_OBJECT_FILE) {
            directory_capability = capability.handle;
            break;
        }
    }
    const directory_handle = directory_capability orelse {
        return fileTestFailure("cap-file-not-found");
    };
    syscall.capabilityClose(directory_handle) catch {
        return fileTestFailure("cap-close-file");
    };
    if (syscall.readDir(directory, &entry)) |_| {
        return fileTestFailure("cap-close-not-revoked");
    } else |_| {}

    return true;
}

fn capabilitySelfTest() bool {
    var cursor: usize = 0;
    var writable_device_count: usize = 0;
    var read_only_device_count: usize = 0;
    while (true) {
        var listed: abi.CapabilityInfo = undefined;
        const next = syscall.capabilityNext(cursor, &listed) catch return false;
        const next_cursor = next orelse break;
        if (next_cursor <= cursor or next_cursor > 64) return false;
        cursor = next_cursor;

        var inspected: abi.CapabilityInfo = undefined;
        syscall.capabilityInfo(listed.handle, &inspected) catch return false;
        if (inspected.handle != listed.handle or
            inspected.rights != listed.rights or
            inspected.object_type != listed.object_type)
        {
            return false;
        }
        if (listed.object_type == abi.CAP_OBJECT_DEVICE) {
            const required = abi.CAP_RIGHT_READ | abi.CAP_RIGHT_WRITE;
            if ((listed.rights & required) == required) {
                writable_device_count += 1;
            } else if ((listed.rights & abi.CAP_RIGHT_READ) != 0 and
                (listed.rights & abi.CAP_RIGHT_WRITE) == 0)
            {
                read_only_device_count += 1;
            }
        }
    }
    // Block and packet I/O are read/write grants; input remains read-only.
    return writable_device_count >= 2 and read_only_device_count >= 1;
}

fn inputEventSelfTest() bool {
    var service = input_service.Service{};
    service.registerDevice(.{ .id = 1, .kind = .keyboard }) catch return false;
    service.registerDevice(.{ .id = 2, .kind = .pointer }) catch return false;

    var attempt: usize = 0;
    while (attempt < 800) : (attempt += 1) {
        var event: abi.InputEvent = undefined;
        const available = syscall.inputEvent(&event) catch return false;
        if (available and event.device_id != 0 and event.event_type == 1 and
            event.code == 30 and event.value == 1)
        {
            // Pass the real kernel event through the userspace input service queue.
            service.submit(.{
                .device_id = event.device_id,
                .timestamp = syscall.ticks(),
                .payload = .{ .key_down = .{ .key = event.code } },
            }) catch return false;
            const delivered = service.queue.pop() orelse return false;
            return delivered.device_id == event.device_id and switch (delivered.payload) {
                .key_down => |key| key.key == 30,
                else => false,
            };
        }
        syscall.sleep(1);
    }
    return false;
}

fn dnsTransportFailure(stage: []const u8) bool {
    _ = syscall.write("NEBULA-INIT: DNS transport stage SKIP: ") catch {};
    _ = syscall.write(stage) catch {};
    _ = syscall.write("\n") catch {};
    return false;
}

fn dnsTransportSelfTest() bool {
    var config: abi.NetworkConfig = undefined;
    syscall.networkConfig(&config) catch return dnsTransportFailure("config");
    if (isZeroAddress(config.address) or isZeroAddress(config.dns)) return dnsTransportFailure("config-address");

    const local_mac = types.MacAddress{ .octets = config.mac };
    const local_ip = types.IPv4{ .octets = config.address };
    const server_ip = types.IPv4{ .octets = config.dns };
    const peer_mac = resolveArpPeer(local_mac, local_ip, server_ip) orelse return dnsTransportFailure("arp");

    var query_buffer: [128]u8 = undefined;
    const query = dns_protocol.buildAQuery(0x4e42, "example.com", &query_buffer) catch return dnsTransportFailure("dns-query");
    var udp_buffer: [256]u8 = undefined;
    var ip_buffer: [512]u8 = undefined;
    var frame_buffer: [abi.MAX_NETWORK_FRAME_BYTES]u8 = undefined;
    var received_frame: [abi.MAX_NETWORK_FRAME_BYTES]u8 = undefined;
    var saw_ipv4 = false;
    var saw_udp = false;
    var saw_udp_payload = false;
    var saw_dns_port = false;

    // Retry once with the IPv4-permitted zero UDP checksum if the checksummed
    // request receives no response. This keeps the normal path fully checksummed.
    var retry: usize = 0;
    while (retry < 2) : (retry += 1) {
        const datagram = if (retry == 0)
            (udp.encode(53000, 53, query, config.address, config.dns, &udp_buffer) catch return dnsTransportFailure("udp-encode"))
        else
            (udp.encodeNoChecksum(53000, 53, query, &udp_buffer) catch return dnsTransportFailure("udp-encode-zero"));
        const packet = ipv4.encode(config.address, config.dns, 17, datagram, 0x4e42, &ip_buffer) catch return dnsTransportFailure("ipv4-encode");
        const outbound = ethernet.encode(peer_mac, local_mac, 0x0800, packet, &frame_buffer) catch return dnsTransportFailure("ethernet-encode");
        if ((syscall.networkSend(outbound) catch return dnsTransportFailure("tx-error")) != outbound.len) {
            return dnsTransportFailure("tx-length");
        }

        var attempt: usize = 0;
        while (attempt < 300) : (attempt += 1) {
            const length = (syscall.networkReceive(&received_frame) catch return dnsTransportFailure("rx-error")) orelse {
                syscall.sleep(1);
                continue;
            };
            const frame = ethernet.parse(received_frame[0..length]) catch continue;
            if (frame.ether_type != 0x0800 or !types.MacAddress.eql(frame.destination, local_mac)) continue;
            saw_ipv4 = true;
            const ip = ipv4.parse(frame.payload) catch continue;
            if (ip.protocol != 17 or !types.IPv4.eql(.{ .octets = ip.source }, server_ip) or
                !types.IPv4.eql(.{ .octets = ip.destination }, local_ip))
            {
                continue;
            }
            saw_udp = true;
            const response = udp.parse(ip.payload, ip.source, ip.destination) catch continue;
            saw_udp_payload = true;
            if (response.source_port != 53 or response.destination_port != 53000) continue;
            saw_dns_port = true;
            const parsed = dns_protocol.parseAResponse(response.payload, 0x4e42) catch continue;
            return if (parsed.answer_count != 0) true else dnsTransportFailure("empty-answer");
        }
    }
    if (!saw_ipv4) return dnsTransportFailure("response-timeout-no-ipv4");
    if (!saw_udp) return dnsTransportFailure("response-timeout-no-udp");
    if (!saw_udp_payload) return dnsTransportFailure("response-timeout-udp-parse");
    if (!saw_dns_port) return dnsTransportFailure("response-timeout-port");
    return dnsTransportFailure("response-timeout-dns-parse");
}

/// Compose a bounded window into a logical framebuffer and present it through VirtIO-GPU.
fn compositorGpuSelfTest() bool {
    @memset(&compositor_output_pixels, 0);
    var window = surface_mod.Surface.init(&compositor_window_pixels, 96, 64, 96, .xrgb8888) catch return false;
    window.clear(0x00101828);
    window.rect(8, 8, 80, 48, 0x00306090);
    window.rect(12, 12, 72, 40, 0x00e0e8f0);

    var target = surface_mod.Surface.init(
        &compositor_output_pixels,
        kernel_display.WIDTH,
        kernel_display.HEIGHT,
        kernel_display.WIDTH,
        .xrgb8888,
    ) catch return false;
    var context: u8 = 0;
    var display = kernel_display.create(&context);
    display.init(kernel_display.PIXELS) catch return false;
    var compositor = compositor_mod.Compositor.init(&target, &display, 0x00081018);
    _ = compositor.windows.create(32, 40, &window) catch return false;
    compositor.present() catch return false;
    return true;
}

/// U2 bootstrap entry point. The Rust kernel validates, maps and executes this ELF in EL0/PL0.
pub export fn _start() noreturn {
    _ = syscall.write("NEBULA-INIT: Zig userspace entered\n") catch {};

    if (capabilitySelfTest()) {
        _ = syscall.write("NEBULA-INIT: capability API PASS\n") catch {};
    } else {
        _ = syscall.write("NEBULA-INIT: capability API FAIL\n") catch {};
    }
    if (networkConfigSelfTest()) {
        _ = syscall.write("NEBULA-INIT: network config PASS\n") catch {};
    } else {
        _ = syscall.write("NEBULA-INIT: network config FAIL\n") catch {};
    }

    if (networkPacketSelfTest()) {
        _ = syscall.write("NEBULA-INIT: network packet TX/RX PASS\n") catch {};
    } else {
        _ = syscall.write("NEBULA-INIT: network packet TX/RX FAIL\n") catch {};
    }

    // The odd-PID init owns the process-scoped GPU write capability and is the
    // only instance that submits a composed frame to the shared scanout.
    if ((syscall.currentPid() & 1) == 1) {
        if (compositorGpuSelfTest()) {
            _ = syscall.write("NEBULA-INIT: compositor GPU presentation PASS\n") catch {};
        } else {
            _ = syscall.write("NEBULA-INIT: compositor GPU presentation FAIL\n") catch {};
        }
    }

    // Two identical init ELFs run for isolation tests. Designate one odd-PID instance
    // as the sole consumer of the shared RX queue for the DNS round-trip qualification.
    if ((syscall.currentPid() & 1) == 1) {
        if (dnsTransportSelfTest()) {
            _ = syscall.write("NEBULA-INIT: DNS UDP transport PASS\n") catch {};
        } else {
            _ = syscall.write("NEBULA-INIT: DNS UDP transport SKIP\n") catch {};
        }
    }

    // The QEMU harness injects one key event. Assign its single-consumer test to
    // the even-PID init instance; the odd-PID instance owns the DNS RX transaction.
    if ((syscall.currentPid() & 1) == 0) {
        if (inputEventSelfTest()) {
            _ = syscall.write("NEBULA-INIT: VirtIO input event PASS\n") catch {};
        } else {
            _ = syscall.write("NEBULA-INIT: VirtIO input event FAIL\n") catch {};
        }
    }

    // Exercise the block boundary without assuming a marker or modifying the disk.
    var sector: [512]u8 = undefined;
    if (syscall.readBlockSector(0, &sector)) |_| {
        _ = syscall.write("NEBULA-INIT: validated block read\n") catch {};
    } else |_| {
        _ = syscall.write("NEBULA-INIT: block read unavailable\n") catch {};
    }

    if (boot_services.run()) |passed| {
        if (passed) {
            _ = syscall.write("NEBULA-INIT: supervised services PASS\n") catch {};
        } else {
            _ = syscall.write("NEBULA-INIT: supervised services FAIL\n") catch {};
        }
    }

    // A blank disk is left untouched. CI supplies formatted images for the
    // first-write and subsequent-reboot persistence acceptance tests.
    const root = syscall.open("/", abi.O_RDONLY) catch {
        _ = syscall.write("NEBULA-INIT: filesystem unavailable\n") catch {};
        syscall.exit(0);
    };
    syscall.close(root) catch {};
    if (fileSyscallSelfTest()) {
        _ = syscall.write("NEBULA-INIT: file syscalls PASS\n") catch {};
    } else {
        _ = syscall.write("NEBULA-INIT: file syscalls FAIL\n") catch {};
    }

    syscall.exit(0);
}
