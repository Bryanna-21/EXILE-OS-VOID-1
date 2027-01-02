const std = @import("std");
const abi = @import("abi.zig");
const builtin = @import("builtin");
const syscall = @import("syscall.zig");
const supervisor_mod = @import("supervisor.zig");
const backend_mod = @import("kernel_backend.zig");
const service_manifest = @import("service_manifest.zig");
const service_manager = @import("service_manager.zig");
const build_options = @import("build_options");
const runtime_manifest = app_registry.manifest_parser;
const app_registry = @import("app_registry");
const app_lifecycle = @import("runtime_lifecycle");
const input_service = @import("input_service");

const network_types = @import("network_types");
const ethernet = @import("ethernet");
const arp = @import("arp");
const ipv4 = @import("ipv4");
const tcp_sessions = @import("tcp_service");
const dhcp = @import("dhcp");
const persistent_store = @import("persistent_store");

const runtime_id: supervisor_mod.Id = @intFromEnum(service_manifest.Id.runtime);
const network_id: supervisor_mod.Id = @intFromEnum(service_manifest.Id.network);
const input_id: supervisor_mod.Id = @intFromEnum(service_manifest.Id.input_broker);
const system_ui_id: supervisor_mod.Id = @intFromEnum(service_manifest.Id.system_ui);
const heartbeat_interval: u64 = 5;
const heartbeat_timeout: u64 = 40;
const service_test_ticks: u64 = 500;

var package_io_context: u8 = 0;
fn packageStoreOpen(_: *anyopaque, path: []const u8, flags: u32) anyerror!usize {
    return try syscall.open(path, flags);
}
fn packageStoreRead(_: *anyopaque, fd: usize, output: []u8) anyerror!usize {
    return try syscall.read(fd, output);
}
fn packageStoreWrite(_: *anyopaque, fd: usize, bytes: []const u8) anyerror!usize {
    return try syscall.writeFile(fd, bytes);
}
fn packageStoreSeek(_: *anyopaque, fd: usize, offset: u32) anyerror!u32 {
    return try syscall.seek(fd, offset);
}
fn packageStoreClose(_: *anyopaque, fd: usize) anyerror!void {
    return try syscall.close(fd);
}

var package_catalog = persistent_store.Catalog.init(.{
    .context = &package_io_context,
    .open_fn = packageStoreOpen,
    .read_fn = packageStoreRead,
    .write_fn = packageStoreWrite,
    .seek_fn = packageStoreSeek,
    .close_fn = packageStoreClose,
});

var ui_pixels = [_]u32{0} ** abi.GPU_FRAME_PIXELS;
var runtime_registry = app_registry.Registry{};
var input_service_state = input_service.Service{};
var network_arp_payload: [28]u8 = undefined;
var network_frame_buffer: [abi.MAX_NETWORK_FRAME_BYTES]u8 = undefined;
var network_received_frame: [abi.MAX_NETWORK_FRAME_BYTES]u8 = undefined;
var network_config: abi.NetworkConfig = undefined;
var network_gateway_mac = network_types.MacAddress{ .octets = .{ 0, 0, 0, 0, 0, 0 } };
var network_tcp_manager = tcp_sessions.Manager{};
var network_lease_manager: ?dhcp.LeaseManager = null;
var network_dhcp_xid: u32 = 0x4e42_4c31;
var network_dhcp_pending_config: ?dhcp.Configuration = null;
var network_lease_expired = false;

const Status = struct {
    ready: [service_manifest.services.len]bool = [_]bool{false} ** service_manifest.services.len,
    waiting_to_start: [service_manifest.services.len]bool = [_]bool{false} ** service_manifest.services.len,
    stopped: [service_manifest.services.len]bool = [_]bool{false} ** service_manifest.services.len,
    heartbeats: [service_manifest.services.len]u32 = [_]u32{0} ** service_manifest.services.len,
    last_heartbeat: [service_manifest.services.len]u64 = [_]u64{0} ** service_manifest.services.len,
    runtime_manifest_ok: bool = false,
    network_capability_ok: bool = false,
    input_capability_ok: bool = false,
    display_capability_ok: bool = false,
    key_event_seen: bool = false,
    crash_notice_seen: bool = false,
    ui_pid: u64 = 0,
    watchdog_recovered: bool = false,
    input_heartbeats_after_key: u32 = 0,
};

fn sendMessage(pid: u64, command: u8, id: u8) bool {
    var message = abi.IpcMessage{
        .len = 2,
        .bytes = [_]u8{0} ** 64,
    };
    message.bytes[0] = command;
    message.bytes[1] = id;
    return (syscall.send(pid, &message) catch return false) == 2;
}

fn sendMessageReliable(pid: u64, command: u8, id: u8) bool {
    var attempts: usize = 0;
    while (attempts < 2000) : (attempts += 1) {
        if (sendMessage(pid, command, id)) return true;
        syscall.sleep(1);
    }
    return false;
}

fn sendParent(command: u8, id: u8) bool {
    return sendMessage(syscall.parentPid(), command, id);
}

/// Startup notifications are sent to a bounded parent IPC queue. Retry when
/// it is temporarily full so a capability marker cannot crowd out the READY
/// message that releases the supervisor's startup wait.
fn sendParentReliable(command: u8, id: u8) bool {
    return sendMessageReliable(syscall.parentPid(), command, id);
}

fn receiveStart(id: u8) bool {
    var attempts: usize = 0;
    while (attempts < 2000) : (attempts += 1) {
        // Re-advertise the receive endpoint until the supervisor acknowledges
        // it. This supports rendezvous-style IPC as well as queued IPC.
        if (attempts % 8 == 0) _ = sendParent('W', id);
        var message = abi.IpcMessage{
            .len = 0,
            .bytes = [_]u8{0} ** 64,
        };
        if (syscall.receiveNonblocking(&message) catch null) |length| {
            if (length == 2 and message.len == 2 and message.bytes[1] == id) {
                if (message.bytes[0] == 'X') {
                    if (!sendParentReliable('T', id)) syscall.exit(47);
                    syscall.exit(0);
                }
                if (message.bytes[0] == 'S') return true;
            }
        }
        syscall.sleep(1);
    }
    return false;
}

fn recordMessage(status: *Status, message: *const abi.IpcMessage) void {
    if (message.len != 2) return;
    const command = message.bytes[0];
    const raw_id = message.bytes[1];
    if (raw_id >= service_manifest.services.len) return;
    const id: usize = raw_id;
    switch (command) {
        'W' => status.waiting_to_start[id] = true,
        'R' => {
            status.ready[id] = true;
            status.last_heartbeat[id] = syscall.ticks();
        },
        'H' => {
            status.heartbeats[id] +|= 1;
            status.last_heartbeat[id] = syscall.ticks();
            if (id == input_id and status.key_event_seen) {
                status.input_heartbeats_after_key +|= 1;
            }
        },
        'T' => status.stopped[id] = true,
        'M' => status.runtime_manifest_ok = true,
        'N' => status.network_capability_ok = true,
        'I' => status.input_capability_ok = true,
        'D' => status.display_capability_ok = true,
        'K' => {
            status.key_event_seen = true;
            if (status.ui_pid != 0) _ = sendMessage(status.ui_pid, 'K', system_ui_id);
        },
        'F' => status.crash_notice_seen = true,
        else => {},
    }
}

fn receiveOne(status: *Status, blocking: bool) bool {
    var message = abi.IpcMessage{
        .len = 0,
        .bytes = [_]u8{0} ** 64,
    };
    const received = if (blocking)
        (syscall.receive(&message) catch return false)
    else
        (syscall.receiveNonblocking(&message) catch return false);
    const length = received orelse return false;
    if (length > message.bytes.len or message.len != @as(u32, @intCast(length))) return false;
    recordMessage(status, &message);
    return true;
}

fn waitForStartWaiter(
    id: supervisor_mod.Id,
    supervisor: *supervisor_mod.Supervisor,
    backend: supervisor_mod.Backend,
    status: *Status,
) bool {
    var attempts: usize = 0;
    while (!status.waiting_to_start[id] and attempts < 2000) : (attempts += 1) {
        _ = receiveOne(status, false);
        const exited = supervisor.pollExit(id, backend) catch return false;
        if (exited != null or (supervisor.state(id) orelse .failed) != .running) return false;
        syscall.sleep(1);
    }
    return status.waiting_to_start[id];
}

fn waitForReady(
    id: supervisor_mod.Id,
    supervisor: *supervisor_mod.Supervisor,
    backend: supervisor_mod.Backend,
    status: *Status,
) bool {
    var attempts: usize = 0;
    while (!status.ready[id] and attempts < 2000) : (attempts += 1) {
        if (receiveOne(status, false)) continue;
        const exited = supervisor.pollExit(id, backend) catch return false;
        if (exited != null or (supervisor.state(id) orelse .failed) != .running) return false;
        syscall.sleep(1);
    }
    return status.ready[id];
}

fn findDeviceCapability(device_class: u32, required_rights: u32) ?u64 {
    var cursor: usize = 0;
    while (true) {
        var capability: abi.CapabilityInfo = undefined;
        const next = syscall.capabilityNext(cursor, &capability) catch return null;
        const next_cursor = next orelse return null;
        if (next_cursor <= cursor or next_cursor > 64) return null;
        cursor = next_cursor;
        if (capability.object_type != abi.CAP_OBJECT_DEVICE) continue;
        const class = syscall.capabilityDeviceClass(capability.handle) catch continue;
        const has_rights = (capability.rights & required_rights) == required_rights;
        if (class == device_class and has_rights) return capability.handle;
    }
}

fn delegateDeviceCapability(id: supervisor_mod.Id, pid: u64) bool {
    const descriptor = service_manifest.descriptor(@enumFromInt(id));
    const device_class = descriptor.device_class orelse return true;
    const retained_rights = descriptor.device_rights | abi.CAP_RIGHT_TRANSFER;
    const original = findDeviceCapability(device_class, retained_rights) orelse return false;
    const duplicate = syscall.capabilityDuplicate(original, retained_rights) catch return false;
    const transfer = abi.CapabilityTransfer{
        .target_pid = pid,
        .rights = descriptor.device_rights,
        .reserved = 0,
    };
    _ = syscall.capabilityTransfer(duplicate, &transfer) catch return false;
    return true;
}

fn entryFor(id: service_manifest.Id) usize {
    return switch (id) {
        .runtime => @intFromPtr(&runtimeServiceEntry),
        .network => @intFromPtr(&networkServiceEntry),
        .input_broker => @intFromPtr(&inputBrokerServiceEntry),
        .system_ui => @intFromPtr(&systemUiServiceEntry),
    };
}

fn registerServices(supervisor: *supervisor_mod.Supervisor) bool {
    for (service_manifest.services) |descriptor| {
        var dependencies: [service_manifest.services.len]supervisor_mod.Id = undefined;
        for (descriptor.dependencies, 0..) |dependency, index| {
            dependencies[index] = @intFromEnum(dependency);
        }
        const id = supervisor.register(
            descriptor.name,
            dependencies[0..descriptor.dependencies.len],
            descriptor.restart_policy,
            descriptor.restart_limit,
            entryFor(descriptor.id),
            0,
        ) catch return false;
        if (id != @intFromEnum(descriptor.id)) return false;
    }
    return true;
}

fn startNextService(
    supervisor: *supervisor_mod.Supervisor,
    backend: supervisor_mod.Backend,
    expected: ?supervisor_mod.Id,
    status: *Status,
) bool {
    const started = supervisor.startNext(backend) catch return false;
    const id = started orelse return false;
    if (expected) |wanted| if (id != wanted) return false;
    const pid = supervisor.processId(id) orelse return false;
    if (id == system_ui_id) status.ui_pid = pid;
    if (!delegateDeviceCapability(id, pid)) {
        _ = syscall.write("NEBULA-SERVICE: device capability delegation failed\n") catch {};
        return false;
    }
    status.ready[id] = false;
    status.waiting_to_start[id] = false;
    status.last_heartbeat[id] = syscall.ticks();
    if (!waitForStartWaiter(id, supervisor, backend, status)) {
        _ = syscall.write("NEBULA-SERVICE: worker receive handshake failed\n") catch {};
        return false;
    }
    if (!sendMessage(pid, 'S', id)) {
        _ = syscall.write("NEBULA-SERVICE: worker start message failed\n") catch {};
        return false;
    }
    if (!waitForReady(id, supervisor, backend, status)) {
        _ = syscall.write("NEBULA-SERVICE: worker readiness failed\n") catch {};
        return false;
    }
    if (id == system_ui_id and status.key_event_seen) _ = sendMessage(pid, 'K', system_ui_id);
    return true;
}

fn startAllServices(supervisor: *supervisor_mod.Supervisor, backend: supervisor_mod.Backend, status: *Status) bool {
    for (service_manifest.services) |descriptor| {
        const id: supervisor_mod.Id = @intFromEnum(descriptor.id);
        var started = false;
        var attempts: u8 = 0;
        while (!started and attempts <= descriptor.restart_limit) : (attempts += 1) {
            started = startNextService(supervisor, backend, id, status);
            if (!started and (supervisor.state(id) orelse .failed) != .restart_pending) {
                return false;
            }
        }
        if (!started) return false;
    }
    return true;
}

fn packageStoreSelfTest() ?bool {
    const root = syscall.open("/", abi.O_RDONLY) catch return null;
    syscall.close(root) catch return false;
    const recovered_count = package_catalog.recover() catch return false;
    if (recovered_count != 0) {
        _ = syscall.write("NEBULA-PKG: persistent package recovery PASS\n") catch {};
        return true;
    }

    const manifest = runtime_manifest.parse(
        "id=org.nebula.k11-store-test\nname=K11 Store Test\nversion=1.0.0\nexecutable=/apps/k11-store-test.elf\n",
    ) catch return false;
    const backend = package_catalog.backend();
    const fixture = "NEBULA-K11-PERSISTENT-PACKAGE-RECORD";
    backend.begin_fn(backend.context, &manifest, fixture.len) catch return false;
    backend.write_fn(backend.context, 0, fixture) catch {
        backend.rollback_fn(backend.context) catch {};
        return false;
    };
    backend.commit_fn(backend.context) catch {
        backend.rollback_fn(backend.context) catch {};
        return false;
    };
    var recovered = persistent_store.Catalog.init(package_catalog.io);
    if ((recovered.recover() catch return false) != 1) return false;
    var output: [64]u8 = undefined;
    const loaded = recovered.load("org.nebula.k11-store-test", &output) catch return false;
    if (!std.mem.eql(u8, loaded, fixture)) return false;
    _ = syscall.write("NEBULA-PKG: persistent package store PASS\n") catch {};
    return true;
}

fn runtimeRegistrySelfTest() bool {
    const manifests = [_][]const u8{
        "id=org.nebula.launcher\nname=Nebula Launcher\nversion=1.0.0\nexecutable=/apps/launcher.elf\npermissions=display,input\n",
        "id=org.nebula.settings\nname=Settings\nversion=1.0.0\nexecutable=/apps/settings.elf\npermissions=storage,display\n",
        "id=org.nebula.terminal\nname=Terminal\nversion=1.0.0\nexecutable=/apps/terminal.elf\n",
    };
    for (manifests) |source| {
        const manifest = runtime_manifest.parse(source) catch return false;
        runtime_registry.add(manifest) catch return false;
    }
    return runtime_registry.count() == manifests.len and
        runtime_registry.find("org.nebula.launcher") != null and
        runtime_registry.find("org.nebula.settings") != null and
        runtime_registry.find("org.nebula.terminal") != null;
}

/// Exercise the real file-backed execution path when a filesystem image is
/// present. Blank-media kernel qualification skips this optional app fixture;
/// filesystem acceptance profiles create it before the resident services start.
fn appExecutionSelfTest() ?bool {
    const executable_path = if (builtin.cpu.arch == .aarch64) "/k9app-a64.elf" else "/k9app-a32.elf";
    const fd = syscall.open(executable_path, abi.O_RDONLY) catch return null;
    syscall.close(fd) catch {
        _ = syscall.write("NEBULA-APP: fixture close failed\n") catch {};
        return false;
    };

    const manifest_source = if (builtin.cpu.arch == .aarch64)
        "id=org.nebula.k9-exec-test\nname=K9 Execution Test\nversion=1.0.0\nexecutable=/k9app-a64.elf\n"
    else
        "id=org.nebula.k9-exec-test\nname=K9 Execution Test\nversion=1.0.0\nexecutable=/k9app-a32.elf\n";
    const manifest = runtime_manifest.parse(manifest_source) catch {
        _ = syscall.write("NEBULA-APP: manifest parse failed\n") catch {};
        return false;
    };
    var manager = app_lifecycle.Manager{};
    manager.attachBackend(backend_mod.applicationBackend());
    const app_id = manager.register(manifest) catch {
        _ = syscall.write("NEBULA-APP: lifecycle registration failed\n") catch {};
        return false;
    };
    _ = manager.launch(app_id) catch {
        _ = syscall.write("NEBULA-APP: kernel file execution failed\n") catch {};
        return false;
    };

    var attempts: usize = 0;
    while (attempts < 2000) : (attempts += 1) {
        const status = manager.poll(app_id) catch {
            _ = syscall.write("NEBULA-APP: child process poll failed\n") catch {};
            return false;
        };
        if (status) |exit_code| {
            if (exit_code == 0) return true;
            _ = syscall.write("NEBULA-APP: child exited with failure status\n") catch {};
            return false;
        }
        syscall.sleep(1);
    }
    _ = manager.stop(app_id) catch {};
    _ = syscall.write("NEBULA-APP: child execution timed out\n") catch {};
    return false;
}

fn networkServiceProbe() bool {
    syscall.networkConfig(&network_config) catch return false;
    if (network_config.address[0] == 0 or network_config.gateway[0] == 0) return false;
    const local_mac = network_types.MacAddress{ .octets = network_config.mac };
    const local_ip = network_types.IPv4{ .octets = network_config.address };
    const peer_ip = network_types.IPv4{ .octets = network_config.gateway };
    const broadcast = network_types.MacAddress{ .octets = .{ 255, 255, 255, 255, 255, 255 } };

    arp.buildRequest(local_mac, local_ip, peer_ip, &network_arp_payload);
    const outbound = ethernet.encode(broadcast, local_mac, 0x0806, &network_arp_payload, &network_frame_buffer) catch return false;
    if ((syscall.networkSend(outbound) catch return false) != outbound.len) return false;

    var attempt: usize = 0;
    while (attempt < 400) : (attempt += 1) {
        const length = (syscall.networkReceive(&network_received_frame) catch return false) orelse {
            syscall.sleep(1);
            continue;
        };
        const parsed = ethernet.parse(network_received_frame[0..length]) catch continue;
        if (parsed.ether_type != 0x0806) continue;
        if (arp.isReply(parsed.payload, peer_ip, local_ip, local_mac)) |peer_mac| {
            if (network_types.MacAddress.eql(parsed.source, peer_mac) and
                network_types.MacAddress.eql(parsed.destination, local_mac))
            {
                network_gateway_mac = peer_mac;
                network_lease_manager = dhcp.LeaseManager.init(toDhcpConfiguration(network_config), syscall.ticks());
                network_lease_expired = false;
                return network_config.lease_seconds != 0 and network_config.server[0] != 0;
            }
        } else |_| {}
    }
    return false;
}

fn toDhcpConfiguration(config: abi.NetworkConfig) dhcp.Configuration {
    return .{
        .address = config.address,
        .prefix = config.prefix,
        .gateway = config.gateway,
        .dns = config.dns,
        .mac = config.mac,
        .lease_seconds = config.lease_seconds,
        .server = config.server,
    };
}

fn fromDhcpConfiguration(config: dhcp.Configuration) abi.NetworkConfig {
    return .{
        .address = config.address,
        .prefix = config.prefix,
        .reserved = .{ 0, 0, 0 },
        .gateway = config.gateway,
        .dns = config.dns,
        .mac = config.mac,
        .reserved_tail = .{ 0, 0 },
        .lease_seconds = config.lease_seconds,
        .server = config.server,
    };
}

fn ingestDhcpReply(frame: []const u8, now: u64) void {
    if (network_lease_manager) |*manager| {
        const current = toDhcpConfiguration(network_config);
        if (manager.phase == .discovering) {
            const offered = dhcp.parseOffer(frame, network_dhcp_xid, current) catch return;
            network_dhcp_pending_config = offered;
            manager.beginRequest(now);
            sendDhcpSelectRequest(manager, now, offered);
            _ = syscall.write("NEBULA-NET: DHCP offer accepted; requesting lease\n") catch {};
            return;
        }

        const request_config = if (manager.phase == .requesting)
            (network_dhcp_pending_config orelse return)
        else
            current;
        const was_selecting = manager.phase == .requesting;
        const renewed = dhcp.parseReply(frame, network_dhcp_xid, request_config) catch |err| {
            if (err == error.Nak) {
                if (!network_lease_expired) _ = syscall.write("NEBULA-NET: DHCP lease NAK; network paused\n") catch {};
                network_lease_expired = true;
                network_dhcp_pending_config = null;
                manager.expire();
            }
            return;
        };
        // A selecting ACK must come from the server that made the offer and
        // must confirm the exact offered address; do not accept a competing ACK.
        if (was_selecting and
            (!std.mem.eql(u8, &renewed.server, &request_config.server) or
            !std.mem.eql(u8, &renewed.address, &request_config.address)))
        {
            return;
        }
        const updated = fromDhcpConfiguration(renewed);
        syscall.networkConfigUpdate(&updated) catch return;
        const route_changed = !std.mem.eql(u8, &renewed.address, &current.address) or
            !std.mem.eql(u8, &renewed.gateway, &current.gateway);
        network_config = updated;
        network_dhcp_pending_config = null;
        manager.apply(renewed, now);
        network_lease_expired = false;
        if (route_changed and !networkServiceProbe()) network_lease_expired = true;
        _ = syscall.write("NEBULA-NET: DHCP lease acquired or renewed PASS\n") catch {};
    }
}

fn sendDhcpLeaseRequest(manager: *dhcp.LeaseManager, now: u64, rebind: bool) void {
    network_dhcp_xid = @truncate(now ^ syscall.currentPid() ^ 0x4e42_4c31);
    if (network_dhcp_xid == 0) network_dhcp_xid = 1;
    var frame: [abi.MAX_NETWORK_FRAME_BYTES]u8 = undefined;
    const length = dhcp.buildRequest(
        toDhcpConfiguration(network_config),
        network_dhcp_xid,
        network_gateway_mac.octets,
        rebind,
        &frame,
    ) orelse return;
    if ((syscall.networkSend(frame[0..length]) catch return) == length) manager.requestSent(now);
}

fn sendDhcpDiscover(manager: *dhcp.LeaseManager, now: u64) void {
    network_dhcp_xid = @truncate(now ^ syscall.currentPid() ^ 0x4e42_4c31 ^ 0xd15c_0e7e);
    if (network_dhcp_xid == 0) network_dhcp_xid = 1;
    network_dhcp_pending_config = null;
    var frame: [abi.MAX_NETWORK_FRAME_BYTES]u8 = undefined;
    const length = dhcp.buildDiscover(network_config.mac, network_dhcp_xid, &frame) orelse return;
    if ((syscall.networkSend(frame[0..length]) catch return) == length) manager.requestSent(now);
}

fn sendDhcpSelectRequest(manager: *dhcp.LeaseManager, now: u64, offered: dhcp.Configuration) void {
    var frame: [abi.MAX_NETWORK_FRAME_BYTES]u8 = undefined;
    const length = dhcp.buildSelectRequest(offered, network_dhcp_xid, &frame) orelse return;
    if ((syscall.networkSend(frame[0..length]) catch return) == length) manager.requestSent(now);
}

fn serviceDhcpLease(now: u64) void {
    if (network_lease_manager) |*manager| {
        switch (manager.poll(now)) {
            .none => {},
            .expired => {
                if (!network_lease_expired) {
                    network_lease_expired = true;
                    _ = syscall.write("NEBULA-NET: DHCP lease expired; network paused\n") catch {};
                }
            },
            .renew => sendDhcpLeaseRequest(manager, now, false),
            .rebind => sendDhcpLeaseRequest(manager, now, true),
            .discover => sendDhcpDiscover(manager, now),
            .request => {
                if (network_dhcp_pending_config) |offered| {
                    sendDhcpSelectRequest(manager, now, offered);
                } else {
                    manager.expire();
                }
            },
        }
    }
}

fn initializeInputService(service: *input_service.Service) bool {
    service.registerDevice(.{ .id = 1, .kind = .keyboard }) catch return false;
    service.registerDevice(.{ .id = 2, .kind = .pointer }) catch return false;
    return true;
}

fn renderSystemUi(key_seen: bool, phase: u32) void {
    @memset(ui_pixels[0..], 0x00101828);
    var y: usize = 12;
    while (y < 52) : (y += 1) {
        var x: usize = 12;
        while (x < 308) : (x += 1) {
            ui_pixels[y * 320 + x] = 0x00306090;
        }
    }
    y = 64;
    while (y < 220) : (y += 1) {
        var x: usize = 12;
        while (x < 308) : (x += 1) {
            ui_pixels[y * 320 + x] = 0x00202838;
        }
    }
    var bar: usize = 0;
    while (bar < 4) : (bar += 1) {
        const width: usize = 44 + bar * 38;
        y = 88 + bar * 24;
        var x: usize = 28;
        while (x < 28 + width) : (x += 1) {
            ui_pixels[y * 320 + x] = if (key_seen) 0x0060c0a0 else 0x0070a0d0;
            if (y + 1 < 240) ui_pixels[(y + 1) * 320 + x] = ui_pixels[y * 320 + x];
        }
    }
    const marker_x: usize = 280 + @as(usize, @intCast(phase % 16));
    y = 192;
    while (y < 204) : (y += 1) {
        var x = marker_x;
        while (x < marker_x + 8 and x < 312) : (x += 1) {
            ui_pixels[y * 320 + x] = if (key_seen) 0x00f0d060 else 0x00d0d8e8;
        }
    }
}

fn runRuntimeWorker(id: u8) noreturn {
    if (!runtimeRegistrySelfTest()) {
        _ = sendParentReliable('F', id);
        syscall.exit(42);
    }
    if (build_options.service_test) {
        if (packageStoreSelfTest()) |passed| {
            if (!passed) {
                _ = sendParentReliable('F', id);
                syscall.exit(58);
            }
        } else {
            _ = syscall.write("NEBULA-PKG: persistent package store SKIP\n") catch {};
        }
    }
    if (appExecutionSelfTest()) |passed| {
        if (!passed) {
            _ = sendParentReliable('F', id);
            syscall.exit(49);
        }
        _ = syscall.write("NEBULA-APP: file-backed executable launch PASS\n") catch {};
    }
    if (!sendParentReliable('M', id) or !sendParentReliable('R', id)) syscall.exit(50);
    runWorkerLoop(id, null);
}

fn sendTcpFrame(frame: []const u8) bool {
    return (syscall.networkSend(frame) catch return false) == frame.len;
}

/// Pass only validated IPv4/TCP frames into the session engine. Other network
/// traffic remains available to the existing ARP and UDP paths.
fn ingestTcpFrame(manager: *tcp_sessions.Manager, bytes: []const u8, now: u64) void {
    const frame = ethernet.parse(bytes) catch return;
    if (frame.ether_type != 0x0800) return;
    const packet = ipv4.parse(frame.payload) catch return;
    if (packet.protocol != 6) return;
    const response = manager.ingest(bytes, &network_frame_buffer, now) catch return;
    if (response) |outbound| _ = sendTcpFrame(outbound);
}

/// QEMU qualification opens a real TCP active-open toward a deliberately
/// unused gateway port and requires the peer's RST to traverse RX, IPv4/TCP
/// validation and generation-safe session retirement.
fn networkTcpPacketPathSelfTest() bool {
    network_tcp_manager = .{};
    const initial_resets = network_tcp_manager.reset_count;
    const initial_timeouts = network_tcp_manager.timeout_count;
    const opened = network_tcp_manager.connect(
        .{ .octets = network_config.mac },
        network_gateway_mac,
        network_config.address,
        network_config.gateway,
        49152,
        65000,
        0x4e454255,
        syscall.ticks(),
        &network_frame_buffer,
    ) catch return false;
    if (!sendTcpFrame(opened.frame)) {
        _ = network_tcp_manager.release(opened.handle) catch {};
        return false;
    }

    var attempts: usize = 0;
    while (attempts < 400) : (attempts += 1) {
        if (network_tcp_manager.reset_count != initial_resets) return true;
        if (network_tcp_manager.timeout_count != initial_timeouts) return false;
        const now = syscall.ticks();
        const received = syscall.networkReceive(&network_received_frame) catch return false;
        if (received) |length| ingestTcpFrame(&network_tcp_manager, network_received_frame[0..length], now);
        if (network_tcp_manager.pollTimeouts(now, &network_frame_buffer) catch null) |retry| {
            if (!sendTcpFrame(retry)) return false;
        }
        syscall.sleep(1);
    }
    _ = network_tcp_manager.release(opened.handle) catch {};
    return false;
}

fn runNetworkWorkerLoop(id: u8) noreturn {
    var last_heartbeat = syscall.ticks();
    while (true) {
        var command = abi.IpcMessage{ .len = 0, .bytes = [_]u8{0} ** 64 };
        if (syscall.receiveNonblocking(&command) catch null) |length| {
            if (length == 2 and command.len == 2 and command.bytes[1] == id) {
                switch (command.bytes[0]) {
                    'X' => {
                        if (!sendParentReliable('T', id)) syscall.exit(47);
                        syscall.exit(0);
                    },
                    'C' => {
                        _ = sendParentReliable('F', id);
                        syscall.exit(41);
                    },
                    'H' => while (true) syscall.sleep(1),
                    else => {},
                }
            }
        }

        const now = syscall.ticks();
        if (now -| last_heartbeat >= heartbeat_interval) {
            if (!sendParentReliable('H', id)) syscall.exit(46);
            last_heartbeat = now;
        }
        serviceDhcpLease(now);
        const received = syscall.networkReceive(&network_received_frame) catch syscall.exit(55);
        if (received) |length| {
            ingestDhcpReply(network_received_frame[0..length], now);
            if (!network_lease_expired) ingestTcpFrame(&network_tcp_manager, network_received_frame[0..length], now);
        }
        if (!network_lease_expired) {
            if (network_tcp_manager.pollTimeouts(now, &network_frame_buffer) catch null) |retry| {
                if (!sendTcpFrame(retry)) syscall.exit(56);
            }
        }
        syscall.sleep(1);
    }
}

fn runNetworkWorker(id: u8) noreturn {
    if (!networkServiceProbe()) {
        _ = sendParentReliable('F', id);
        syscall.exit(43);
    }
    if (build_options.service_test) {
        if (network_lease_manager == null) {
            _ = sendParentReliable('F', id);
            syscall.exit(57);
        }
        _ = syscall.write("NEBULA-NET: DHCP lease manager PASS\\n") catch {};
        if (!networkTcpPacketPathSelfTest()) {
            _ = sendParentReliable('F', id);
            syscall.exit(54);
        }
        _ = syscall.write("NEBULA-NET: live TCP RST handling PASS\n") catch {};
    }
    if (!sendParentReliable('N', id) or !sendParentReliable('R', id)) syscall.exit(51);
    runNetworkWorkerLoop(id);
}

fn runInputWorker(id: u8) noreturn {
    if (!initializeInputService(&input_service_state)) {
        _ = sendParentReliable('F', id);
        syscall.exit(44);
    }
    if (!sendParentReliable('I', id) or !sendParentReliable('R', id)) syscall.exit(52);
    runWorkerLoop(id, &input_service_state);
}

fn runUiWorker(id: u8) noreturn {
    renderSystemUi(false, 0);
    syscall.gpuPresent(ui_pixels[0..]) catch {
        _ = sendParentReliable('F', id);
        syscall.exit(45);
    };
    if (!sendParentReliable('D', id) or !sendParentReliable('R', id)) syscall.exit(53);
    runWorkerLoop(id, null);
}

fn runWorkerLoop(id: u8, input: ?*input_service.Service) noreturn {
    var last_heartbeat = syscall.ticks();
    var last_presentation = last_heartbeat;
    var key_seen = false;
    var phase: u32 = 0;
    while (true) {
        var command = abi.IpcMessage{
            .len = 0,
            .bytes = [_]u8{0} ** 64,
        };
        if (syscall.receiveNonblocking(&command) catch null) |length| {
            if (length == 2 and command.len == 2 and command.bytes[1] == id) {
                switch (command.bytes[0]) {
                    'X' => {
                        if (!sendParentReliable('T', id)) syscall.exit(47);
                        syscall.exit(0);
                    },
                    'C' => {
                        _ = sendParent('F', id);
                        syscall.exit(41);
                    },
                    'H' => while (true) syscall.sleep(1),
                    'K' => key_seen = true,
                    else => {},
                }
            }
        }

        const now = syscall.ticks();
        if (now -| last_heartbeat >= heartbeat_interval) {
            if (!sendParentReliable('H', id)) syscall.exit(46);
            last_heartbeat = now;
        }

        if (input) |input_service_ptr| {
            var event: abi.InputEvent = undefined;
            if (syscall.inputEvent(&event)) |available| {
                if (available and event.device_id != 0 and event.event_type == 1) {
                    const payload: input_service.input.Event = .{
                        .device_id = event.device_id,
                        .timestamp = now,
                        .payload = if (event.value == 0)
                            .{ .key_up = .{ .key = event.code } }
                        else
                            .{ .key_down = .{ .key = event.code } },
                    };
                    input_service_ptr.submit(payload) catch syscall.exit(47);
                    if (input_service_ptr.queue.pop()) |delivered| {
                        switch (delivered.payload) {
                            .key_down => |key| if (key.key == 30 and !key_seen) {
                                key_seen = true;
                                _ = sendParent('K', id);
                            },
                            else => {},
                        }
                    }
                }
            } else |_| {
                syscall.exit(48);
            }
        }

        if (id == system_ui_id and now -| last_presentation >= 20) {
            phase +%= 1;
            renderSystemUi(key_seen, phase);
            syscall.gpuPresent(ui_pixels[0..]) catch syscall.exit(49);
            last_presentation = now;
        }
        syscall.sleep(1);
    }
}

pub export fn runtimeServiceEntry(_: usize) noreturn {
    if (!receiveStart(runtime_id)) syscall.exit(31);
    runRuntimeWorker(runtime_id);
}

pub export fn networkServiceEntry(_: usize) noreturn {
    if (!receiveStart(network_id)) syscall.exit(32);
    runNetworkWorker(network_id);
}

pub export fn inputBrokerServiceEntry(_: usize) noreturn {
    if (!receiveStart(input_id)) syscall.exit(33);
    runInputWorker(input_id);
}

pub export fn systemUiServiceEntry(_: usize) noreturn {
    if (!receiveStart(system_ui_id)) syscall.exit(34);
    runUiWorker(system_ui_id);
}

fn stopServices(supervisor: *supervisor_mod.Supervisor, backend: supervisor_mod.Backend, status: *Status) bool {
    // Cancel pending retries; stop and reap every worker that still has a process.
    for (service_manifest.services) |descriptor| {
        const id: supervisor_mod.Id = @intFromEnum(descriptor.id);
        _ = supervisor.pollExit(id, backend) catch {};
        if (supervisor.processId(id) != null) continue;
        const state = supervisor.state(id) orelse return false;
        if (state == .restart_pending or state == .failed) {
            supervisor.cancelPendingRestart(id) catch return false;
        } else if (state != .stopped) {
            return false;
        }
    }

    var index = service_manifest.services.len;
    while (index > 0) {
        index -= 1;
        const id: supervisor_mod.Id = @intCast(index);
        const pid = supervisor.processId(id) orelse continue;
        // A service may have emitted a stop acknowledgement before a restart.
        // Require a fresh acknowledgement for this exact shutdown request.
        status.stopped[index] = false;
        if (!sendMessageReliable(pid, 'X', id)) return false;
        var attempts: usize = 0;
        while (!status.stopped[index] and attempts < 4000) : (attempts += 1) {
            _ = receiveOne(status, false);
            if (!status.stopped[index]) syscall.sleep(1);
        }
        if (!status.stopped[index]) return false;
        const exit_status = supervisor.reap(id, backend) catch return false;
        const final_state = supervisor.state(id) orelse return false;
        if (exit_status != 0 or final_state != .stopped) return false;
    }
    return true;
}

fn runProductionSupervisor(supervisor: *supervisor_mod.Supervisor, backend: supervisor_mod.Backend, status: *Status) noreturn {
    while (true) {
        while (receiveOne(status, false)) {}
        for (service_manifest.services, 0..) |descriptor, index| {
            const id: supervisor_mod.Id = @intCast(index);
            _ = supervisor.pollExit(id, backend) catch {};
            if ((supervisor.state(id) orelse .failed) == .restart_pending) {
                if (!startNextService(supervisor, backend, id, status)) {
                    _ = syscall.write("NEBULA-SERVICE: restart attempt failed\n") catch {};
                }
            }
            if (supervisor.processId(id) != null and
                syscall.ticks() -| status.last_heartbeat[index] > heartbeat_timeout)
            {
                if (supervisor.terminate(id, backend, 137)) |_| {
                    _ = syscall.write("NEBULA-SERVICE: hung worker terminated and reaped\n") catch {};
                    if ((supervisor.state(id) orelse .failed) == .restart_pending) {
                        if (!startNextService(supervisor, backend, id, status)) {
                            _ = syscall.write("NEBULA-SERVICE: watchdog restart failed\n") catch {};
                        }
                    }
                } else |_| {
                    status.last_heartbeat[index] = syscall.ticks();
                    _ = syscall.write("NEBULA-SERVICE: watchdog termination failed\n") catch {};
                }
            }
            _ = descriptor;
        }
        syscall.sleep(1);
    }
}

/// Start the process-isolated service graph. In production the supervisor and
/// daemons remain resident; the CI image uses a bounded exercise and clean shutdown.
// Avoid partial child trees on kernel-only profiles without the full device grant set.
fn requiredServiceDevicesAvailable() bool {
    const block = findDeviceCapability(
        abi.DEVICE_CLASS_BLOCK,
        abi.CAP_RIGHT_READ | abi.CAP_RIGHT_TRANSFER,
    ) != null;
    const network = findDeviceCapability(
        abi.DEVICE_CLASS_NETWORK,
        abi.CAP_RIGHT_READ | abi.CAP_RIGHT_WRITE | abi.CAP_RIGHT_TRANSFER,
    ) != null;
    const input = findDeviceCapability(
        abi.DEVICE_CLASS_INPUT,
        abi.CAP_RIGHT_READ | abi.CAP_RIGHT_TRANSFER,
    ) != null;
    const gpu = findDeviceCapability(
        abi.DEVICE_CLASS_GPU,
        abi.CAP_RIGHT_WRITE | abi.CAP_RIGHT_TRANSFER,
    ) != null;
    return block and network and input and gpu;
}

pub fn run() ?bool {
    if ((syscall.currentPid() & 1) == 0) return null;
    // Kernel-only acceptance profiles intentionally boot without VirtIO devices.
    // Do not partially start services or retain children when the required device
    // capabilities are absent; those profiles still exercise the kernel selftests.
    if (!requiredServiceDevicesAvailable()) return null;

    var supervisor = supervisor_mod.Supervisor{};
    if (!registerServices(&supervisor)) return false;
    var status = Status{};
    const backend = backend_mod.kernelBackend();
    if (!startAllServices(&supervisor, backend, &status)) {
        _ = stopServices(&supervisor, backend, &status);
        return false;
    }

    if (build_options.service_test) {
        // The test path performs the crash/restart exercise after all daemons
        // have entered their steady-state loops.
        // startAllServices above already started the runtime; qualification needs
        // to drive the deliberate crash and the bounded shutdown sequence itself.
        return runQualificationAfterStart(&supervisor, backend, &status);
    }
    runProductionSupervisor(&supervisor, backend, &status);
}

fn failQualification(reason: []const u8) bool {
    _ = syscall.write(reason) catch {};
    return false;
}

fn runQualificationAfterStart(
    supervisor: *supervisor_mod.Supervisor,
    backend: supervisor_mod.Backend,
    status: *Status,
) bool {
    status.crash_notice_seen = false;
    const runtime_pid = supervisor.processId(runtime_id) orelse
        return failQualification("NEBULA-SERVICE: runtime worker missing before crash test\n");
    if (!sendMessage(runtime_pid, 'C', runtime_id)) {
        return failQualification("NEBULA-SERVICE: runtime crash command send failed\n");
    }
    var crash_wait: usize = 0;
    while (!status.crash_notice_seen and crash_wait < 2000) : (crash_wait += 1) {
        // IPC receive can legitimately return no message before the child has
        // been scheduled on ARMv7-A. Poll and yield rather than treating that
        // transient empty queue as a failed crash-notification test.
        _ = receiveOne(status, false);
        if (!status.crash_notice_seen) syscall.sleep(1);
    }
    if (!status.crash_notice_seen) {
        return failQualification("NEBULA-SERVICE: runtime crash notice missing\n");
    }

    var reaped = false;
    var exit_wait: usize = 0;
    while (!reaped and exit_wait < 2000) : (exit_wait += 1) {
        const result = supervisor.pollExit(runtime_id, backend) catch null;
        const current_state = supervisor.state(runtime_id) orelse .failed;
        reaped = result != null or current_state == .restart_pending;
        if (!reaped) syscall.sleep(1);
    }
    if (!reaped or (supervisor.state(runtime_id) orelse return false) != .restart_pending) {
        return failQualification("NEBULA-SERVICE: runtime child was not reaped for restart\n");
    }
    if (!startNextService(supervisor, backend, runtime_id, status)) {
        return failQualification("NEBULA-SERVICE: runtime restart failed\n");
    }

    const network_pid = supervisor.processId(network_id) orelse
        return failQualification("NEBULA-SERVICE: network worker missing before watchdog test\n");
    if (!sendMessage(network_pid, 'H', network_id)) {
        return failQualification("NEBULA-SERVICE: network hang command send failed\n");
    }
    const start_tick = syscall.ticks();
    while (syscall.ticks() -| start_tick < service_test_ticks) {
        while (receiveOne(status, false)) {}
        for (service_manifest.services, 0..) |descriptor, index| {
            const id: supervisor_mod.Id = @intCast(index);
            _ = supervisor.pollExit(id, backend) catch {};
            if (supervisor.state(id) == .restart_pending) {
                _ = startNextService(supervisor, backend, id, status);
            }
            if (supervisor.processId(id) != null and
                syscall.ticks() -| status.last_heartbeat[index] > heartbeat_timeout)
            {
                if (supervisor.terminate(id, backend, 137)) |_| {
                    status.watchdog_recovered = true;
                    if ((supervisor.state(id) orelse .failed) == .restart_pending) {
                        _ = startNextService(supervisor, backend, id, status);
                    }
                } else |_| {
                    status.last_heartbeat[index] = syscall.ticks();
                }
            }
            _ = descriptor;
        }
        syscall.sleep(1);
    }

    var heartbeats_ok = true;
    for (status.heartbeats) |count| {
        if (count < 3) heartbeats_ok = false;
    }
    const runtime_running = (supervisor.state(runtime_id) orelse .failed) == .running;
    const passed = status.runtime_manifest_ok and status.network_capability_ok and
        status.input_capability_ok and status.display_capability_ok and
        status.key_event_seen and status.watchdog_recovered and
        status.input_heartbeats_after_key > 0 and heartbeats_ok and runtime_running;
    const stopped = stopServices(supervisor, backend, status);
    if (!passed or !stopped) {
        const checks = [_]struct {
            ok: bool,
            message: []const u8,
        }{
            .{ .ok = status.runtime_manifest_ok, .message = "NEBULA-SERVICE: runtime manifest missing\n" },
            .{ .ok = status.network_capability_ok, .message = "NEBULA-SERVICE: network capability missing\n" },
            .{ .ok = status.input_capability_ok, .message = "NEBULA-SERVICE: input capability missing\n" },
            .{ .ok = status.display_capability_ok, .message = "NEBULA-SERVICE: display capability missing\n" },
            .{ .ok = status.key_event_seen, .message = "NEBULA-SERVICE: KEY_A event missing\n" },
            .{ .ok = status.watchdog_recovered, .message = "NEBULA-SERVICE: watchdog recovery missing\n" },
            .{ .ok = status.input_heartbeats_after_key > 0, .message = "NEBULA-SERVICE: input heartbeat after KEY_A missing\n" },
            .{ .ok = heartbeats_ok, .message = "NEBULA-SERVICE: heartbeat minimum missing\n" },
            .{ .ok = runtime_running, .message = "NEBULA-SERVICE: runtime restart missing\n" },
            .{ .ok = stopped, .message = "NEBULA-SERVICE: graceful shutdown failed\n" },
        };
        for (checks) |check| {
            if (!check.ok) {
                _ = syscall.write(check.message) catch {};
            }
        }
        return false;
    }

    _ = syscall.write("NEBULA-SERVICE: manifest and capability delegation PASS\n") catch {};
    _ = syscall.write("NEBULA-SERVICE: persistent heartbeat PASS\n") catch {};
    _ = syscall.write("NEBULA-SERVICE: crash restart PASS\n") catch {};
    _ = syscall.write("NEBULA-SERVICE: hung worker watchdog restart PASS\n") catch {};
    _ = syscall.write("NEBULA-SERVICE: input broker healthy after recovery PASS\n") catch {};
    _ = syscall.write("NEBULA-SERVICE: graceful shutdown PASS\n") catch {};
    _ = syscall.write("NEBULA-INPUT: KEY_A delivered by input broker PASS\n") catch {};
    _ = syscall.write("NEBULA-UI: persistent VirtIO-GPU scanout PASS\n") catch {};
    return true;
}
