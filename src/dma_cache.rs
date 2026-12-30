//! Architecture-aware cache maintenance for non-coherent DMA buffers.
//!
//! DMA buffers are mapped as normal write-back RAM by the current ARM page tables.
//! A Rust memory fence orders CPU accesses but does not make dirty cache lines visible
//! to a non-coherent device. Call sync_for_device before publishing descriptors or
//! notifying a device, and sync_for_cpu after observing device completion.
//!
//! The caller must ensure the rounded cache-line span belongs exclusively to the DMA
//! allocation. DMA objects are page-aligned/padded by their owning driver so cache-line
//! maintenance cannot discard unrelated CPU-owned data.

use crate::dma::DmaDirection;

const MAX_SUPPORTED_CACHE_LINE: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaCacheError {
    AddressOverflow,
    InvalidCacheLineSize,
}

fn aligned_span(
    address: usize,
    length: usize,
    line_size: usize,
) -> Result<Option<(usize, usize)>, DmaCacheError> {
    if length == 0 {
        return Ok(None);
    }
    if !line_size.is_power_of_two()
        || line_size < core::mem::size_of::<u32>()
        || line_size > MAX_SUPPORTED_CACHE_LINE
    {
        return Err(DmaCacheError::InvalidCacheLineSize);
    }
    let end = address
        .checked_add(length)
        .ok_or(DmaCacheError::AddressOverflow)?;
    let start = address & !(line_size - 1);
    let rounded_end = end
        .checked_add(line_size - 1)
        .ok_or(DmaCacheError::AddressOverflow)?
        & !(line_size - 1);
    Ok(Some((start, rounded_end)))
}

#[cfg(target_arch = "aarch64")]
fn cache_line_size() -> usize {
    let ctr: u64;
    // SAFETY: CTR_EL0 is an architecturally defined read-only cache feature register.
    unsafe {
        core::arch::asm!(
            "mrs {value}, ctr_el0",
            value = out(reg) ctr,
            options(nomem, nostack, preserves_flags)
        );
    }
    4usize << ((ctr >> 16) & 0xf)
}

#[cfg(target_arch = "arm")]
fn cache_line_size() -> usize {
    let ctr: u32;
    // SAFETY: CTR is a read-only ARMv7-A cache feature register in privileged mode.
    unsafe {
        core::arch::asm!(
            "mrc p15, 0, {value}, c0, c0, 1",
            value = out(reg) ctr,
            options(nomem, nostack, preserves_flags)
        );
    }
    4usize << ((ctr >> 16) & 0xf)
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
fn cache_line_size() -> usize {
    // Host tests validate range calculation only; host code does not drive kernel DMA.
    64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Clean,
    Invalidate,
    CleanInvalidate,
}

fn device_operation(direction: DmaDirection) -> Operation {
    match direction {
        DmaDirection::ToDevice => Operation::Clean,
        DmaDirection::FromDevice | DmaDirection::Bidirectional => Operation::CleanInvalidate,
    }
}

fn cpu_operation(direction: DmaDirection) -> Option<Operation> {
    match direction {
        DmaDirection::ToDevice => None,
        DmaDirection::FromDevice | DmaDirection::Bidirectional => Some(Operation::Invalidate),
    }
}

#[cfg(target_arch = "aarch64")]
unsafe fn maintain_line(address: usize, operation: Operation) {
    match operation {
        Operation::Clean => {
            // SAFETY: caller supplies an aligned address in the direct-mapped DMA allocation.
            unsafe {
                core::arch::asm!(
                    "dc cvac, {0}",
                    in(reg) address,
                    options(nostack, preserves_flags)
                )
            };
        }
        Operation::Invalidate => {
            // SAFETY: caller supplies an aligned address in the direct-mapped DMA allocation.
            unsafe {
                core::arch::asm!(
                    "dc ivac, {0}",
                    in(reg) address,
                    options(nostack, preserves_flags)
                )
            };
        }
        Operation::CleanInvalidate => {
            // SAFETY: clean dirty CPU data before invalidating a device-write buffer.
            unsafe {
                core::arch::asm!(
                    "dc civac, {0}",
                    in(reg) address,
                    options(nostack, preserves_flags)
                )
            };
        }
    }
}

#[cfg(target_arch = "arm")]
unsafe fn maintain_line(address: usize, operation: Operation) {
    let address = address as u32;
    match operation {
        Operation::Clean => {
            // DCCMVAC: clean by MVA to the point of coherency.
            unsafe {
                core::arch::asm!(
                    "mcr p15, 0, {0}, c7, c10, 1",
                    in(reg) address,
                    options(nostack, preserves_flags)
                )
            };
        }
        Operation::Invalidate => {
            // DCIMVAC: invalidate by MVA to the point of coherency.
            unsafe {
                core::arch::asm!(
                    "mcr p15, 0, {0}, c7, c6, 1",
                    in(reg) address,
                    options(nostack, preserves_flags)
                )
            };
        }
        Operation::CleanInvalidate => {
            // DCCIMVAC: clean and invalidate by MVA to the point of coherency.
            unsafe {
                core::arch::asm!(
                    "mcr p15, 0, {0}, c7, c14, 1",
                    in(reg) address,
                    options(nostack, preserves_flags)
                )
            };
        }
    }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
unsafe fn maintain_line(_address: usize, _operation: Operation) {}

#[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
fn completion_barrier() {
    // Ensure cache maintenance completes before device notification or CPU consumption.
    unsafe {
        core::arch::asm!("dsb sy", options(nostack, preserves_flags));
    }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
fn completion_barrier() {
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
}

fn maintain(address: usize, length: usize, operation: Operation) -> Result<(), DmaCacheError> {
    let line_size = cache_line_size();
    let Some((start, end)) = aligned_span(address, length, line_size)? else {
        return Ok(());
    };
    // Order all earlier CPU/device observations before touching the cache lines.
    completion_barrier();
    let mut line = start;
    while line < end {
        // SAFETY: drivers pass exclusive, direct-mapped DMA allocations and the
        // aligned span is contained by their page-rounded allocation.
        unsafe { maintain_line(line, operation) };
        line = line
            .checked_add(line_size)
            .ok_or(DmaCacheError::AddressOverflow)?;
    }
    completion_barrier();
    Ok(())
}

/// Make CPU-written data and descriptors visible before the device is notified.
/// Device-write and bidirectional buffers are cleaned and invalidated first so a
/// dirty CPU line cannot later overwrite bytes produced by the device.
///
/// # Safety
/// The cache-line-rounded range must be a valid direct-mapped DMA allocation whose
/// cache lines are exclusively owned by this device transfer.
pub unsafe fn sync_for_device(
    address: usize,
    length: usize,
    direction: DmaDirection,
) -> Result<(), DmaCacheError> {
    maintain(address, length, device_operation(direction))
}

/// Make device-written data visible to the CPU after completion has been observed.
///
/// # Safety
/// The cache-line-rounded range must be a valid direct-mapped DMA allocation whose
/// cache lines are exclusively owned by this device transfer. The caller must have
/// observed the device's completion before invalidating a device-write buffer.
pub unsafe fn sync_for_cpu(
    address: usize,
    length: usize,
    direction: DmaDirection,
) -> Result<(), DmaCacheError> {
    match cpu_operation(direction) {
        Some(operation) => maintain(address, length, operation),
        None => {
            completion_barrier();
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_span_rounds_outward_to_full_lines() {
        assert_eq!(aligned_span(0x103, 9, 64), Ok(Some((0x100, 0x140))));
        assert_eq!(aligned_span(0x140, 64, 64), Ok(Some((0x140, 0x180))));
    }

    #[test]
    fn empty_ranges_do_not_touch_cache() {
        assert_eq!(aligned_span(usize::MAX, 0, 64), Ok(None));
    }

    #[test]
    fn rejects_overflow_and_invalid_line_sizes() {
        assert_eq!(
            aligned_span(usize::MAX - 3, 8, 64),
            Err(DmaCacheError::AddressOverflow)
        );
        assert_eq!(
            aligned_span(0x1000, 8, 48),
            Err(DmaCacheError::InvalidCacheLineSize)
        );
        assert_eq!(
            aligned_span(0x1000, 8, 8192),
            Err(DmaCacheError::InvalidCacheLineSize)
        );
    }

    #[test]
    fn dma_directions_select_safe_cache_operations() {
        assert_eq!(device_operation(DmaDirection::ToDevice), Operation::Clean);
        assert_eq!(
            device_operation(DmaDirection::FromDevice),
            Operation::CleanInvalidate
        );
        assert_eq!(
            device_operation(DmaDirection::Bidirectional),
            Operation::CleanInvalidate
        );
        assert_eq!(cpu_operation(DmaDirection::ToDevice), None);
        assert_eq!(
            cpu_operation(DmaDirection::FromDevice),
            Some(Operation::Invalidate)
        );
        assert_eq!(
            cpu_operation(DmaDirection::Bidirectional),
            Some(Operation::Invalidate)
        );
    }

    #[test]
    fn every_dma_direction_has_a_valid_maintenance_path() {
        assert_eq!(
            unsafe { sync_for_device(0x1003, 32, DmaDirection::ToDevice) },
            Ok(())
        );
        assert_eq!(
            unsafe { sync_for_device(0x1003, 32, DmaDirection::FromDevice) },
            Ok(())
        );
        assert_eq!(
            unsafe { sync_for_device(0x1003, 32, DmaDirection::Bidirectional) },
            Ok(())
        );
        assert_eq!(
            unsafe { sync_for_cpu(0x1003, 32, DmaDirection::FromDevice) },
            Ok(())
        );
    }
}
