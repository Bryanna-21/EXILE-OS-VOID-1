const syscall = @import("syscall.zig");
const abi = @import("abi.zig");

fn fileTestFailure(stage: []const u8) bool {
    _ = syscall.write("NEBULA-INIT: file test failed at ") catch {};
    _ = syscall.write(stage) catch {};
    _ = syscall.write("\\n") catch {};
    return false;
}

fn fileSyscallSelfTest() bool {
    const fd = syscall.open("/k6test", abi.O_CREAT | abi.O_TRUNC | abi.O_RDWR) catch return fileTestFailure("open-create");
    const payload = "Nebula K6.4 file syscall roundtrip";
    const written = syscall.writeFile(fd, payload) catch return fileTestFailure("write");
    if (written != payload.len) return fileTestFailure("write-count");
    const offset = syscall.seek(fd, 0) catch return fileTestFailure("seek");
    if (offset != 0) return fileTestFailure("seek-result");

    var output: [payload.len]u8 = undefined;
    const count = syscall.read(fd, &output) catch return fileTestFailure("read");
    if (count != payload.len) return fileTestFailure("read-count");
    for (payload, 0..) |byte, index| {
        if (output[index] != byte) return fileTestFailure("read-content");
    }
    syscall.close(fd) catch return fileTestFailure("close-file");

    const directory = syscall.open("/", abi.O_RDONLY) catch return fileTestFailure("open-root");
    var entry: abi.DirectoryEntry = undefined;
    var found = false;
    while (true) {
        const has_entry = syscall.readDir(directory, &entry) catch return fileTestFailure("read-dir");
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
    syscall.close(directory) catch return fileTestFailure("close-directory");
    if (!found) return fileTestFailure("directory-entry-not-found");
    return true;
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
