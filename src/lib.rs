//! Nebula Mobile core: hardware-independent kernel logic. Host-testable.
#![cfg_attr(not(test), no_std)]

pub mod address_space;
pub mod boot;
pub mod elf;
pub mod fdt;
pub mod frame;
pub mod frame_pool;
pub mod fs;
pub mod handles;
pub mod heap;
pub mod interrupt;
pub mod ipc;
pub mod process;
pub mod pt;
pub mod pt32;
pub mod sched;
pub mod time;
pub mod uaccess;
