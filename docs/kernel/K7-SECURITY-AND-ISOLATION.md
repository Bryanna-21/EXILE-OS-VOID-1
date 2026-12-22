# K7 — Security and Process Isolation

## Enforced mechanisms present

- ELF validation rejects writable-executable load segments and executable stacks.
- AArch64 and ARMv7 page-kind policies encode user/kernel access and read-only executable/rodata mappings.
- User image mapping operations reject conflicts, validate address alignment/range, and support checked unmap/protect/walk with translation invalidation.
- Syscall copy-in/copy-out validates the allowed range and every page's user read/write permission before copying.
- Process IDs, frame leases and handles are generational; owner checks reject stale and cross-owner release/authorization.
- Process exit/reap clears user image mappings, releases owned frame leases and revokes owned handles.

## Gaps

- No exception-table recovery for unexpected faults during user copies.
- No guard pages or dynamically allocated address-space root/table ownership.
- Handle/capability checks are not yet applied to a complete set of kernel resource syscalls.
- Driver sandboxing, controlled DMA/IOMMU policy, full MMIO ownership and interrupt-resource authorization are absent.
- No systematic syscall fuzzing, fault-injection campaign or independent security review has been completed.

Host tests, formatting and Clippy passed in runs `51146523440` and `51146523465`; AArch64/ARMv7-A QEMU regressions passed in run `51146523442`. **Status:** Partially implemented. The listed mechanisms are real, but they do not constitute complete kernel security qualification.
