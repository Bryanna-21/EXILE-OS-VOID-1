# K7 — Security and Process Isolation

## Baseline reviewed

K7 hardening is built on the merged K6 storage baseline:
`420bbb21a1bc75d084bb96d44b2a3e600f36d07f`.

## Enforced mechanisms

- ELF validation rejects writable-executable load segments and executable stacks.
- AArch64 and ARMv7-A page-kind policies enforce user/kernel access and read-only executable/rodata mappings. Private address spaces, dynamically owned page-table frames, stack guard pages, checked map/unmap/protect, and translation invalidation are already implemented by K2.
- Both architecture trap paths contain narrowly scoped user-copy fixups. Recovery is accepted only when the saved PC is inside the dedicated copy routine and the reported fault address matches the exact byte being accessed. The kernel's live user-copy matrix exercises first, middle, and final byte faults for reads and writes.
- Process IDs, frame leases, resource handles, and DMA mappings are generation-tagged and owner-bound. Process exit/fault revokes capabilities and VFS descriptors; reap and failed-spawn rollback remain cleanup backstops.
- Block read/write syscalls require process-owned device rights before user-buffer validation, copying, or device access.
- File open now creates a process-owned, non-transferable file capability. Read, write, seek, directory-read, and close syscalls check the appropriate rights before touching VFS state or user buffers. Descriptor close revokes the corresponding capability; process exit/fault revokes all remaining grants.
- The device registry rejects overlapping MMIO/IRQ claims and now authorizes MMIO subranges and IRQ identities only for the owning device while it is probing or active.
- The VirtIO block driver registers its queue, request header, data bounce buffer, and status byte in a bounded software DMA domain. Every descriptor buffer is checked for device ownership, bounds, and transfer direction before queue submission. User memory is never submitted to DMA.
- IPC now also uses non-transferable, owner-bound channel capabilities: each process has read authority over its inbox, and only its parent/children receive the corresponding write endpoint. Send and receive validate rights before queue access; exit and failed-spawn rollback revoke endpoints. The existing parent/child liveness rule remains an additional policy check. Messages are copied through kernel-owned bounded buffers and are not direct user-memory DMA.

## Qualification added or retained

- Existing handle-table tests cover owner, rights, transfer attenuation, revocation, and stale generations.
- New DMA-domain tests cover bounds, direction, device ownership, overlap, overflow, stale mappings, and device-wide revocation.
- New driver-registry tests cover MMIO subrange and IRQ authorization.
- New adversarial user-range tests exercise overflow and out-of-range rejection.
- Existing live architecture tests exercise guarded user-copy recovery and process teardown on AArch64 and ARMv7-A.

## Explicit platform limits

The QEMU virt baseline does not expose an IOMMU to this kernel, so the software DMA domain is a descriptor-construction guard, not hardware-enforced bus-master isolation. The current driver framework also runs drivers as trusted kernel code; it does not provide a separate user-mode driver sandbox or per-driver address spaces. Interrupt claims are validated by the registry, but the current VirtIO block transport remains polling-based and does not request its IRQ. These limitations are not represented as completed hardware isolation.

No production security certification or independent security review is claimed. K7 remains partially qualified until a supported IOMMU-backed DMA isolation path and an isolated driver execution model are implemented and validated on a platform that provides those facilities.
