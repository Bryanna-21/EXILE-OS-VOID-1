//! Nebula Mobile core: hardware-independent kernel logic. Host-testable.
#![cfg_attr(not(test), no_std)]

pub mod address_space;
#[cfg(target_arch = "arm")]
pub mod address_space_a32;
#[cfg(target_arch = "aarch64")]
pub mod address_space_a64;
pub mod boot;
pub mod dma;
pub mod dma_cache;
pub mod drivers;
pub mod elf;
pub mod error;
pub mod fat32;
pub mod fat32_lfn;
pub mod fdt;
pub mod frame;
pub mod frame_pool;
pub mod fs;
pub mod gpt;
pub mod handles;
pub mod heap;
pub mod interrupt;
pub mod ipc;
pub mod net;
pub mod partition;
pub mod process;
pub mod pt;
pub mod pt32;
pub mod sched;
pub mod storage_journal;
pub mod sync;
pub mod time;
pub mod uaccess;

#[cfg(test)]
mod stress;
