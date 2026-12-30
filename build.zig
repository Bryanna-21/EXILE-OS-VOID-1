const std = @import("std");

pub fn build(b: *std.Build) void {
    const arch_name = b.option([]const u8, "arch", "Legacy Zig bring-up target: aarch64 or x86_64") orelse "aarch64";
    const optimize = b.standardOptimizeOption(.{});
    const arch: std.Target.Cpu.Arch = if (std.mem.eql(u8, arch_name, "aarch64")) .aarch64 else if (std.mem.eql(u8, arch_name, "x86_64")) .x86_64 else @panic("unsupported -Darch; choose aarch64 or x86_64");
    const target = b.resolveTargetQuery(.{ .cpu_arch = arch, .os_tag = .freestanding, .abi = .none });
    const kernel = b.addExecutable(.{ .name = "nebula-kernel", .root_source_file = b.path("zig/kernel/entry.zig"), .target = target, .optimize = optimize, .linkage = .static });
    kernel.root_module.strip = false;
    b.installArtifact(kernel);
    const kernel_step = b.step("kernel", "Build the legacy Zig bring-up ELF (not the Rust kernel)");
    kernel_step.dependOn(&b.addInstallArtifact(kernel, .{}).step);

    const test_module = b.addTest(.{ .root_source_file = b.path("zig/host_tests.zig"), .target = b.graph.host, .optimize = .Debug });
    const run_tests = b.addRunArtifact(test_module);
    b.step("test", "Run legacy Zig host-side tests").dependOn(&run_tests.step);

    const user_arch_name = b.option([]const u8, "user-arch", "Userspace target: aarch64 or armv7") orelse "aarch64";
    const user_target = if (std.mem.eql(u8, user_arch_name, "aarch64"))
        b.resolveTargetQuery(.{ .cpu_arch = .aarch64, .os_tag = .freestanding, .abi = .none })
    else if (std.mem.eql(u8, user_arch_name, "armv7"))
        b.resolveTargetQuery(.{ .cpu_arch = .arm, .cpu_model = .{ .explicit = &std.Target.arm.cpu.cortex_a7 }, .os_tag = .freestanding, .abi = .eabi })
    else
        @panic("unsupported -Duser-arch; choose aarch64 or armv7");
    const service_test = b.option(bool, "service-test", "Build a finite QEMU service-supervision qualification image") orelse false;
    const user_options = b.addOptions();
    user_options.addOption(bool, "service_test", service_test);
    const userspace = b.addExecutable(.{ .name = "nebula-init-u1", .root_source_file = b.path("zig/user/main.zig"), .target = user_target, .optimize = optimize, .linkage = .static });
    userspace.root_module.addOptions("build_options", user_options);

    // Share the existing graphics primitives with the freestanding userspace image.
    const graphics_surface_module = b.createModule(.{ .root_source_file = b.path("zig/graphics/surface.zig"), .target = user_target, .optimize = optimize });
    const graphics_display_module = b.createModule(.{ .root_source_file = b.path("zig/graphics/display.zig"), .target = user_target, .optimize = optimize });
    graphics_display_module.addImport("surface.zig", graphics_surface_module);
    const graphics_window_module = b.createModule(.{ .root_source_file = b.path("zig/graphics/window.zig"), .target = user_target, .optimize = optimize });
    graphics_window_module.addImport("surface.zig", graphics_surface_module);
    const graphics_compositor_module = b.createModule(.{ .root_source_file = b.path("zig/graphics/compositor.zig"), .target = user_target, .optimize = optimize });
    graphics_compositor_module.addImport("surface.zig", graphics_surface_module);
    graphics_compositor_module.addImport("display.zig", graphics_display_module);
    graphics_compositor_module.addImport("window.zig", graphics_window_module);
    const user_abi_module = b.createModule(.{ .root_source_file = b.path("zig/user/abi.zig"), .target = user_target, .optimize = optimize });
    const user_syscall_module = b.createModule(.{ .root_source_file = b.path("zig/user/syscall.zig"), .target = user_target, .optimize = optimize });
    user_syscall_module.addImport("abi.zig", user_abi_module);
    // Route every userspace import through the same ABI/syscall modules.
    userspace.root_module.addImport("abi.zig", user_abi_module);
    userspace.root_module.addImport("syscall.zig", user_syscall_module);
    const graphics_kernel_display_module = b.createModule(.{ .root_source_file = b.path("zig/graphics/kernel_display.zig"), .target = user_target, .optimize = optimize });
    graphics_kernel_display_module.addImport("surface.zig", graphics_surface_module);
    graphics_kernel_display_module.addImport("display.zig", graphics_display_module);
    graphics_kernel_display_module.addImport("user_syscall", user_syscall_module);
    userspace.root_module.addImport("graphics_surface", graphics_surface_module);
    userspace.root_module.addImport("graphics_compositor", graphics_compositor_module);
    userspace.root_module.addImport("graphics_kernel_display", graphics_kernel_display_module);
    const network_types_module = b.createModule(.{
        .root_source_file = b.path("zig/network/types.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    const dhcp_module = b.createModule(.{
        .root_source_file = b.path("zig/network/dhcp.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    userspace.root_module.addImport("dhcp", dhcp_module);
    const udp_module = b.createModule(.{ .root_source_file = b.path("zig/network/udp.zig"), .target = user_target, .optimize = optimize });
    const network_service_module = b.createModule(.{
        .root_source_file = b.path("zig/network/service.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    userspace.root_module.addImport("network_service", network_service_module);
    network_service_module.addImport("types", network_types_module);
    network_service_module.addImport("udp", udp_module);
    const ethernet_module = b.createModule(.{
        .root_source_file = b.path("zig/network/ethernet.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    ethernet_module.addImport("types", network_types_module);
    const arp_module = b.createModule(.{
        .root_source_file = b.path("zig/network/arp.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    arp_module.addImport("types", network_types_module);
    userspace.root_module.addImport("arp", arp_module);
    userspace.root_module.addImport("ethernet", ethernet_module);
    userspace.root_module.addImport("network_types", network_types_module);
    const checksum_module = b.createModule(.{
        .root_source_file = b.path("zig/network/checksum.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    const ipv4_module = b.createModule(.{ .root_source_file = b.path("zig/network/ipv4.zig"), .target = user_target, .optimize = optimize });
    ipv4_module.addImport("checksum.zig", checksum_module);
    const tcp_module = b.createModule(.{
        .root_source_file = b.path("zig/network/tcp.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    tcp_module.addImport("checksum.zig", checksum_module);
    const tcp_transport_module = b.createModule(.{
        .root_source_file = b.path("zig/network/transport.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    tcp_transport_module.addImport("types", network_types_module);
    tcp_transport_module.addImport("ethernet.zig", ethernet_module);
    tcp_transport_module.addImport("ipv4.zig", ipv4_module);
    tcp_transport_module.addImport("tcp.zig", tcp_module);
    const tcp_session_module = b.createModule(.{
        .root_source_file = b.path("zig/network/tcp_service.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    tcp_session_module.addImport("types", network_types_module);
    tcp_session_module.addImport("tcp.zig", tcp_module);
    tcp_session_module.addImport("transport.zig", tcp_transport_module);
    userspace.root_module.addImport("tcp_service", tcp_session_module);
    const dns_module = b.createModule(.{ .root_source_file = b.path("zig/network/dns.zig"), .target = user_target, .optimize = optimize });
    userspace.root_module.addImport("ipv4", ipv4_module);
    userspace.root_module.addImport("udp", udp_module);
    userspace.root_module.addImport("dns", dns_module);
    const input_service_module = b.createModule(.{
        .root_source_file = b.path("zig/input_service.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    // The input service and compositor intentionally share the same surface/window types.
    input_service_module.addImport("../graphics/window.zig", graphics_window_module);
    input_service_module.addImport("../graphics/surface.zig", graphics_surface_module);
    userspace.root_module.addImport("input_service", input_service_module);

    // Share one manifest module between the registry, lifecycle manager and
    // kernel process backend; duplicate module roots would create incompatible
    // Manifest types in the freestanding userspace build.
    const runtime_manifest_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/manifest.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    const app_registry_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/registry.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    app_registry_module.addImport("manifest.zig", runtime_manifest_module);
    const runtime_lifecycle_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/lifecycle.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    runtime_lifecycle_module.addImport("manifest.zig", runtime_manifest_module);

    const runtime_package_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/package.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    runtime_package_module.addImport("manifest.zig", runtime_manifest_module);
    const runtime_installer_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/installer.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    runtime_installer_module.addImport("manifest.zig", runtime_manifest_module);
    runtime_installer_module.addImport("package.zig", runtime_package_module);
    const runtime_persistent_store_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/persistent_store.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    runtime_persistent_store_module.addImport("manifest.zig", runtime_manifest_module);
    runtime_persistent_store_module.addImport("installer.zig", runtime_installer_module);
    const runtime_trust_store_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/trust_store.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    runtime_trust_store_module.addImport("persistent_store.zig", runtime_persistent_store_module);
    runtime_trust_store_module.addImport("package.zig", runtime_package_module);
    runtime_trust_store_module.addImport("installer.zig", runtime_installer_module);
    const runtime_package_manager_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/package_manager.zig"),
        .target = user_target,
        .optimize = optimize,
    });
    runtime_package_manager_module.addImport("persistent_store.zig", runtime_persistent_store_module);
    runtime_package_manager_module.addImport("trust_store.zig", runtime_trust_store_module);
    runtime_package_manager_module.addImport("package.zig", runtime_package_module);
    runtime_package_manager_module.addImport("installer.zig", runtime_installer_module);
    userspace.root_module.addImport("package_manager", runtime_package_manager_module);
    userspace.root_module.addImport("runtime_manifest", runtime_manifest_module);
    userspace.root_module.addImport("app_registry", app_registry_module);
    userspace.root_module.addImport("runtime_lifecycle", runtime_lifecycle_module);
    userspace.root_module.addImport("persistent_store", runtime_persistent_store_module);
    userspace.root_module.addImport("trust_store", runtime_trust_store_module);

    userspace.entry = .{ .symbol_name = "_start" };
    userspace.setLinkerScript(b.path(if (std.mem.eql(u8, user_arch_name, "aarch64")) "linker-user-a64.ld" else "linker-user-a32.ld"));
    // Embedded init images must stay within the kernel's fixed first-2-MiB boot window.
    // The ELF loader consumes program headers, not DWARF; omit debug sections from the image.
    userspace.root_module.strip = true;
    b.step("userspace", "Build the freestanding Zig U1 userspace ELF").dependOn(&b.addInstallArtifact(userspace, .{}).step);

    const host_runtime_manifest_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/manifest.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    const host_runtime_lifecycle_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/lifecycle.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    host_runtime_lifecycle_module.addImport("manifest.zig", host_runtime_manifest_module);
    const user_tests = b.addTest(.{ .root_source_file = b.path("zig/user/tests.zig"), .target = b.graph.host, .optimize = .Debug });
    user_tests.root_module.addImport("runtime_manifest", host_runtime_manifest_module);
    user_tests.root_module.addImport("runtime_lifecycle", host_runtime_lifecycle_module);
    const run_user_tests = b.addRunArtifact(user_tests);
    b.step("user-tests", "Run Zig userspace ABI and runtime tests").dependOn(&run_user_tests.step);
    const storage_tests = b.addTest(.{ .root_source_file = b.path("zig/storage/tests.zig"), .target = b.graph.host, .optimize = .Debug });
    const run_storage_tests = b.addRunArtifact(storage_tests);
    b.step("storage-tests", "Run host-side storage/VFS/configuration tests").dependOn(&run_storage_tests.step);
    const platform_tests = b.addTest(.{ .root_source_file = b.path("zig/platform_tests.zig"), .target = b.graph.host, .optimize = .Debug });
    const run_platform_tests = b.addRunArtifact(platform_tests);
    b.step("platform-tests", "Run U4-U6 hardware, graphics, display and input host tests").dependOn(&run_platform_tests.step);
    // U7-U10 subsystems are host-tested independently of unavailable kernel backends.
    const network_types_host_module = b.createModule(.{
        .root_source_file = b.path("zig/network/types.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    const network_tests = b.addTest(.{ .root_source_file = b.path("zig/network/tests.zig"), .target = b.graph.host, .optimize = .Debug });
    network_tests.root_module.addImport("types", network_types_host_module);
    const dhcp_host_module = b.createModule(.{
        .root_source_file = b.path("zig/network/dhcp.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    network_tests.root_module.addImport("dhcp", dhcp_host_module);
    const udp_host_module = b.createModule(.{
        .root_source_file = b.path("zig/network/udp.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    network_tests.root_module.addImport("udp", udp_host_module);
    const run_network_tests = b.addRunArtifact(network_tests);
    b.step("network-tests", "Run U7 network protocol and service host tests").dependOn(&run_network_tests.step);
    const runtime_tests = b.addTest(.{ .root_source_file = b.path("zig/runtime/tests.zig"), .target = b.graph.host, .optimize = .Debug });
    runtime_tests.root_module.addImport("manifest.zig", host_runtime_manifest_module);
    const host_runtime_package_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/package.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    host_runtime_package_module.addImport("manifest.zig", host_runtime_manifest_module);
    const host_runtime_installer_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/installer.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    host_runtime_installer_module.addImport("manifest.zig", host_runtime_manifest_module);
    host_runtime_installer_module.addImport("package.zig", host_runtime_package_module);
    const host_persistent_store_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/persistent_store.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    host_persistent_store_module.addImport("manifest.zig", host_runtime_manifest_module);
    host_persistent_store_module.addImport("installer.zig", host_runtime_installer_module);
    const host_trust_store_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/trust_store.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    host_trust_store_module.addImport("persistent_store.zig", host_persistent_store_module);
    host_trust_store_module.addImport("package.zig", host_runtime_package_module);
    host_trust_store_module.addImport("installer.zig", host_runtime_installer_module);
    const host_package_manager_module = b.createModule(.{
        .root_source_file = b.path("zig/runtime/package_manager.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    host_package_manager_module.addImport("persistent_store.zig", host_persistent_store_module);
    host_package_manager_module.addImport("trust_store.zig", host_trust_store_module);
    host_package_manager_module.addImport("package.zig", host_runtime_package_module);
    host_package_manager_module.addImport("installer.zig", host_runtime_installer_module);
    runtime_tests.root_module.addImport("persistent_store.zig", host_persistent_store_module);
    runtime_tests.root_module.addImport("trust_store.zig", host_trust_store_module);
    runtime_tests.root_module.addImport("package_manager.zig", host_package_manager_module);
    const run_runtime_tests = b.addRunArtifact(runtime_tests);
    b.step("runtime-tests", "Run U8 application metadata, package and lifecycle tests").dependOn(&run_runtime_tests.step);
    const app_tests = b.addTest(.{ .root_source_file = b.path("zig/apps_tests.zig"), .target = b.graph.host, .optimize = .Debug });
    app_tests.root_module.addImport("types", network_types_host_module);
    const run_app_tests = b.addRunArtifact(app_tests);
    b.step("app-tests", "Run U9 system application service tests").dependOn(&run_app_tests.step);
    const integration_tests = b.addTest(.{ .root_source_file = b.path("zig/integration/tests.zig"), .target = b.graph.host, .optimize = .Debug });
    const run_integration_tests = b.addRunArtifact(integration_tests);
    b.step("integration-tests", "Run U10 boot dependency-plan tests").dependOn(&run_integration_tests.step);
}
