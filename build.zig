const std = @import("std");

pub fn build(b: *std.Build) void {
    const arch_name = b.option([]const u8, "arch", "Target architecture: aarch64 or x86_64") orelse "aarch64";
    const optimize = b.standardOptimizeOption(.{ .default_optimize_mode = .ReleaseFast });

    const arch = if (std.mem.eql(u8, arch_name, "aarch64"))
        .aarch64
    else if (std.mem.eql(u8, arch_name, "x86_64"))
        .x86_64
    else
        @panic("unsupported -Darch; choose aarch64 or x86_64");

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
        .entry = .{ .symbol_name = "_start" },
    });
    kernel.root_module.strip = false;
    b.installArtifact(kernel);

    const kernel_step = b.step("kernel", "Build the freestanding kernel ELF");
    kernel_step.dependOn(&b.addInstallArtifact(kernel, .{}).step);

    const test_module = b.createModule(.{
        .root_source_file = b.path("zig/host_tests.zig"),
        .target = b.graph.host,
        .optimize = .Debug,
    });
    const tests = b.addTest(.{ .root_module = test_module });
    const run_tests = b.addRunArtifact(tests);
    const test_step = b.step("test", "Run Zig host-side tests");
    test_step.dependOn(&run_tests.step);
}
