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
const USER_STACK_BASE: u64 = 0xcfff_d000;
const USER_DATA_BASE: u64 = 0xd000_1000;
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
    /// Re-execute a blocked syscall when its awaited event becomes available.
    pub fn retry_syscall(&mut self) {
        self.pc = self.pc.wrapping_sub(4);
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

const MAX_HIGH_MMIO_L2: usize = 64;
const MAX_HIGH_MMIO_PAGES: usize = 4096;
const HIGH_MMIO_FIRST_GB: u64 = RAM_BASE + (2 << 30);
#[repr(C, align(1024))]
#[derive(Clone, Copy)]
struct HighMmioL2([u32; 256]);
const EMPTY_HIGH_MMIO_L2: HighMmioL2 = HighMmioL2([0; 256]);
static mut HIGH_MMIO_L2: [HighMmioL2; MAX_HIGH_MMIO_L2] = [EMPTY_HIGH_MMIO_L2; MAX_HIGH_MMIO_L2];
static mut HIGH_MMIO_L2_SECTIONS: [u16; MAX_HIGH_MMIO_L2] = [u16::MAX; MAX_HIGH_MMIO_L2];

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __user_start: u8;
    static __user_end: u8;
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
/// One-page user stack in a private virtual region; the preceding page is a guard.
pub fn user_stack(_slot: usize) -> (u64, u64) {
    (USER_STACK_BASE, USER_STACK_BASE + 4 * PAGE)
}
/// One-page private user-data mapping in the managed process address space.
pub fn user_data_window() -> (u64, u64) {
    (USER_DATA_BASE, USER_DATA_BASE + PAGE)
}

/// Validate every page and PL0 permission using the process's managed translation root.
pub fn user_range_access_ok(slot: usize, address: u64, length: u64, write: bool) -> bool {
    if slot == 0 || slot >= MAX_THREADS || length == 0 {
        return false;
    }
    let Some(end) = address.checked_add(length) else {
        return false;
    };
    let Some(root) = crate::kernel::address_space_root(slot) else {
        return false;
    };
    let mut page = address & !(PAGE - 1);
    let last = (end - 1) & !(PAGE - 1);
    loop {
        let l1 = unsafe { *((root as *const u32).add(((page >> 20) & 0xfff) as usize)) };
        if l1 & 0b11 != 0b01 {
            return false;
        }
        let l2_table = (l1 & 0xffff_fc00) as *const u32;
        let descriptor = unsafe { *l2_table.add(((page >> 12) & 0xff) as usize) };
        if !pt32::permits(descriptor, write) {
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

fn install_high_mmio(
    roots: &mut [L1; MAX_THREADS],
    regions: &[(u64, u64)],
    banks: &[(u64, u64)],
    reserved: &[(u64, u64)],
) -> Result<(), &'static str> {
    let tables = unsafe { &mut *(&raw mut HIGH_MMIO_L2) };
    let sections = unsafe { &mut *(&raw mut HIGH_MMIO_L2_SECTIONS) };
    let mut used = 0usize;
    let mut mapped_pages = 0usize;
    for &(base, size) in regions {
        let end = base.checked_add(size).ok_or("MMIO range overflow")?;
        if size == 0 {
            return Err("empty MMIO range");
        }
        if end <= RAM_BASE {
            continue;
        }
        if base < HIGH_MMIO_FIRST_GB || end > (1u64 << 32) {
            return Err("ARMv7-A high MMIO must be wholly inside the unmapped 3-4 GiB window");
        }
        let mut page = base & !(PAGE - 1);
        let end_page = end
            .checked_add(PAGE - 1)
            .ok_or("MMIO page alignment overflow")?
            & !(PAGE - 1);
        if end_page > (1u64 << 32) || end_page <= page {
            return Err("MMIO page range exceeds ARMv7-A address width");
        }
        while page < end_page {
            mapped_pages += 1;
            if mapped_pages > MAX_HIGH_MMIO_PAGES {
                return Err("ARMv7-A high MMIO page capacity exceeded");
            }
            if range_overlaps32(banks, page, PAGE) || range_overlaps32(reserved, page, PAGE) {
                return Err("page-rounded ARMv7-A high MMIO overlaps RAM or reserved memory");
            }
            let section = (page >> 20) as usize;
            if section < 3072 || section >= 4096 {
                return Err("ARMv7-A high MMIO section index is invalid");
            }
            let slot = match sections[..used].iter().position(|&v| v == section as u16) {
                Some(index) => index,
                None => {
                    if used == MAX_HIGH_MMIO_L2 {
                        return Err("ARMv7-A high MMIO coarse-table capacity exceeded");
                    }
                    if roots[0].0[section] != 0 {
                        return Err("ARMv7-A high MMIO conflicts with an existing section");
                    }
                    let index = used;
                    sections[index] = section as u16;
                    used += 1;
                    for root in roots.iter_mut() {
                        if root.0[section] != 0 {
                            return Err("ARMv7-A high MMIO root differs across address spaces");
                        }
                        root.0[section] = pt32::table(tables[index].0.as_ptr() as usize as u32);
                    }
                    index
                }
            };
            let page_index = ((page >> 12) & 0xff) as usize;
            if tables[slot].0[page_index] != 0 {
                return Err("overlapping ARMv7-A high MMIO page mappings");
            }
            tables[slot].0[page_index] = pt32::small_page(page as u32, Kind::Device);
            page = page
                .checked_add(PAGE)
                .ok_or("MMIO page iteration overflow")?;
        }
    }
    Ok(())
}

fn qualify_high_mmio_mapper(roots: &mut [L1; MAX_THREADS]) -> Result<(), &'static str> {
    if install_high_mmio(roots, &[(RAM_BASE + PAGE, PAGE)], &[], &[]).is_ok() {
        return Err("ARMv7-A high MMIO mapper accepted a window inside the RAM aperture");
    }
    install_high_mmio(roots, &[(HIGH_MMIO_FIRST_GB, PAGE)], &[], &[])?;

    let descriptor = roots[0].0[3072];
    if descriptor & 0b11 != 0b01 {
        return Err("ARMv7-A high MMIO mapper self-test did not install a coarse table");
    }
    let table = (descriptor & 0xffff_fc00) as *const u32;
    // SAFETY: the self-test just installed a static coarse table at this descriptor.
    let leaf = unsafe { *table };
    if leaf != pt32::small_page(HIGH_MMIO_FIRST_GB as u32, Kind::Device) {
        return Err("ARMv7-A high MMIO mapper self-test produced an invalid Device page");
    }
    if install_high_mmio(roots, &[(HIGH_MMIO_FIRST_GB, PAGE)], &[], &[]).is_ok() {
        return Err("ARMv7-A high MMIO mapper accepted a duplicate page");
    }

    for root in roots.iter_mut() {
        root.0[3072] = 0;
    }
    // SAFETY: the temporary self-test mapping has been detached from every root.
    unsafe {
        core::ptr::write_bytes(
            (&raw mut HIGH_MMIO_L2).cast::<HighMmioL2>(),
            0,
            MAX_HIGH_MMIO_L2,
        );
        (&mut *(&raw mut HIGH_MMIO_L2_SECTIONS)).fill(u16::MAX);
    }
    Ok(())
}

pub fn mmu_enable(
    banks: &[(u64, u64)],
    reserved: &[(u64, u64)],
    mmio: &[(u64, u64)],
) -> Result<u64, &'static str> {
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
            for (p, entry) in l2.iter_mut().enumerate() {
                let pa = RAM_BASE + p as u64 * PAGE;
                if !range_contains32(banks, pa, PAGE) || range_overlaps32(reserved, pa, PAGE) {
                    *entry = 0;
                    continue;
                }
                let kind = if pa >= ts && pa < te {
                    Kind::Text
                } else if pa >= rs && pa < re {
                    Kind::Rodata
                } else if pa >= us && pa < ue {
                    Kind::UserText
                } else {
                    Kind::Data
                };
                *entry = pt32::small_page(pa as u32, kind);
            }
        }
        qualify_high_mmio_mapper(l1s)?;
        install_high_mmio(l1s, mmio, banks, reserved)?;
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
