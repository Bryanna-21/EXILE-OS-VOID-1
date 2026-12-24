const syscall = @import("syscall.zig");
const abi = @import("abi.zig");

fn fileSyscallSelfTest() bool {
    const fd = syscall.open("/k6test", abi.O_CREAT | abi.O_TRUNC | abi.O_RDWR) catch return false;
    const payload = "Nebula K6.4 file syscall roundtrip";
    const written = syscall.writeFile(fd, payload) catch return false;
    if (written != payload.len) return false;
    const offset = syscall.seek(fd, 0) catch return false;
    if (offset != 0) return false;

    var output: [payload.len]u8 = undefined;
    const count = syscall.read(fd, &output) catch return false;
    if (count != payload.len) return false;
    for (payload, 0..) |byte, index| {
        if (output[index] != byte) return false;
    }
    syscall.close(fd) catch return false;

    const directory = syscall.open("/", abi.O_RDONLY) catch return false;
    var entry: abi.DirectoryEntry = undefined;
    var found = false;
    while (true) {
        const has_entry = syscall.readDir(directory, &entry) catch return false;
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
    syscall.close(directory) catch return false;
    return found;
}

/// U2 bootstrap entry point. The Rust kernel validates, maps and executes this ELF in EL0/PL0.
pub export fn _start() noreturn {
    _ = syscall.write("NEBULA-INIT: Zig userspace entered\\n") catch {};

    // Exercise the block boundary without assuming a marker or modifying the disk.
    var sector: [512]u8 = undefined;
    if (syscall.readBlockSector(0, &sector)) |_| {
        _ = syscall.write("NEBULA-INIT: validated block read\\n") catch {};
    } else |_| {
        _ = syscall.write("NEBULA-INIT: block read unavailable\\n") catch {};
    }

    // The normal blank-disk boot leaves storage untouched. CI's filesystem test
    // supplies a separately preformatted image and requires this full round trip.
    const root = syscall.open("/", abi.O_RDONLY) catch {
        _ = syscall.write("NEBULA-INIT: filesystem unavailable\\n") catch {};
        syscall.exit(0);
    };
    syscall.close(root) catch {};
    if (fileSyscallSelfTest()) {
        _ = syscall.write("NEBULA-INIT: file syscalls PASS\\n") catch {};
    } else {
        _ = syscall.write("NEBULA-INIT: file syscalls FAIL\\n") catch {};
    }
    syscall.exit(0);
}
