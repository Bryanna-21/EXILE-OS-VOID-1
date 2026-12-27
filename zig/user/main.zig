const syscall = @import("syscall.zig");
const abi = @import("abi.zig");

fn fileTestFailure(stage: []const u8) bool {
    _ = syscall.write("NEBULA-INIT: file test failed at ") catch {};
    _ = syscall.write(stage) catch {};
    _ = syscall.write("\\n") catch {};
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
        _ = syscall.write("NEBULA-INIT: file persistence PASS\\n") catch {};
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
    var device_seen = false;
    while (true) {
        var listed: abi.CapabilityInfo = undefined;
        const next = syscall.capabilityNext(cursor, &listed) catch return false;
        const next_cursor = next orelse break;
        if (next_cursor <= cursor or next_cursor > 64) return false;
        cursor = next_cursor;

        var inspected: abi.CapabilityInfo = undefined;
        syscall.capabilityInfo(listed.handle, &inspected) catch return false;
        if (inspected.handle != listed.handle
            or inspected.rights != listed.rights
            or inspected.object_type != listed.object_type)
        {
            return false;
        }
        if (listed.object_type == abi.CAP_OBJECT_DEVICE) {
            const required = abi.CAP_RIGHT_READ | abi.CAP_RIGHT_WRITE;
            if ((listed.rights & required) != required) return false;
            device_seen = true;
        }
    }
    return device_seen;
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

    // A blank disk is left untouched. CI supplies formatted images for the
    // first-write and subsequent-reboot persistence acceptance tests.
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
    if (capabilitySelfTest()) {
        _ = syscall.write("NEBULA-INIT: capability API PASS\\n") catch {};
    } else {
        _ = syscall.write("NEBULA-INIT: capability API FAIL\\n") catch {};
    }
    syscall.exit(0);
}
