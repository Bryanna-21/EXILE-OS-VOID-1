const supervisor = @import("supervisor.zig");

test "service restart soak respects retry budget and clears every child identity" {
    const t = @import("std").testing;
    const Fake = struct {
        next_pid: u64 = 0x100,
        spawn_count: usize = 0,
        exited: bool = false,

        fn spawn(ctx: *anyopaque, entry: usize, _: usize) anyerror!u64 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (entry == 0) return error.InvalidEntry;
            self.next_pid += 1;
            self.spawn_count += 1;
            return self.next_pid;
        }

        fn wait(_: *anyopaque, _: u64) anyerror!u64 {
            return 1;
        }

        fn poll(ctx: *anyopaque, _: u64) anyerror!?u64 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            return if (self.exited) @as(?u64, 1) else null;
        }
    };

    var fake = Fake{};
    const backend = supervisor.Backend{
        .context = &fake,
        .spawn = Fake.spawn,
        .wait = Fake.wait,
        .poll = Fake.poll,
    };
    var manager = supervisor.Supervisor{};
    const service = try manager.register("stress-worker", &.{}, .on_failure, 8, 0x1000, 0x55);

    // One initial launch plus exactly eight permitted retries. The next failure
    // must leave the service failed, with no stale PID retained by the supervisor.
    for (0..9) |attempt| {
        _ = try manager.startNext(backend);
        try t.expect(manager.processId(service) != null);
        fake.exited = true;
        try t.expectEqual(@as(?u64, 1), try manager.pollExit(service, backend));
        fake.exited = false;
        try t.expectEqual(@as(?u64, null), manager.processId(service));
        if (attempt < 8) {
            try t.expectEqual(supervisor.State.restart_pending, manager.state(service).?);
        } else {
            try t.expectEqual(supervisor.State.failed, manager.state(service).?);
        }
    }

    try t.expectEqual(@as(usize, 9), fake.spawn_count);
    try t.expectEqual(@as(?u8, 8), manager.manager.getRestartCount(service));
    try t.expectEqual(@as(?supervisor.Id, null), try manager.startNext(backend));
}
