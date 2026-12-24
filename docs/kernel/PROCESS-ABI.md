# Process ABI

**ABI status: existing ABI v1 remains unchanged; R6 process extensions are not yet published.**

Existing syscall numbers are defined in src/kernel.rs and mirrored in zig/user/abi.zig:

| Number | Operation | Current contract |
|---:|---|---|
| 0 | ABI version | Returns v1 |
| 3 | Exit | Terminates the calling user task |
| 6 | Spawn | Starts an entry in the embedded user-text region |
| 7 | Wait | Blocks until the direct child exits, then returns its encoded outcome |
| 10 | Get PID | Returns the caller's PID |

SYS_SPAWN does not yet accept a user-supplied ELF buffer. The current spawn_user interface accepts an entry address inside the linked user-text region; spawn_user_elf is a kernel-side facility used for the embedded image.

## R6 kernel-core process registry
src/process.rs adds a bounded process table with generation-tagged identities. PIDs are not scheduler slot numbers. The table enforces valid state transitions, direct-child wait/reap, stale-ID rejection and bounded resource accounting.

The registry is wired into kernel-side user-process creation, scheduler lifecycle synchronization, parent wait/reap and resource cleanup. It is not exposed as a new syscall ABI. Do not consume its internal representation as a stable userspace ABI. Any published extension must be versioned, mirrored in Zig and tested for layout and error compatibility on both supported ABIs.


## K4 blocking behavior
SYS_WAIT and SYS_RECV preserve their syscall numbers, argument registers and message-buffer layout. SYS_WAIT now blocks the caller while its direct child is live and resumes transparently when that child exits or faults. SYS_RECV blocks when the destination queue is empty and resumes when a related process sends a message. The Zig syscall wrappers retain optional return types for source compatibility; normal successful blocking calls return a completed child outcome or message length rather than a polling-empty result.


## K5 capability policy
K5 does not change syscall numbers, register assignments or ABI version. The block sector syscalls retain their v1 arguments, but the kernel now authorizes them against process-owned device capabilities before accessing the device. The embedded init process receives the initial VirtIO block read/write grant. Child processes do not inherit device grants implicitly. Process exit and user faults revoke all capabilities owned by that process. These grants remain kernel-managed; no userspace capability-creation or transfer syscall is published by this milestone.
