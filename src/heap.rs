//! Bounded first-fit kernel heap for early single-CPU kernels.
//!
//! The heap is deliberately independent of `alloc`: callers provide a writable,
//! identity-mapped backing region after MMU setup. Mutation requires exclusive access;
//! the kernel must serialize calls (IRQ masking is sufficient only while SMP is disabled).

use core::alloc::Layout;
use core::mem::{align_of, size_of};
use core::ptr::{self, NonNull};

const BLOCK_MAGIC: usize = 0x4e45_4255_4c41_4845usize;
const MIN_SPLIT: usize = 16;

#[repr(C)]
struct Block {
    magic: usize,
    size: usize,
    previous: *mut Block,
    next: *mut Block,
    free: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeapError {
    AlreadyInitialized,
    UnalignedBacking,
    BackingTooSmall,
    AddressOverflow,
    NotInitialized,
}

pub struct KernelHeap {
    first: *mut Block,
    start: *mut u8,
    length: usize,
    initialized: bool,
    allocations: usize,
    allocated_bytes: usize,
}

impl KernelHeap {
    pub const fn new() -> Self {
        Self {
            first: ptr::null_mut(),
            start: ptr::null_mut(),
            length: 0,
            initialized: false,
            allocations: 0,
            allocated_bytes: 0,
        }
    }

    /// Initialize the heap over exclusive, writable, identity-mapped memory.
    ///
    /// # Safety
    /// `memory..memory+length` must remain mapped and writable for the heap's lifetime,
    /// must not overlap any other allocator or live object, and callers must serialize
    /// all heap operations. This allocator is single-CPU only; it is not an SMP lock.
    pub unsafe fn initialize(&mut self, memory: *mut u8, length: usize) -> Result<(), HeapError> {
        if self.initialized {
            return Err(HeapError::AlreadyInitialized);
        }
        if memory.is_null() || (memory as usize) % align_of::<Block>() != 0 {
            return Err(HeapError::UnalignedBacking);
        }
        let minimum = size_of::<Block>()
            .checked_add(size_of::<*mut Block>())
            .and_then(|n| n.checked_add(MIN_SPLIT))
            .ok_or(HeapError::BackingTooSmall)?;
        if length < minimum {
            return Err(HeapError::BackingTooSmall);
        }
        (memory as usize)
            .checked_add(length)
            .ok_or(HeapError::AddressOverflow)?;
        let first = memory.cast::<Block>();
        // SAFETY: the caller guarantees a sufficiently large, aligned writable region.
        unsafe {
            first.write(Block {
                magic: BLOCK_MAGIC,
                size: length,
                previous: ptr::null_mut(),
                next: ptr::null_mut(),
                free: true,
            });
        }
        self.first = first;
        self.start = memory;
        self.length = length;
        self.initialized = true;
        Ok(())
    }

    pub fn allocate(&mut self, layout: Layout) -> Option<NonNull<u8>> {
        if !self.initialized {
            return None;
        }
        let requested = layout.size().max(1);
        let next_allocations = self.allocations.checked_add(1)?;
        let next_allocated_bytes = self.allocated_bytes.checked_add(requested)?;
        let alignment = layout.align().max(align_of::<*mut Block>());
        let mut block = self.first;
        while !block.is_null() {
            // SAFETY: the block chain is built only from headers inside the owned heap.
            let current = unsafe { &mut *block };
            if current.magic != BLOCK_MAGIC {
                return None;
            }
            if current.free {
                let block_start = block as usize;
                let block_end = block_start.checked_add(current.size)?;
                let payload_floor = block_start
                    .checked_add(size_of::<Block>())?
                    .checked_add(size_of::<*mut Block>())?;
                let payload = align_up(payload_floor, alignment)?;
                let end = payload.checked_add(requested)?;
                if end <= block_end {
                    let split_at = align_up(end, align_of::<Block>())?;
                    if split_at
                        .checked_add(size_of::<Block>())?
                        .checked_add(MIN_SPLIT)?
                        <= block_end
                    {
                        let old_next = current.next;
                        let remainder = block_end - split_at;
                        let tail = split_at as *mut Block;
                        // SAFETY: split_at and the complete tail header are within this block.
                        unsafe {
                            tail.write(Block {
                                magic: BLOCK_MAGIC,
                                size: remainder,
                                previous: block,
                                next: old_next,
                                free: true,
                            });
                            if !old_next.is_null() {
                                (*old_next).previous = tail;
                            }
                            (*block).next = tail;
                            (*block).size = split_at - block_start;
                        }
                    }
                    current.free = false;
                    // SAFETY: the pointer-sized back-reference lies inside the block payload.
                    unsafe {
                        ((payload - size_of::<*mut Block>()) as *mut *mut Block).write(block);
                    }
                    self.allocations = next_allocations;
                    self.allocated_bytes = next_allocated_bytes;
                    return NonNull::new(payload as *mut u8);
                }
            }
            block = current.next;
        }
        None
    }

    /// Release a pointer returned by this heap.
    ///
    /// # Safety
    /// The pointer must be a live allocation from this heap and must not have been freed.
    pub unsafe fn deallocate(
        &mut self,
        pointer: NonNull<u8>,
        layout: Layout,
    ) -> Result<(), HeapError> {
        if !self.initialized {
            return Err(HeapError::NotInitialized);
        }
        let address = pointer.as_ptr() as usize;
        let start = self.start as usize;
        let end = start
            .checked_add(self.length)
            .ok_or(HeapError::AddressOverflow)?;
        let minimum_payload = start
            .checked_add(size_of::<Block>())
            .and_then(|value| value.checked_add(size_of::<*mut Block>()))
            .ok_or(HeapError::AddressOverflow)?;
        if address < minimum_payload || address >= end {
            return Err(HeapError::AddressOverflow);
        }
        // SAFETY: caller guarantees a live allocation returned by this heap.
        let block = unsafe { ((address - size_of::<*mut Block>()) as *const *mut Block).read() };
        if block.is_null() || (block as usize) < start || (block as usize) >= end {
            return Err(HeapError::AddressOverflow);
        }
        // SAFETY: the validated back-reference points to a header in this heap.
        let header = unsafe { &mut *block };
        if header.magic != BLOCK_MAGIC || header.free {
            return Err(HeapError::AddressOverflow);
        }
        header.free = true;
        self.allocations = self.allocations.saturating_sub(1);
        self.allocated_bytes = self.allocated_bytes.saturating_sub(layout.size().max(1));

        // Coalesce forward, then backward. All links remain within the owned region.
        // SAFETY: every linked header is created by initialize/allocate and range checked
        // by construction; exclusive &mut self prevents concurrent list mutation.
        unsafe {
            let next = (*block).next;
            if !next.is_null() && (*next).magic == BLOCK_MAGIC && (*next).free {
                (*block).size = (*block)
                    .size
                    .checked_add((*next).size)
                    .ok_or(HeapError::AddressOverflow)?;
                (*block).next = (*next).next;
                if !(*next).next.is_null() {
                    (*(*next).next).previous = block;
                }
                (*next).magic = 0;
            }
            let previous = (*block).previous;
            if !previous.is_null() && (*previous).magic == BLOCK_MAGIC && (*previous).free {
                (*previous).size = (*previous)
                    .size
                    .checked_add((*block).size)
                    .ok_or(HeapError::AddressOverflow)?;
                (*previous).next = (*block).next;
                if !(*block).next.is_null() {
                    (*(*block).next).previous = previous;
                }
                (*block).magic = 0;
            }
        }
        Ok(())
    }

    pub const fn is_initialized(&self) -> bool {
        self.initialized
    }

    pub const fn allocation_count(&self) -> usize {
        self.allocations
    }

    pub const fn allocated_bytes(&self) -> usize {
        self.allocated_bytes
    }

    pub const fn capacity(&self) -> usize {
        self.length
    }
}

impl Default for KernelHeap {
    fn default() -> Self {
        Self::new()
    }
}

fn align_up(value: usize, alignment: usize) -> Option<usize> {
    value
        .checked_add(alignment.checked_sub(1)?)
        .map(|v| v & !(alignment - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(align(4096))]
    struct Backing([u8; 16 * 1024]);

    fn heap(backing: &mut Backing) -> KernelHeap {
        let mut heap = KernelHeap::new();
        // SAFETY: the aligned test backing outlives the heap and is exclusively borrowed.
        unsafe {
            heap.initialize(backing.0.as_mut_ptr(), backing.0.len())
                .unwrap();
        }
        heap
    }

    #[test]
    fn allocations_are_aligned_and_reused_after_free() {
        let mut backing = Backing([0; 16 * 1024]);
        let mut heap = heap(&mut backing);
        let layout = Layout::from_size_align(333, 256).unwrap();
        let first = heap.allocate(layout).unwrap();
        assert_eq!(first.as_ptr() as usize % 256, 0);
        // SAFETY: first is a live allocation from this heap.
        unsafe { heap.deallocate(first, layout).unwrap() };
        let second = heap.allocate(layout).unwrap();
        assert_eq!(first, second);
        assert_eq!(heap.allocation_count(), 1);
    }

    #[test]
    fn adjacent_free_blocks_coalesce_for_larger_request() {
        let mut backing = Backing([0; 16 * 1024]);
        let mut heap = heap(&mut backing);
        let small = Layout::from_size_align(1024, 16).unwrap();
        let large = Layout::from_size_align(7000, 16).unwrap();
        let a = heap.allocate(small).unwrap();
        let b = heap.allocate(small).unwrap();
        // SAFETY: both pointers are live allocations from this heap.
        unsafe {
            heap.deallocate(a, small).unwrap();
            heap.deallocate(b, small).unwrap();
        }
        assert!(heap.allocate(large).is_some());
    }

    #[test]
    fn exhaustion_is_reported_without_corrupting_live_allocations() {
        let mut backing = Backing([0; 16 * 1024]);
        let mut heap = heap(&mut backing);
        let layout = Layout::from_size_align(6000, 64).unwrap();
        let a = heap.allocate(layout).unwrap();
        let b = heap.allocate(layout).unwrap();
        assert!(heap.allocate(layout).is_none());
        assert_eq!(heap.allocation_count(), 2);
        // SAFETY: both pointers are live allocations from this heap.
        unsafe {
            heap.deallocate(a, layout).unwrap();
            heap.deallocate(b, layout).unwrap();
        }
        assert_eq!(heap.allocation_count(), 0);
    }

    #[test]
    fn invalid_initialization_and_zero_sized_layout_are_defined() {
        let mut uninitialized = KernelHeap::new();
        let mut too_small = Backing([0; 16 * 1024]);
        // SAFETY: this intentionally supplies a too-small region; no write occurs.
        assert_eq!(
            unsafe { uninitialized.initialize(too_small.0.as_mut_ptr(), 8) },
            Err(HeapError::BackingTooSmall)
        );
        let mut backing = Backing([0; 16 * 1024]);
        let mut heap = heap(&mut backing);
        let zero = Layout::from_size_align(0, 8).unwrap();
        assert!(heap.allocate(zero).is_some());
    }
}
