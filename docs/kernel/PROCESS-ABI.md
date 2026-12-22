# Process ABI

**ABI status: existing ABI v1 remains unchanged; R6 process extensions are not yet published.**

Existing syscall numbers are defined in src/kernel.rs and mirrored in zig/user/abi.zig:

| Number | Operation | Current contract |
|---:|---|---|
| 0 | ABI version | Returns v1 |
| 3 | Exit | Terminates the calling user task |
| 6 | Spawn | Starts an entry in the embedded user-text region |
| 7 | Wait | Polls a direct child by PID |
| 10 | Get PID | Returns the caller's PID |

SYS_SPAWN does not yet accept a user-supplied ELF buffer. The current spawn_user interface accepts an entry address inside the linked user-text region; spawn_user_elf is a kernel-side facility used for the embedded image.

## R6 kernel-core process registry
src/process.rs adds a bounded process table with generation-tagged identities. PIDs are not scheduler slot numbers. The table enforces valid state transitions, direct-child wait/reap, stale-ID rejection and bounded resource accounting.

The registry is wired into kernel-side user-process creation, scheduler lifecycle synchronization, parent wait/reap and resource cleanup. It is not exposed as a new syscall ABI. Do not consume its internal representation as a stable userspace ABI. Any published extension must be versioned, mirrored in Zig and tested for layout and error compatibility on both supported ABIs.
