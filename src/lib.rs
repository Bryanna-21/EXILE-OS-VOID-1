//! Nebula Mobile core: hardware-independent kernel logic. Host-testable.
#![cfg_attr(not(test), no_std)]

pub mod elf;\npub mod fdt;
pub mod frame;
pub mod pt;
pub mod pt32;
pub mod sched;
pub mod uaccess;
