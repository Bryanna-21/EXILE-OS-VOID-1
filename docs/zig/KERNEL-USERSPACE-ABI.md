# Kernel / Userspace ABI — version 1

This document records the implemented ABI in `src/kernel.rs` and the AArch64 / ARMv7-A trap frames. It is the only source of truth for currently implemented syscall behavior.

## SVC register convention

| Item | AArch64 | ARMv7-A |
|---|---|---|
| syscall number | x8 | r7 |
| argument 0 | x0 | r0 |
| argument 1 | x1 | r1 |
| return value | x0 (64-bit) | r1:r0 (64-bit EABI result) |
| trap instruction | `svc #0` | `svc #0` |

## Implemented calls

| Number | Name | Arguments | Result / behavior |
|---:|---|---|---|
| 0 | ABI_VERSION | none | Returns ABI version 1 |
| 1 | YIELD | none | Schedule another task |
| 2 | SLEEP | ticks in arg0 | Block current task for at least one tick |
| 3 | EXIT | exit code in arg0 | User process becomes a zombie; kernel task exits immediately |
| 4 | TICKS | none | Current scheduler tick count |
| 5 | WRITE | pointer in arg0, length in arg1 | Write accepted bytes to PL011 UART |
| 6 | SPAWN | entry address in arg0, argument in arg1 | Start a child at an entry already linked into the kernel's user-text section; returns a 64-bit PID |
| 7 | WAIT | child PID in arg0 | Yields while running; after exit returns the encoded process outcome and reaps the child |
| 8 | SEND | destination PID in arg0, pointer to message in arg1 | Enqueue a bounded parent/child message; returns payload length |
| 9 | RECV | writable message pointer in arg0 | Dequeue a message into the caller's user stack; returns payload length or yields and returns 0 if empty |
| 10 | GETPID | none | Returns current process ID |
| 11 | MMAP | none | Map the caller's private one-page user data window; returns its base address |
| 12 | MUNMAP | none | Unmap and zero the caller's private user data page |
| 16 | FILE_OPEN | NUL-terminated path in arg0, flags in arg1 | Open a process-owned VFS descriptor |
| 17 | FILE_READ | fd in arg0, FileIoRequest pointer in arg1 | Read into a validated writable user buffer |
| 18 | FILE_WRITE | fd in arg0, FileIoRequest pointer in arg1 | Write from a validated readable user buffer |
| 19 | FILE_SEEK | fd in arg0, absolute offset in arg1 | Set descriptor offset, bounded by file size |
| 20 | FILE_CLOSE | fd in arg0 | Close caller-owned descriptor |
| 21 | FILE_READ_DIR | directory fd in arg0, DirectoryEntry pointer in arg1 | Return 1 for an entry or 0 at end |

The kernel error sentinel is `u64::MAX`.

## File descriptor rules

- Descriptors are allocated from the bounded VFS table and owned by the current scheduler process slot. Other processes cannot use them.
- Paths are absolute, NUL-terminated UTF-8 strings shorter than 128 bytes. NebulaFS v1 currently supports root-level files and the root directory only.
- Reads and writes use a fixed 16-byte C-layout request containing a 64-bit user buffer address and 64-bit length. Each transfer is bounded to 2048 bytes; the kernel validates both request and payload ranges.
- DirectoryEntry is a 32-byte C-layout record: 24-byte name, one-byte name length, three reserved bytes, and a 32-bit file size.
- Descriptors are closed automatically when their owner exits or faults. Close releases the descriptor but is not a durability barrier; the current VirtIO transport does not negotiate the optional cache-flush feature.

## Buffer and IPC rules

- WRITE accepts lengths 1–128 and a range wholly inside current user text or stack.
- SEND reads a fixed-layout 68-byte message structure: a 32-bit length followed by 64 payload bytes. Valid payload lengths are 1–64.
- RECV writes the same structure only into the current process's writable user-stack page.
- IPC queues are bounded to four messages per process. Queue overflow is reported as an error; messages are not silently overwritten.
- SEND is restricted to parent/child process relationships. This is not a general capability or handle system.
- WAIT yields cooperatively while the child is active; zero means the child is still active. A nonzero result contains the kernel's EXITED or FAULTED marker in its high word.
- MMAP exposes one fixed 4 KiB virtual window per process, backed by a distinct zeroed page. The mapping is initially absent, can be created once, and MUNMAP removes it, flushes the TLB and clears the backing page.
- This is a deliberately limited one-page mapping, not a general multi-page allocator, arbitrary mmap API or full dynamic address-space manager.

## Important limitations

SPAWN only accepts an entry point already present in the statically linked user-text section. It does **not** load the separate Zig init ELF or arbitrary ELF applications. Each user task still uses the existing fixed per-slot address-space layout and one fixed user stack page. General multi-page virtual-memory mapping, independent ELF image mappings, general thread management, file operations and a capability handle table remain unimplemented.

## Compatibility

`zig/user/abi.zig` and `scripts/check-user-abi.py` mirror these constants. Any ABI change must update the Rust kernel, Zig bindings, docs and cross-architecture tests together.
