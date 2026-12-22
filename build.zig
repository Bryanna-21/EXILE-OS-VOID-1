const std = @import("std");

pub fn build(b: *std.Build) void {
    // The pre-existing Zig bring-up target is kept intact and is not the Rust kernel.
    const arch_name = b.option([]const u8, "arch", "Legacy Zig bring-up target: aarch64 or x86_64") orelse "aarch64";
    const optimize = b.standardOptimizeOption(.{});

    const arch: std.Target.Cpu.Arch = if (std.mem.eql(u8, arch_name, "aarch64"))
        .aarch64
    else if (std.mem.eql(u8, arch_name, "x86_64"))
        .x86_64
    else
        @panic("unsupported -Darch for legacy bring-up target; choose aarch64 or x86_64");

    const target = b.resolveTargetQuery(.{
        .cpu_arch = arch,
        .os_tag = .freestanding,
        .abi = .none,
    });

    const kernel = b.addExecutable(.{
        .name = "nebula-kernel",
        .root_source_file = b.path("zig/kernel/entry.zig"),
        .target = target,
        .optimize = optimize,
        .linkage = .static,
    });
    kernel.root_module.strip = false;
    b.installArtifact(kernel);

    const kernel_step = b.step("kernel", "Build the legacy Zig bring-up ELF (not the Rust kernel)");
    kernel_step.dependOn(&b.addInstallArtifact(kernel, .{}).step);

    const test_module = b.addTest(.{
        .root_source_file = b.path("zig/host_tests.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    const run_tests = b.addRunArtifact(test_module);
    const test_step = b.step("test", "Run legacy Zig host-side tests");
    test_step.dependOn(&run_tests.step);

    const user_arch_name = b.option([]const u8, "user-arch", "Userspace target: aarch64 or armv7") orelse "aarch64";
    const user_target = if (std.mem.eql(u8, user_arch_name, "aarch64"))
        b.resolveTargetQuery(.{
            .cpu_arch = .aarch64,
            .os_tag = .freestanding,
            .abi = .none,
        })
    else if (std.mem.eql(u8, user_arch_name, "armv7"))
        b.resolveTargetQuery(.{
            .cpu_arch = .arm,
            .cpu_model = .{ .explicit = &std.Target.arm.cpu.cortex_a7 },
            .os_tag = .freestanding,
            .abi = .eabi,
        })
    else
        @panic("unsupported -Duser-arch; choose aarch64 or armv7");

    const userspace = b.addExecutable(.{
        .name = "nebula-init-u1",
        .root_source_file = b.path("zig/user/main.zig"),
        .target = user_target,
        .optimize = optimize,
        .linkage = .static,
    });
    userspace.entry = .{ .symbol_name = "_start" };
    userspace.root_module.strip = false;
    const userspace_step = b.step("userspace", "Build the freestanding Zig U1 userspace ELF");
    userspace_step.dependOn(&b.addInstallArtifact(userspace, .{}).step);

    const user_tests = b.addTest(.{
        .root_source_file = b.path("zig/user/tests.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    const run_user_tests = b.addRunArtifact(user_tests);
    const user_test_step = b.step("user-tests", "Run Zig userspace ABI and runtime tests");
    user_test_step.dependOn(&run_user_tests.step);

    const storage_tests = b.addTest(.{
        .root_source_file = b.path("zig/storage/tests.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    const run_storage_tests = b.addRunArtifact(storage_tests);
    const storage_test_step = b.step("storage-tests", "Run host-side storage/VFS/configuration tests");
    storage_test_step.dependOn(&run_storage_tests.step);
}

    const platform_tests = b.addTest(.{
        .root_source_file = b.path("zig/platform/tests.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    const run_platform_tests = b.addRunArtifact(platform_tests);
    const platform_test_step = b.step("platform-tests", "Run U4-U6 hardware, graphics, display and input host tests");
    platform_test_step.dependOn(&run_platform_tests.step);
