//! ARMv7-A layer: trap frame, short-descriptor MMU with one address space per thread
//! slot, generic timer, PSCI.
use crate::kernel::{Event, FaultKind};
use crate::virt::RAM_BASE;
use core::arch::{asm, global_asm};
use nebula_core::fdt::PsciConduit;
use nebula_core::frame_pool::{FrameLease, FramePool};
use nebula_core::pt::Kind;
use nebula_core::pt32;
use nebula_core::sched::MAX_THREADS;

global_asm!(include_str!("a32_boot.S"), options(raw));
global_asm!(include_str!("a32_user.S"), options(raw));
global_asm!(
    r#"
    .syntax unified
    .arch armv7-a
    .arm
    .section .text.uaccess, "ax"
    .balign 4
    .global __uaccess_copy_from_start
    .global __uaccess_copy_from_fixup
    .global __uaccess_copy_from_end
__uaccess_copy_from_start:
    push {r4, r5, lr}
    mov r4, #0
.Luaccess_from_loop:
    cmp r4, r2
    bhs .Luaccess_from_done
    ldrb r5, [r1, r4]
    strb r5, [r0, r4]
    add r4, r4, #1
    b .Luaccess_from_loop
.Luaccess_from_done:
    mov r0, r4
    pop {r4, r5, pc}
__uaccess_copy_from_fixup:
    mov r0, r4
    pop {r4, r5, pc}
__uaccess_copy_from_end:

    .balign 4
    .global __uaccess_copy_to_start
    .global __uaccess_copy_to_fixup
    .global __uaccess_copy_to_end
__uaccess_copy_to_start:
    push {r4, r5, lr}
    mov r4, #0
.Luaccess_to_loop:
    cmp r4, r2
    bhs .Luaccess_to_done
    ldrb r5, [r1, r4]
    strb r5, [r0, r4]
    add r4, r4, #1
    b .Luaccess_to_loop
.Luaccess_to_done:
    mov r0, r4
    pop {r4, r5, pc}
__uaccess_copy_to_fixup:
    mov r0, r4
    pop {r4, r5, pc}
__uaccess_copy_to_end:
    .previous
    "#,
    options(raw)
);

pub const NAME: &str = "ARMv7-A";
pub const FRAME_BYTES: usize = 72;
pub const MAX_RAM: u64 = 2 << 30;
pub const MMU_BLOCK_SIZE: u64 = 1 << 20;
/// Encoding of `bx lr`, used by the execute-from-data probe.
pub const RETURN_INSN: u32 = 0xe12f_ff1e;
const PAGE: u64 = 4096;
const MIB: u64 = 1 << 20;
const USER_IMAGE_BASE: u64 = 0x6000_0000;
const USER_IMAGE_PAGES: usize = 256;
const MAX_GRANULAR_TABLES: usize = 512;
const GRANULAR_TABLE_OWNER: u64 = u64::MAX - 32;
static mut GRANULAR_TABLE_LEASES: [Option<FrameLease>; MAX_GRANULAR_TABLES] =
    [None; MAX_GRANULAR_TABLES];

#[repr(C)]
pub struct Frame {
    sp_usr: u32,
    lr_usr: u32,
    r: [u32; 13],
    lr_svc: u32,
    pc: u32,
    cpsr: u32,
}

impl Frame {
    /// Build the initial context. `user_sp` selects PL0 (USR mode); otherwise SVC.
    pub fn init(&mut self, entry: usize, arg: usize, exit: usize, user_sp: Option<u64>) {
        self.r[0] = arg as u32;
        self.pc = entry as u32;
        match user_sp {
            Some(sp) => {
                self.sp_usr = sp as u32;
                self.cpsr = 0x10; // USR, interrupts enabled
            }
            None => {
                self.lr_svc = exit as u32;
                self.cpsr = 0x13; // SVC, interrupts enabled
            }
        }
    }
    pub fn program_counter(&self) -> u64 {
        self.pc as u64
    }
    pub fn syscall_args(&self) -> (u64, u64, u64) {
        (self.r[7] as u64, self.r[0] as u64, self.r[1] as u64)
    }
    pub fn set_ret(&mut self, v: u64) {
        self.r[0] = v as u32;
        self.r[1] = (v >> 32) as u32;
    }
    pub fn skip_instruction(&mut self) {
        self.pc += 4;
    }
    pub fn return_to_caller(&mut self) {
        self.pc = self.lr_svc;
    }
    pub fn describe(&self) {
        let (dfsr, dfar, ifsr): (u32, u32, u32);
        // SAFETY: read-only fault registers.
        unsafe {
            asm!("mrc p15, 0, {0}, c5, c0, 0", "mrc p15, 0, {1}, c6, c0, 0",
                 "mrc p15, 0, {2}, c5, c0, 1", out(reg) dfsr, out(reg) dfar, out(reg) ifsr,
                 options(nomem, nostack));
        }
        kprintln!(
            "  PC={:#x} CPSR={:#x} DFSR={:#x} DFAR={:#x} IFSR={:#x}",
            self.pc,
            self.cpsr,
            dfsr,
            dfar,
            ifsr
        );
    }
}

fn is_permission(fsr: u32) -> bool {
    matches!((fsr & 0xf) | ((fsr >> 6) & 0x10), 13 | 15)
}

#[unsafe(no_mangle)]
pub extern "C" fn trap_entry(f: *mut Frame, kind: usize) -> *mut Frame {
    let fsr: u32;
    let ev = match kind {
        6 => Event::Irq,
        2 => Event::Syscall,
        4 => {
            // SAFETY: read DFSR inside the data-abort path, before anything can fault.
            unsafe { asm!("mrc p15, 0, {0}, c5, c0, 0", out(reg) fsr, options(nomem, nostack)) };
            Event::Fault(if is_permission(fsr) {
                FaultKind::PermData
            } else {
                FaultKind::Other
            })
        }
        3 => {
            // SAFETY: read IFSR inside the prefetch-abort path.
            unsafe { asm!("mrc p15, 0, {0}, c5, c0, 1", out(reg) fsr, options(nomem, nostack)) };
            Event::Fault(if is_permission(fsr) {
                FaultKind::PermExec
            } else {
                FaultKind::Other
            })
        }
        _ => Event::Fault(FaultKind::Other),
    };
    // SAFETY: f is the frame the vector stub just pushed.
    let from_user = unsafe { (*f).cpsr } & 0x1f == 0x10;
    // Unexpected faults in the copy loops are recoverable; unrelated kernel faults
    // continue through the normal fatal-kernel path.
    if !from_user && matches!(&ev, Event::Fault(_)) {
        // SAFETY: f points to the exception frame saved by the vector stub.
        if unsafe { recover_uaccess_fault(&mut *f) } {
            return f;
        }
    }
    crate::kernel::on_trap(f, ev, from_user)
}

unsafe extern "C" {
    fn __uaccess_copy_from_start(dst: *mut u8, src: *const u8, len: usize) -> usize;
    fn __uaccess_copy_to_start(dst: *mut u8, src: *const u8, len: usize) -> usize;
    static __uaccess_copy_from_end: u8;
    static __uaccess_copy_from_fixup: u8;
    static __uaccess_copy_to_end: u8;
    static __uaccess_copy_to_fixup: u8;
}

/// Copy at SVC while recovering only data aborts in the dedicated copy loop.
/// Returns the successfully copied prefix length.
///
/// # Safety
/// The kernel destination/source pointer must be valid for len bytes.
pub unsafe fn copy_from_user(dst: *mut u8, src: *const u8, len: usize) -> usize {
    // SAFETY: the assembly routine preserves callee-saved registers and returns its
    // successfully copied prefix through a dedicated exception fixup.
    unsafe { __uaccess_copy_from_start(dst, src, len) }
}

/// Copy into user memory and return the successfully copied prefix length.
///
/// # Safety
/// The kernel source pointer must be valid for len bytes.
pub unsafe fn copy_to_user(dst: *mut u8, src: *const u8, len: usize) -> usize {
    // SAFETY: see copy_from_user.
    unsafe { __uaccess_copy_to_start(dst, src, len) }
}

unsafe fn recover_uaccess_fault(frame: &mut Frame) -> bool {
    let pc = frame.pc as usize;
    let from_start = __uaccess_copy_from_start as *const () as usize;
    let from_end = core::ptr::addr_of!(__uaccess_copy_from_end) as usize;
    let to_start = __uaccess_copy_to_start as *const () as usize;
    let to_end = core::ptr::addr_of!(__uaccess_copy_to_end) as usize;
    let fault_address: u32;
    // SAFETY: DFAR is a read-only register identifying the data-abort address.
    unsafe {
        asm!(
            "mrc p15, 0, {0}, c6, c0, 0",
            out(reg) fault_address,
            options(nomem, nostack)
        );
    }
    if (from_start..from_end).contains(&pc) {
        let expected = frame.r[1].checked_add(frame.r[4]);
        if expected != Some(fault_address) {
            return false;
        }
        frame.pc = core::ptr::addr_of!(__uaccess_copy_from_fixup) as usize as u32;
        true
    } else if (to_start..to_end).contains(&pc) {
        let expected = frame.r[0].checked_add(frame.r[4]);
        if expected != Some(fault_address) {
            return false;
        }
        frame.pc = core::ptr::addr_of!(__uaccess_copy_to_fixup) as usize as u32;
        true
    } else {
        false
    }
}

pub fn privilege() -> u64 {
    let v: u32;
    // SAFETY: read CPSR.
    unsafe { asm!("mrs {0}, cpsr", out(reg) v, options(nomem, nostack)) };
    if v & 0x1f == 0x13 { 1 } else { 0 }
}

pub fn required_features_ok() -> bool {
    let pfr1: u32;
    let mmfr0: u32;
    // SAFETY: ARMv7 identification registers are read-only in privileged mode.
    unsafe {
        asm!("mrc p15, 0, {0}, c0, c1, 1", out(reg) pfr1, options(nomem, nostack));
        asm!("mrc p15, 0, {0}, c0, c1, 4", out(reg) mmfr0, options(nomem, nostack));
    }
    let generic_timer = (pfr1 >> 16) & 0xf != 0;
    let vmsa_mmu = mmfr0 & 0xf != 0;
    generic_timer && vmsa_mmu && timer_freq() >= 100
}

pub fn hardware_cpu_id() -> u64 {
    let value: u32;
    // SAFETY: MPIDR is a read-only architectural CPU identity register.
    unsafe { asm!("mrc p15, 0, {0}, c0, c0, 5", out(reg) value, options(nomem, nostack)) };
    (value & 0x00ff_ffff) as u64
}

pub fn protection_ok() -> bool {
    let v: u32;
    // SAFETY: read SCTLR.
    unsafe { asm!("mrc p15, 0, {0}, c1, c0, 0", out(reg) v, options(nomem, nostack)) };
    let want = 1 | 1 << 2 | 1 << 12 | 1 << 19; // M C I WXN
    v & want == want
}

pub fn timer_freq() -> u64 {
    let v: u32;
    // SAFETY: read CNTFRQ.
    unsafe { asm!("mrc p15, 0, {0}, c14, c0, 0", out(reg) v, options(nomem, nostack)) };
    v as u64
}

pub fn counter() -> u64 {
    let (lo, hi): (u32, u32);
    // SAFETY: read CNTPCT.
    unsafe {
        asm!("isb", "mrrc p15, 0, {0}, {1}, c14", out(reg) lo, out(reg) hi, options(nomem, nostack))
    };
    (hi as u64) << 32 | lo as u64
}

pub fn timer_arm(reload: u64) {
    // SAFETY: CNTP_TVAL then CNTP_CTL.ENABLE.
    unsafe {
        asm!("mcr p15, 0, {0}, c14, c2, 0", "mcr p15, 0, {1}, c14, c2, 1", "isb",
             in(reg) reload as u32, in(reg) 1u32, options(nomem, nostack));
    }
}

pub fn irq_save() -> usize {
    let d: usize;
    // SAFETY: masks IRQs; restored by irq_restore.
    unsafe { asm!("mrs {0}, cpsr", "cpsid i", out(reg) d, options(nostack)) };
    d
}

pub fn irq_restore(d: usize) {
    if d & 0x80 == 0 {
        // SAFETY: IRQs were enabled when irq_save ran.
        unsafe { asm!("cpsie i", options(nostack)) };
    }
}

pub fn enable_irqs() {
    // SAFETY: caller has finished the setup the handlers rely on.
    unsafe { asm!("cpsie i", options(nostack)) };
}

pub fn wfi() {
    // SAFETY: idle instruction.
    unsafe { asm!("wfi", options(nomem, nostack)) };
}

pub fn syscall(n: u64, a: u64) -> u64 {
    let (lo, hi): (u32, u32);
    // SAFETY: SVC re-enters through the vector table. SVC from SVC mode overwrites
    // lr_svc, so lr is declared clobbered.
    unsafe {
        asm!("svc #0", in("r7") n as u32, inlateout("r0") a as u32 => lo, out("r1") hi,
             out("lr") _, options(nostack));
    }
    (hi as u64) << 32 | lo as u64
}

pub fn psci(c: PsciConduit, fid: u32) -> u32 {
    let mut r = fid;
    // SAFETY: SMCCC call; r0-r3, r12 and lr are declared clobbered (no VFP on this target).
    unsafe {
        match c {
            PsciConduit::Hvc => {
                asm!(".arch_extension virt", "hvc #0", inout("r0") r, inlateout("r1") 0u32 => _,
                                     inlateout("r2") 0u32 => _, inlateout("r3") 0u32 => _, out("r12") _,
                                     out("lr") _, options(nostack))
            }
            PsciConduit::Smc => {
                asm!(".arch_extension sec", "smc #0", inout("r0") r, inlateout("r1") 0u32 => _,
                                     inlateout("r2") 0u32 => _, inlateout("r3") 0u32 => _, out("r12") _,
                                     out("lr") _, options(nostack))
            }
            PsciConduit::Absent => return u32::MAX,
        }
    }
    r
}

pub fn park() -> ! {
    loop {
        // SAFETY: park with interrupts masked.
        unsafe { asm!("cpsid aif", "wfi", options(nomem, nostack)) };
    }
}

// ---- MMU -----------------------------------------------------------------------------
#[repr(C, align(16384))]
#[derive(Clone, Copy)]
struct L1([u32; 4096]);
#[repr(C, align(1024))]
#[derive(Clone, Copy)]
struct L2([u32; 256]);
static mut L1S: [L1; MAX_THREADS] = [L1([0; 4096]); MAX_THREADS];
static mut L2S: [L2; MAX_THREADS] = [L2([0; 256]); MAX_THREADS];
static mut USER_L2_PTRS: [*mut L2; MAX_THREADS] = [core::ptr::null_mut(); MAX_THREADS];

#[repr(C, align(4096))]
struct UserStacks([[u8; 4096]; MAX_THREADS]);
static mut USTACKS: UserStacks = UserStacks([[0; 4096]; MAX_THREADS]);

#[repr(C, align(4096))]
struct UserDataPages([[u8; 4096]; MAX_THREADS]);
static mut UDATA: UserDataPages = UserDataPages([[0; 4096]; MAX_THREADS]);

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __user_start: u8;
    static __user_end: u8;
    static __user_data_start: u8;
    static __user_data_end: u8;
    static __kernel_start: u8;
    static __kernel_end: u8;
}

fn sym(p: *const u8) -> u64 {
    p as usize as u64
}
pub fn image_start() -> u64 {
    sym(&raw const __kernel_start)
}
pub fn image_end() -> u64 {
    sym(&raw const __kernel_end)
}
pub fn user_text() -> (u64, u64) {
    (sym(&raw const __user_start), sym(&raw const __user_end))
}
pub fn user_stack(slot: usize) -> (u64, u64) {
    let base = (&raw const USTACKS) as usize as u64 + slot as u64 * PAGE;
    (base, base + PAGE)
}
pub fn user_data_window() -> (u64, u64) {
    (
        sym(&raw const __user_data_start),
        sym(&raw const __user_data_end),
    )
}

/// Install a frame-backed ARMv7 second-level table for one process.
pub fn install_user_image_table(slot: usize, physical_address: u64) -> Result<(), &'static str> {
    if slot == 0
        || slot >= MAX_THREADS
        || !physical_address.is_multiple_of(PAGE)
        || physical_address > u32::MAX as u64
    {
        return Err("invalid user page-table frame");
    }
    let index = (USER_IMAGE_BASE / MIB) as usize;
    // SAFETY: caller holds the single-CPU kernel lock; the allocated frame is identity-mapped.
    unsafe {
        let pointers = &mut *(&raw mut USER_L2_PTRS);
        if !pointers[slot].is_null() {
            return Err("user page table already installed");
        }
        let table = physical_address as usize as *mut L2;
        core::ptr::write_bytes(table as *mut u8, 0, PAGE as usize);
        (*(&raw mut L1S))[slot].0[index] = pt32::table(physical_address as u32);
        pointers[slot] = table;
        asm!("dsb", "mcr p15, 0, {zero}, c8, c7, 0", "dsb", "isb",
            zero = in(reg) 0u32, options(nostack));
    }
    Ok(())
}

/// Unlink an empty frame-backed user table before releasing its ownership lease.
pub fn remove_user_image_table(slot: usize) -> Result<(), &'static str> {
    if slot == 0 || slot >= MAX_THREADS {
        return Err("invalid user address-space slot");
    }
    let index = (USER_IMAGE_BASE / MIB) as usize;
    // SAFETY: caller serializes edits and has already removed all leaf mappings.
    unsafe {
        let pointers = &mut *(&raw mut USER_L2_PTRS);
        let table = pointers[slot];
        if table.is_null() {
            return Ok(());
        }
        if (*table).0.iter().any(|entry| entry & 0b10 != 0) {
            return Err("cannot release a non-empty user page table");
        }
        (*(&raw mut L1S))[slot].0[index] = 0;
        pointers[slot] = core::ptr::null_mut();
        asm!("dsb", "mcr p15, 0, {zero}, c8, c7, 0", "dsb", "isb",
            zero = in(reg) 0u32, options(nostack));
    }
    Ok(())
}

/// Map one private user-image page in the fixed 1 MiB ELF window.
pub fn map_user_image_page(
    slot: usize,
    virtual_address: u64,
    physical_address: u64,
    kind: Kind,
) -> Result<(), &'static str> {
    if slot == 0
        || slot >= MAX_THREADS
        || virtual_address < USER_IMAGE_BASE
        || virtual_address >= USER_IMAGE_BASE + USER_IMAGE_PAGES as u64 * PAGE
        || !virtual_address.is_multiple_of(PAGE)
        || !physical_address.is_multiple_of(PAGE)
        || physical_address > u32::MAX as u64
    {
        return Err("invalid user ELF page mapping");
    }
    let index = ((virtual_address - USER_IMAGE_BASE) / PAGE) as usize;
    // SAFETY: caller serializes edits; the process owns the frame-backed table.
    unsafe {
        let table = (*(&raw const USER_L2_PTRS))[slot];
        if table.is_null() {
            return Err("user page table is not installed");
        }
        pt32::map_page(&mut (*table).0, index, physical_address, kind)
            .map_err(|_| "user ELF mapping rejected")?;
        invalidate_user_page(virtual_address);
    }
    Ok(())
}

/// Invalidate one ARMv7 translation after a page-table update.
fn invalidate_user_page(virtual_address: u64) {
    // SAFETY: caller serializes page-table mutation and invalidates the affected MVA.
    unsafe {
        asm!(
            "dsb",
            "mcr p15, 0, {va}, c8, c7, 1",
            "dsb",
            "isb",
            va = in(reg) virtual_address as u32,
            options(nostack)
        );
    }
}

/// Walk the process-private ELF window and return the translated physical address.
pub fn translate_user_image_address(slot: usize, virtual_address: u64) -> Option<u64> {
    if slot == 0
        || slot >= MAX_THREADS
        || virtual_address < USER_IMAGE_BASE
        || virtual_address >= USER_IMAGE_BASE + USER_IMAGE_PAGES as u64 * PAGE
    {
        return None;
    }
    let index = ((virtual_address - USER_IMAGE_BASE) / PAGE) as usize;
    // SAFETY: page-table reads are serialized with updates by the kernel lock.
    let table = unsafe { (*(&raw const USER_L2_PTRS))[slot] };
    if table.is_null() {
        return None;
    }
    pt32::walk_page(unsafe { &(*table).0 }, index, virtual_address & (PAGE - 1)).ok()
}

/// Validate every page and PL0 permission for a user buffer in the active process space.
pub fn user_range_access_ok(slot: usize, address: u64, length: u64, write: bool) -> bool {
    if slot == 0 || slot >= MAX_THREADS || length == 0 {
        return false;
    }
    let Some(end) = address.checked_add(length) else {
        return false;
    };
    let dynamic_root = crate::kernel::address_space_root(slot);
    let mut page = address & !(PAGE - 1);
    let last = (end - 1) & !(PAGE - 1);
    loop {
        let descriptor = if let Some(root) = dynamic_root {
            // Walk the managed short-descriptor root. Section mappings are never
            // accepted as user pages; user memory must be represented by small pages.
            let l1 = unsafe { *((root as *const u32).add(((page >> 20) & 0xfff) as usize)) };
            if l1 & 0b11 != 0b01 {
                return false;
            }
            let l2_table = (l1 & 0xffff_fc00) as *const u32;
            unsafe { *l2_table.add(((page >> 12) & 0xff) as usize) as u64 }
        } else if (USER_IMAGE_BASE..USER_IMAGE_BASE + USER_IMAGE_PAGES as u64 * PAGE)
            .contains(&page)
        {
            let index = ((page - USER_IMAGE_BASE) / PAGE) as usize;
            // SAFETY: the kernel serializes address-space mutation and copy validation.
            let table = unsafe { (*(&raw const USER_L2_PTRS))[slot] };
            if table.is_null() {
                return false;
            }
            unsafe { (*table).0[index] as u64 }
        } else if (RAM_BASE..RAM_BASE + MIB).contains(&page) {
            let index = ((page - RAM_BASE) / PAGE) as usize;
            // SAFETY: the kernel serializes address-space mutation and copy validation.
            unsafe { (*(&raw const L2S))[slot].0[index] as u64 }
        } else {
            return false;
        };
        if !pt32::permits(descriptor as u32, write) {
            return false;
        }
        if page == last {
            return true;
        }
        let Some(next) = page.checked_add(PAGE) else {
            return false;
        };
        page = next;
    }
}

/// Remove one user ELF mapping before its backing frame can be reclaimed.
pub fn unmap_user_image_page(slot: usize, virtual_address: u64) -> Result<u64, &'static str> {
    if slot == 0
        || slot >= MAX_THREADS
        || virtual_address < USER_IMAGE_BASE
        || virtual_address >= USER_IMAGE_BASE + USER_IMAGE_PAGES as u64 * PAGE
        || !virtual_address.is_multiple_of(PAGE)
    {
        return Err("invalid user ELF unmap");
    }
    let index = ((virtual_address - USER_IMAGE_BASE) / PAGE) as usize;
    // SAFETY: caller serializes page-table edits with IRQs masked.
    unsafe {
        let table = (*(&raw const USER_L2_PTRS))[slot];
        if table.is_null() {
            return Err("user page table is not installed");
        }
        let physical =
            pt32::unmap_page(&mut (*table).0, index).map_err(|_| "user ELF page is not mapped")?;
        invalidate_user_page(virtual_address);
        Ok(physical as u64)
    }
}

/// Change permissions without changing the physical frame.
pub fn protect_user_image_page(
    slot: usize,
    virtual_address: u64,
    kind: Kind,
) -> Result<(), &'static str> {
    if slot == 0
        || slot >= MAX_THREADS
        || virtual_address < USER_IMAGE_BASE
        || virtual_address >= USER_IMAGE_BASE + USER_IMAGE_PAGES as u64 * PAGE
        || !virtual_address.is_multiple_of(PAGE)
    {
        return Err("invalid user ELF protection update");
    }
    let index = ((virtual_address - USER_IMAGE_BASE) / PAGE) as usize;
    // SAFETY: caller serializes page-table edits with IRQs masked.
    unsafe {
        let table = (*(&raw const USER_L2_PTRS))[slot];
        if table.is_null() {
            return Err("user page table is not installed");
        }
        pt32::protect_page(&mut (*table).0, index, kind)
            .map_err(|_| "user ELF page is not mapped")?;
        invalidate_user_page(virtual_address);
    }
    Ok(())
}

/// Remove all user ELF mappings for a slot before its backing frames are reclaimed.
pub fn clear_user_image(slot: usize) -> Result<(), &'static str> {
    if slot == 0 || slot >= MAX_THREADS {
        return Err("invalid user address-space slot");
    }
    // SAFETY: caller serializes page-table edits with IRQs masked.
    unsafe {
        let table = (*(&raw const USER_L2_PTRS))[slot];
        if !table.is_null() {
            (*table).0.fill(0);
        }
        asm!("dsb", "mcr p15, 0, {zero}, c8, c7, 0", "dsb", "isb",
            zero = in(reg) 0u32, options(nostack));
    }
    Ok(())
}

pub fn map_user_data(slot: usize, enabled: bool) -> Result<(), &'static str> {
    if slot == 0 || slot >= MAX_THREADS {
        return Err("invalid user address-space slot");
    }
    let (base, end) = user_data_window();
    if end - base != PAGE || base < RAM_BASE || base >= RAM_BASE + MIB {
        return Err("user data window is outside the mapped page-table region");
    }
    let index = ((base - RAM_BASE) / PAGE) as usize;
    // SAFETY: the caller is operating on the current process's address space with IRQs masked.
    unsafe {
        let backing = core::ptr::addr_of_mut!(UDATA.0[slot]) as *mut u8;
        let l2s = &mut *(&raw mut L2S);
        if enabled {
            core::ptr::write_bytes(backing, 0, PAGE as usize);
            l2s[slot].0[index] = pt32::small_page(backing as usize as u32, Kind::UserData);
        } else {
            l2s[slot].0[index] = 0;
        }
        asm!("dsb", "mcr p15, 0, {zero}, c8, c7, 0", "dsb", "isb",
             zero = in(reg) 0u32, options(nostack));
        if !enabled {
            core::ptr::write_bytes(backing, 0, PAGE as usize);
        }
    }
    Ok(())
}

/// Seed a managed 16-KiB root with the established kernel section mappings.
/// The user ELF section is cleared so the managed engine can allocate its coarse table.
pub fn seed_user_address_space(slot: usize, root_physical: u64) -> Result<(), &'static str> {
    if slot == 0
        || slot >= MAX_THREADS
        || !root_physical.is_multiple_of(16 * 1024)
        || root_physical > u32::MAX as u64
    {
        return Err("invalid managed ARMv7-A root");
    }
    // SAFETY: caller owns the new aligned root run; the source slot is inactive and stable.
    unsafe {
        let source = (*(&raw const L1S))[slot].0.as_ptr();
        let destination = root_physical as usize as *mut u32;
        core::ptr::copy_nonoverlapping(source, destination, 4096);
        let user_l1_index = ((nebula_core::elf::USER_MIN >> 20) & 0xfff) as usize;
        core::ptr::write_volatile(destination.add(user_l1_index), 0);
        (*(&raw mut USER_L2_PTRS))[slot] = core::ptr::null_mut();
    }
    Ok(())
}

/// TTBR0 value: inner/outer write-back write-allocate, shareable table walks.
fn ttbr(n: usize) -> u32 {
    // SAFETY: only takes the address of a static fallback root.
    let static_root = unsafe { (&raw const L1S[n]) as usize as u32 };
    let p = crate::kernel::address_space_root(n)
        .map(|root| root as u32)
        .unwrap_or(static_root);
    p | 0x4a
}

/// Identity-map complete usable RAM sections only. Reserved overlays and bank gaps
/// are left unmapped; the boot section uses 4 KiB leaves for fine-grained permissions.
fn range_contains32(regions: &[(u64, u64)], base: u64, size: u64) -> bool {
    let Some(end) = base.checked_add(size) else {
        return false;
    };
    regions.iter().any(|&(start, len)| {
        start
            .checked_add(len)
            .is_some_and(|region_end| start <= base && end <= region_end)
    })
}

fn range_overlaps32(regions: &[(u64, u64)], base: u64, size: u64) -> bool {
    let Some(end) = base.checked_add(size) else {
        return true;
    };
    regions.iter().any(|&(start, len)| {
        start
            .checked_add(len)
            .is_none_or(|region_end| base < region_end && start < end)
    })
}

/// Allocate a coarse-table frame only from RAM already reachable through the
/// current identity map. The first boot section is fine-mapped; later candidates
/// must be wholly covered by usable RAM and free of reserved overlays.
fn allocate_granular_table(
    pool: &mut FramePool<'_>,
    banks: &[(u64, u64)],
    reserved: &[(u64, u64)],
    safe_start: u64,
) -> Option<FrameLease> {
    let first_end = RAM_BASE.checked_add(MIB)?;
    if let Some(lease) = pool.alloc_owned_in_range(GRANULAR_TABLE_OWNER, safe_start, first_end) {
        return Some(lease);
    }
    let aperture_end = RAM_BASE.checked_add(MAX_RAM)?;
    let mut base = first_end;
    while base < aperture_end {
        if range_contains32(banks, base, MIB)
            && !range_overlaps32(reserved, base, MIB)
            && !(base < nebula_core::elf::USER_MAX && nebula_core::elf::USER_MIN < base + MIB)
        {
            if let Some(lease) = pool.alloc_owned_in_range(GRANULAR_TABLE_OWNER, base, base + MIB) {
                return Some(lease);
            }
        }
        base = base.checked_add(MIB)?;
    }
    None
}

/// Replace quarantined partial 1-MiB sections with 4-KiB identity mappings.
/// Coarse tables are allocated from already mapped sections and their leases are
/// retained for the lifetime of the kernel page tables.
pub fn install_granular_ram_mappings(
    pool: &mut FramePool<'_>,
    banks: &[(u64, u64)],
    reserved: &[(u64, u64)],
    safe_start: u64,
) -> Result<(usize, usize), &'static str> {
    let aperture_end = RAM_BASE
        .checked_add(MAX_RAM)
        .ok_or("RAM aperture overflow")?;
    let mut tables = 0usize;
    let mut pages = 0usize;
    let mut probe_range = None;
    let mut base = RAM_BASE.checked_add(MIB).ok_or("RAM section overflow")?;
    while base < aperture_end {
        let section_end = base.checked_add(MIB).ok_or("RAM section overflow")?;
        let user_overlap =
            base < nebula_core::elf::USER_MAX && nebula_core::elf::USER_MIN < section_end;
        if !user_overlap
            && (!range_contains32(banks, base, MIB) || range_overlaps32(reserved, base, MIB))
        {
            let mut usable_pages = 0usize;
            for index in 0..(MIB / PAGE) as usize {
                let physical = base + index as u64 * PAGE;
                if range_contains32(banks, physical, PAGE)
                    && !range_overlaps32(reserved, physical, PAGE)
                {
                    usable_pages += 1;
                }
            }
            if usable_pages != 0 {
                if tables == MAX_GRANULAR_TABLES {
                    return Err("granular RAM coarse-table capacity exceeded");
                }
                let lease = allocate_granular_table(pool, banks, reserved, safe_start)
                    .ok_or("no mapped RAM available for granular coarse table")?;
                let table = lease.address as usize as *mut u32;
                // SAFETY: lease owns one 4-KiB frame selected from an already mapped range.
                unsafe {
                    core::ptr::write_bytes(table.cast::<u8>(), 0, PAGE as usize);
                    for index in 0..(MIB / PAGE) as usize {
                        let physical = base + index as u64 * PAGE;
                        if range_contains32(banks, physical, PAGE)
                            && !range_overlaps32(reserved, physical, PAGE)
                        {
                            core::ptr::write_volatile(
                                table.add(index),
                                pt32::small_page(physical as u32, Kind::Data),
                            );
                        }
                    }
                    let leases = &mut *(&raw mut GRANULAR_TABLE_LEASES);
                    leases[tables] = Some(lease);
                    let l1_index = ((base >> 20) & 0xfff) as usize;
                    let roots = &mut *(&raw mut L1S);
                    for root in roots.iter_mut() {
                        if root.0[l1_index] != 0 {
                            return Err("granular RAM mapping conflicts with existing section");
                        }
                        root.0[l1_index] = pt32::table(lease.address as u32);
                    }
                }
                tables += 1;
                pages += usable_pages;
                if probe_range.is_none() {
                    probe_range = Some((base, section_end));
                }
            }
        }
        base = section_end;
    }
    // SAFETY: all new descriptors are published before any process can run.
    unsafe {
        core::arch::asm!(
            "dsb ishst",
            "mcr p15, 0, {zero}, c8, c7, 0",
            "dsb ish",
            "isb",
            zero = in(reg) 0u32,
            options(nostack)
        );
    }
    if let Some((start, end)) = probe_range {
        let probe = pool
            .alloc_owned_in_range(GRANULAR_TABLE_OWNER, start, end)
            .ok_or("granular RAM mapping probe could not allocate a page")?;
        let pointer = probe.address as usize as *mut u8;
        // SAFETY: the newly allocated probe page must be reachable through the
        // granular identity map before the allocator may return it to normal use.
        unsafe {
            core::ptr::write_volatile(pointer, 0xa5);
        }
        let observed = unsafe { core::ptr::read_volatile(pointer) };
        unsafe {
            core::ptr::write_volatile(pointer, 0);
        }
        pool.release_lease(GRANULAR_TABLE_OWNER, probe)
            .map_err(|_| "granular RAM mapping probe lease release failed")?;
        if observed != 0xa5 {
            return Err("granular RAM identity-map probe failed");
        }
    }
    Ok((tables, pages))
}

pub fn mmu_enable(banks: &[(u64, u64)], reserved: &[(u64, u64)]) -> Result<u64, &'static str> {
    if banks.is_empty() {
        return Err("no usable RAM banks");
    }
    let aperture_end = RAM_BASE
        .checked_add(MAX_RAM)
        .ok_or("RAM aperture overflow")?;
    let mut highest = RAM_BASE;
    for &(base, size) in banks {
        let end = base.checked_add(size).ok_or("RAM bank overflow")?;
        if size == 0 || base < RAM_BASE || end > aperture_end || end > u32::MAX as u64 + 1 {
            return Err("RAM bank outside ARMv7 supported identity-map aperture");
        }
        highest = highest.max(end);
    }
    if !range_contains32(banks, RAM_BASE, PAGE) {
        return Err("kernel boot RAM does not include the image base");
    }
    let mapped = highest - RAM_BASE;
    let (ts, te) = (sym(&raw const __text_start), sym(&raw const __text_end));
    let (rs, re) = (sym(&raw const __rodata_start), sym(&raw const __rodata_end));
    let (us, ue) = user_text();
    let (uds, ude) = user_data_window();
    // SAFETY: single-CPU early boot, MMU off, tables not yet visible to hardware.
    unsafe {
        let l1s = &mut *(&raw mut L1S);
        let l2s = &mut *(&raw mut L2S);
        for n in 0..MAX_THREADS {
            let l2 = &mut l2s[n].0;
            for (i, entry) in l1s[n].0.iter_mut().enumerate() {
                let base = i as u64 * MIB;
                let user_window = base == USER_IMAGE_BASE;
                *entry = if base < RAM_BASE {
                    pt32::section(base as u32, Kind::Device)
                } else if user_window {
                    0
                } else if base == RAM_BASE {
                    pt32::table(l2.as_ptr() as usize as u32)
                } else if range_contains32(banks, base, MIB)
                    && !range_overlaps32(reserved, base, MIB)
                {
                    pt32::section(base as u32, Kind::Data)
                } else {
                    0
                };
            }
            let own = user_stack(n).0;
            for (p, entry) in l2.iter_mut().enumerate() {
                let pa = RAM_BASE + p as u64 * PAGE;
                if !range_contains32(banks, pa, PAGE)
                    || range_overlaps32(reserved, pa, PAGE)
                    || (pa >= uds && pa < ude && n != 0)
                {
                    *entry = 0;
                    continue;
                }
                let kind = if pa >= ts && pa < te {
                    Kind::Text
                } else if pa >= rs && pa < re {
                    Kind::Rodata
                } else if pa >= us && pa < ue {
                    Kind::UserText
                } else if n != 0 && pa == own {
                    Kind::UserData
                } else {
                    Kind::Data
                };
                *entry = pt32::small_page(pa as u32, kind);
            }
        }
        asm!(
            "dsb",
            "mcr p15, 0, {zero}, c2, c0, 2",
            "mcr p15, 0, {ttbr}, c2, c0, 0",
            "mcr p15, 0, {dacr}, c3, c0, 0",
            "mcr p15, 0, {zero}, c8, c7, 0",
            "mcr p15, 0, {zero}, c7, c5, 0",
            "mcr p15, 0, {zero}, c7, c5, 6",
            "dsb",
            "isb",
            "mrc p15, 0, {t}, c1, c0, 0",
            "orr {t}, {t}, {bits}",
            "mcr p15, 0, {t}, c1, c0, 0",
            "isb",
            zero = in(reg) 0u32,
            ttbr = in(reg) ttbr(0),
            dacr = in(reg) 1u32,
            bits = in(reg) (1u32 | 1 << 2 | 1 << 11 | 1 << 12 | 1 << 19 | 1 << 20),
            t = out(reg) _,
            options(nostack)
        );
    }
    Ok(mapped)
}

/// Switch to thread slot `n`'s address space and clear the PL0-writable thread register.
pub fn activate(n: usize) {
    // SAFETY: tables are immutable after mmu_enable; every space maps the kernel identically.
    unsafe {
        asm!("dsb", "mcr p15, 0, {t}, c2, c0, 0", "isb",
             "mcr p15, 0, {z}, c8, c7, 0", "mcr p15, 0, {z}, c7, c5, 6", "dsb", "isb",
             "mcr p15, 0, {z}, c13, c0, 2",
             t = in(reg) ttbr(n), z = in(reg) 0u32, options(nostack));
    }
}
