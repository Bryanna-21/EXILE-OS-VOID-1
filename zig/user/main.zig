const syscall = @import("syscall.zig");

/// U2 bootstrap entry point. The Rust kernel validates, maps and executes this ELF in EL0/PL0.
pub export fn _start() noreturn {
    _ = syscall.write("NEBULA-INIT: Zig userspace entered\\n") catch {};

    // Exercise the real user-to-kernel storage boundary against the QEMU virt block device.
    var sector: [512]u8 = undefined;
    if (syscall.readBlockSector(0, &sector)) |_| {
        const marker = "NEBULA-VIRTIO-BLOCK-OK";
        var matched = true;
        for (marker, 0..) |byte, index| {
            if (sector[index] != byte) matched = false;
        }
        if (matched) {
            _ = syscall.write("NEBULA-INIT: validated block read\\n") catch {};
        } else {
            _ = syscall.write("NEBULA-INIT: block content marker mismatch\\n") catch {};
        }
    } else |_| {
        _ = syscall.write("NEBULA-INIT: block read unavailable\\n") catch {};
    }
    syscall.exit(0);
}
