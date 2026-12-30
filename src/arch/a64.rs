//! AArch64 layer: trap frame, MMU with one address space per thread slot, timer, PSCI.
use crate::kernel::{Event, FaultKind};
use crate::virt::RAM_BASE;
use core::arch::{asm, global_asm};
use nebula_core::fdt::PsciConduit;
use nebula_core::frame_pool::{FrameLease, FramePool};
use nebula_core::pt::{self, Kind};
use nebula_core::sched::MAX_THREADS;

global_asm!(include_str!("a64_boot.S"));
global_asm!(include_str!("a64_user.S"));
global_asm!(
    r#"
    .section .text.uaccess, "ax"
    .balign 16
    .global __uaccess_copy_from_start
    .global __uaccess_copy_from_fixup
    .global __uaccess_copy_from_end
__uaccess_copy_from_start:
    mov x3, xzr
.Luaccess_from_loop:
    cmp x3, x2
    b.hs .Luaccess_from_done
    ldrb w4, [x1, x3]
    strb w4, [x0, x3]
    add x3, x3, #1
    b .Luaccess_from_loop
.Luaccess_from_done:
    mov x0, x3
    ret
__uaccess_copy_from_fixup:
    mov x0, x3
    ret
__uaccess_copy_from_end:

    .balign 16
    .global __uaccess_copy_to_start
    .global __uaccess_copy_to_fixup
    .global __uaccess_copy_to_end
__uaccess_copy_to_start:
    mov x3, xzr
.Luaccess_to_loop:
    cmp x3, x2
    b.hs .Luaccess_to_done
    ldrb w4, [x1, x3]
    strb w4, [x0, x3]
    add x3, x3, #1
    b .Luaccess_to_loop
.Luaccess_to_done:
    mov x0, x3
    ret
__uaccess_copy_to_fixup:
    mov x0, x3
    ret
__uaccess_copy_to_end:
    .previous
    "#,
);

pub const NAME: &str = "AArch64";
pub const FRAME_BYTES: usize = 288;
pub const MAX_RAM: u64 = 2 << 30;
pub const MMU_BLOCK_SIZE: u64 = 2 << 20;
const PAGE: u64 = 4096;
const USER_IMAGE_BASE: u64 = 0x6000_0000;
const USER_STACK_BASE: u64 = 0xcfff_d000;
const USER_DATA_BASE: u64 = 0xd000_1000;
const MAX_GRANULAR_TABLES: usize = 512;
const GRANULAR_TABLE_OWNER: u64 = u64::MAX - 31;
static mut GRANULAR_TABLE_LEASES: [Option<FrameLease>; MAX_GRANULAR_TABLES] =
    [None; MAX_GRANULAR_TABLES];

#[repr(C)]
pub struct Frame {
    x: [u64; 31],
    sp_el0: u64,
    elr: u64,
    spsr: u64,
}

impl Frame {
    /// Build the initial context. `user_sp` selects EL0; otherwise EL1h.
    pub fn init(&mut self, entry: usize, arg: usize, exit: usize, user_sp: Option<u64>) {
        self.x[0] = arg as u64;
        self.x[30] = exit as u64;
        self.elr = entry as u64;
        match user_sp {
            Some(sp) => {
                self.sp_el0 = sp;
                self.spsr = 0x0; // EL0t, interrupts enabled
            }
            None => self.spsr = 0x5, // EL1h, interrupts enabled
        }
    }
    pub fn program_counter(&self) -> u64 {
        self.elr
    }
    pub fn syscall_args(&self) -> (u64, u64, u64) {
        (self.x[8], self.x[0], self.x[1])
    }
    pub fn set_ret(&mut self, v: u64) {
        self.x[0] = v;
    }
    pub fn skip_instruction(&mut self) {
        self.elr += 4;
    }
    /// Re-execute a blocked syscall when its awaited event becomes available.
    pub fn retry_syscall(&mut self) {
        self.elr = self.elr.wrapping_sub(4);
    }
    pub fn return_to_caller(&mut self) {
        self.elr = self.x[30];
    }
    pub fn describe(&self) {
        kprintln!(
            "  ESR={:#x} ELR={:#x} FAR={:#x} SPSR={:#x}",
            esr(),
            self.elr,
            far(),
            self.spsr
        );
    }
}

unsafe extern "C" {
    fn __uaccess_copy_from_start(dst: *mut u8, src: *const u8, len: usize) -> usize;
    fn __uaccess_copy_to_start(dst: *mut u8, src: *const u8, len: usize) -> usize;
    static __uaccess_copy_from_end: u8;
    static __uaccess_copy_from_fixup: u8;
    static __uaccess_copy_to_end: u8;
    static __uaccess_copy_to_fixup: u8;
}

/// Copy at EL1 while allowing the synchronous abort handler to recover only faults
/// whose ELR lies inside these routines. Returns the successfully copied prefix length.
///
/// # Safety
/// The kernel destination/source pointer must be valid for len bytes.
pub unsafe fn copy_from_user(dst: *mut u8, src: *const u8, len: usize) -> usize {
    // SAFETY: the assembly routine uses only caller-clobbered registers and has a
    // dedicated exception fixup that returns the prefix count.
    unsafe { __uaccess_copy_from_start(dst, src, len) }
}

/// Copy into user memory with the same prefix-count and fault-fixup contract.
///
/// # Safety
/// The kernel source pointer must be valid for len bytes.
pub unsafe fn copy_to_user(dst: *mut u8, src: *const u8, len: usize) -> usize {
    // SAFETY: see copy_from_user.
    unsafe { __uaccess_copy_to_start(dst, src, len) }
}

/// Redirect an unexpected EL1 data abort from a copy loop to its local fixup.
unsafe fn recover_uaccess_fault(frame: &mut Frame) -> bool {
    let pc = frame.elr as usize;
    let from_start = __uaccess_copy_from_start as *const () as usize;
    let from_end = core::ptr::addr_of!(__uaccess_copy_from_end) as usize;
    let to_start = __uaccess_copy_to_start as *const () as usize;
    let to_end = core::ptr::addr_of!(__uaccess_copy_to_end) as usize;
    if (from_start..from_end).contains(&pc) {
        let expected = frame.x[1].checked_add(frame.x[3]);
        if expected != Some(far()) {
            return false;
        }
        frame.elr = core::ptr::addr_of!(__uaccess_copy_from_fixup) as u64;
        true
    } else if (to_start..to_end).contains(&pc) {
        let expected = frame.x[0].checked_add(frame.x[3]);
        if expected != Some(far()) {
            return false;
        }
        frame.elr = core::ptr::addr_of!(__uaccess_copy_to_fixup) as u64;
        true
    } else {
        false
    }
}

pub fn classify(slot: usize) -> (Event, bool) {
    let from_user = slot >= 8;
    let ev = match slot {
        5 | 9 => Event::Irq,
        4 | 8 => {
            let e = esr();
            let perm = e & 0x3c == 0x0c;
            match e >> 26 {
                0x15 => Event::Syscall,
                0x24 | 0x25 if perm => Event::Fault(FaultKind::PermData),
                0x20 | 0x21 if perm => Event::Fault(FaultKind::PermExec),
                _ => Event::Fault(FaultKind::Other),
            }
        }
        _ => Event::Fault(FaultKind::Other),
    };
    (ev, from_user)
}

#[unsafe(no_mangle)]
pub extern "C" fn trap_entry(f: *mut Frame, slot: usize) -> *mut Frame {
    let (ev, from_user) = classify(slot);
    // Unexpected faults in the two tiny copy loops are contained and reported as
    // a short copy. All other kernel faults retain the normal fatal-kernel path.
    if !from_user && matches!(&ev, Event::Fault(_)) {
        // SAFETY: f points to the exception frame saved by the vector stub.
        if unsafe { recover_uaccess_fault(&mut *f) } {
            return f;
        }
    }
    crate::kernel::on_trap(f, ev, from_user)
}

macro_rules! rdsys {
    ($name:ident, $reg:literal) => {
        pub fn $name() -> u64 {
            let v: u64;
            // SAFETY: read-only system register access at EL1.
            unsafe { asm!(concat!("mrs {0}, ", $reg), out(reg) v, options(nomem, nostack)) };
            v
        }
    };
}
rdsys!(esr, "esr_el1");
rdsys!(far, "far_el1");
rdsys!(sctlr, "sctlr_el1");
rdsys!(current_el, "CurrentEL");
rdsys!(timer_freq, "cntfrq_el0");

pub fn privilege() -> u64 {
    current_el() >> 2
}
pub fn required_features_ok() -> bool {
    let pfr0: u64;
    let mmfr0: u64;
    // SAFETY: architectural feature registers are read-only at EL1.
    unsafe {
        asm!("mrs {0}, id_aa64pfr0_el1", out(reg) pfr0, options(nomem, nostack));
        asm!("mrs {0}, id_aa64mmfr0_el1", out(reg) mmfr0, options(nomem, nostack));
    }
    let el1_aarch64 = (pfr0 >> 4) & 0xf;
    let physical_address_range = mmfr0 & 0xf;
    el1_aarch64 != 0 && physical_address_range <= 6 && timer_freq() >= 100
}

pub fn hardware_cpu_id() -> u64 {
    let value: u64;
    // SAFETY: MPIDR_EL1 is a read-only architectural CPU identity register.
    unsafe { asm!("mrs {0}, mpidr_el1", out(reg) value, options(nomem, nostack)) };
    value & 0x0000_00ff_00ff_ffff
}

pub fn protection_ok() -> bool {
    let want = 1 | 1 << 2 | 1 << 12 | 1 << 19; // M C I WXN
    sctlr() & want == want
}

pub fn counter() -> u64 {
    let v: u64;
    // SAFETY: read-only counter.
    unsafe { asm!("isb", "mrs {0}, cntpct_el0", out(reg) v, options(nomem, nostack)) };
    v
}

pub fn timer_arm(reload: u64) {
    // SAFETY: programs the EL1 physical timer: TVAL then ENABLE.
    unsafe {
        asm!("msr cntp_tval_el0, {0}", "msr cntp_ctl_el0, {1}", "isb",
             in(reg) reload, in(reg) 1u64, options(nomem, nostack));
    }
}

pub fn irq_save() -> usize {
    let d: usize;
    // SAFETY: masks IRQs; restored by irq_restore. Not nomem: acts as a compiler barrier.
    unsafe { asm!("mrs {0}, daif", "msr daifset, #2", out(reg) d, options(nostack)) };
    d
}

pub fn irq_restore(d: usize) {
    if d & 0x80 == 0 {
        // SAFETY: IRQs were enabled when irq_save ran.
        unsafe { asm!("msr daifclr, #2", options(nostack)) };
    }
}

pub fn enable_irqs() {
    // SAFETY: caller has finished the setup the handlers rely on.
    unsafe { asm!("msr daifclr, #2", options(nostack)) };
}

pub fn wfi() {
    // SAFETY: idle instruction.
    unsafe { asm!("wfi", options(nomem, nostack)) };
}

pub fn syscall(n: u64, a: u64) -> u64 {
    let r: u64;
    // SAFETY: SVC re-enters through the vector table; all registers are restored.
    unsafe { asm!("svc #0", in("x8") n, inlateout("x0") a => r, options(nostack)) };
    r
}

pub fn psci(c: PsciConduit, fid: u32) -> u32 {
    let mut r = fid as u64;
    // SAFETY: SMCCC call; clobber_abi covers registers the firmware may use.
    unsafe {
        match c {
            PsciConduit::Hvc => asm!("hvc #0", inout("x0") r, in("x1") 0u64, in("x2") 0u64,
                                     in("x3") 0u64, clobber_abi("C"), options(nostack)),
            PsciConduit::Smc => asm!("smc #0", inout("x0") r, in("x1") 0u64, in("x2") 0u64,
                                     in("x3") 0u64, clobber_abi("C"), options(nostack)),
            PsciConduit::Absent => return u32::MAX,
        }
    }
    r as u32
}

pub fn park() -> ! {
    loop {
        // SAFETY: park with interrupts masked.
        unsafe { asm!("msr daifset, #0xf", "wfe", options(nomem, nostack)) };
    }
}

// ---- MMU -----------------------------------------------------------------------------
#[repr(C, align(4096))]
#[derive(Clone, Copy)]
struct Table([u64; 512]);

/// Three levels per address space. Per-slot roots share kernel mappings and isolate
/// user mappings through managed address-space roots.
#[repr(C)]
#[derive(Clone, Copy)]
struct Space {
    l1: Table,
    l2: Table,
    l2_high: Table,
    l3: Table,
}
const EMPTY: Table = Table([0; 512]);
static mut SPACES: [Space; MAX_THREADS] = [Space {
    l1: EMPTY,
    l2: EMPTY,
    l2_high: EMPTY,
    l3: EMPTY,
}; MAX_THREADS];

// High MMIO is identity-mapped through shared kernel-only tables. The bounded
// pool avoids allocating page-table memory before the frame allocator is ready.
const MAX_HIGH_MMIO_L2: usize = 2;
const MAX_HIGH_MMIO_L3: usize = 4;
const MAX_HIGH_MMIO_PAGES: usize = 2048;
const HIGH_MMIO_FIRST_GB: u64 = RAM_BASE + (2 << 30);
#[repr(C, align(4096))]
#[derive(Clone, Copy)]
struct HighMmioTable([u64; 512]);
const EMPTY_HIGH_MMIO: HighMmioTable = HighMmioTable([0; 512]);
static mut HIGH_MMIO_L2: [HighMmioTable; MAX_HIGH_MMIO_L2] = [EMPTY_HIGH_MMIO; MAX_HIGH_MMIO_L2];
static mut HIGH_MMIO_L3: [HighMmioTable; MAX_HIGH_MMIO_L3] = [EMPTY_HIGH_MMIO; MAX_HIGH_MMIO_L3];
static mut HIGH_MMIO_L2_ROOTS: [u16; MAX_HIGH_MMIO_L2] = [u16::MAX; MAX_HIGH_MMIO_L2];
static mut HIGH_MMIO_L3_KEYS: [(u16, u16); MAX_HIGH_MMIO_L3] =
    [(u16::MAX, u16::MAX); MAX_HIGH_MMIO_L3];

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
    p as u64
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

/// Validate every page and EL0 permission using the process's managed translation root.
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
        let l0 = unsafe { *((root as *const u64).add(((page >> 30) & 0x1ff) as usize)) };
        if l0 & 0b11 != 0b11 {
            return false;
        }
        let l1_table = (l0 & pt::ADDR_MASK) as *const u64;
        let l1 = unsafe { *l1_table.add(((page >> 21) & 0x1ff) as usize) };
        if l1 & 0b11 != 0b11 {
            return false;
        }
        let l2_table = (l1 & pt::ADDR_MASK) as *const u64;
        let descriptor = unsafe { *l2_table.add(((page >> 12) & 0x1ff) as usize) };
        if !pt::permits(descriptor, write) {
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

/// Identity-map only complete usable RAM blocks. Reserved overlays and physical gaps
/// remain unmapped; the image's first 2 MiB and the private ELF window use leaf tables.
fn range_contains(regions: &[(u64, u64)], base: u64, size: u64) -> bool {
    let Some(end) = base.checked_add(size) else {
        return false;
    };
    regions.iter().any(|&(start, len)| {
        start
            .checked_add(len)
            .is_some_and(|region_end| start <= base && end <= region_end)
    })
}

fn range_overlaps(regions: &[(u64, u64)], base: u64, size: u64) -> bool {
    let Some(end) = base.checked_add(size) else {
        return true;
    };
    regions.iter().any(|&(start, len)| {
        start
            .checked_add(len)
            .is_none_or(|region_end| base < region_end && start < end)
    })
}

/// Allocate a page-table frame only from RAM already reachable through the
/// current identity map. The first boot granule is fine-mapped; later candidates
/// must be wholly covered by usable RAM and free of reserved overlays.
fn allocate_granular_table(
    pool: &mut FramePool<'_>,
    banks: &[(u64, u64)],
    reserved: &[(u64, u64)],
    safe_start: u64,
) -> Option<FrameLease> {
    let first_end = RAM_BASE.checked_add(MMU_BLOCK_SIZE)?;
    if let Some(lease) = pool.alloc_owned_in_range(GRANULAR_TABLE_OWNER, safe_start, first_end) {
        return Some(lease);
    }
    let aperture_end = RAM_BASE.checked_add(MAX_RAM)?;
    let mut base = first_end;
    while base < aperture_end {
        if range_contains(banks, base, MMU_BLOCK_SIZE)
            && !range_overlaps(reserved, base, MMU_BLOCK_SIZE)
            && !(base < nebula_core::elf::USER_MAX
                && nebula_core::elf::USER_MIN < base + MMU_BLOCK_SIZE)
        {
            if let Some(lease) =
                pool.alloc_owned_in_range(GRANULAR_TABLE_OWNER, base, base + MMU_BLOCK_SIZE)
            {
                return Some(lease);
            }
        }
        base = base.checked_add(MMU_BLOCK_SIZE)?;
    }
    None
}

/// Replace quarantined partial 2-MiB blocks with 4-KiB identity mappings.
/// Each table is allocated from an already mapped block and its lease is retained
/// for the lifetime of the kernel page tables.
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
    let mut base = RAM_BASE
        .checked_add(MMU_BLOCK_SIZE)
        .ok_or("RAM block overflow")?;
    while base < aperture_end {
        let block_end = base
            .checked_add(MMU_BLOCK_SIZE)
            .ok_or("RAM block overflow")?;
        let user_overlap =
            base < nebula_core::elf::USER_MAX && nebula_core::elf::USER_MIN < block_end;
        if !user_overlap
            && (!range_contains(banks, base, MMU_BLOCK_SIZE)
                || range_overlaps(reserved, base, MMU_BLOCK_SIZE))
        {
            let mut usable_pages = 0usize;
            for index in 0..(MMU_BLOCK_SIZE / PAGE) as usize {
                let physical = base + index as u64 * PAGE;
                if range_contains(banks, physical, PAGE)
                    && !range_overlaps(reserved, physical, PAGE)
                {
                    usable_pages += 1;
                }
            }
            if usable_pages != 0 {
                if tables == MAX_GRANULAR_TABLES {
                    return Err("granular RAM page-table capacity exceeded");
                }
                let lease = allocate_granular_table(pool, banks, reserved, safe_start)
                    .ok_or("no mapped RAM available for granular page table")?;
                let table = lease.address as usize as *mut u64;
                // SAFETY: lease owns one 4-KiB frame selected from an already mapped range.
                unsafe {
                    core::ptr::write_bytes(table.cast::<u8>(), 0, PAGE as usize);
                    for index in 0..(MMU_BLOCK_SIZE / PAGE) as usize {
                        let physical = base + index as u64 * PAGE;
                        if range_contains(banks, physical, PAGE)
                            && !range_overlaps(reserved, physical, PAGE)
                        {
                            core::ptr::write_volatile(
                                table.add(index),
                                pt::page_desc(physical, Kind::Data),
                            );
                        }
                    }
                    let leases = &mut *(&raw mut GRANULAR_TABLE_LEASES);
                    leases[tables] = Some(lease);
                    let l2_index;
                    let high;
                    if base < RAM_BASE + (1 << 30) {
                        l2_index = ((base - RAM_BASE) / MMU_BLOCK_SIZE) as usize;
                        high = false;
                    } else {
                        l2_index = ((base - (RAM_BASE + (1 << 30))) / MMU_BLOCK_SIZE) as usize;
                        high = true;
                    }
                    let spaces = &mut *(&raw mut SPACES);
                    for space in spaces.iter_mut() {
                        let entry = if high {
                            &mut space.l2_high.0[l2_index]
                        } else {
                            &mut space.l2.0[l2_index]
                        };
                        if *entry != 0 {
                            return Err("granular RAM mapping conflicts with existing block");
                        }
                        *entry = pt::table_desc(lease.address);
                    }
                }
                tables += 1;
                pages += usable_pages;
                if probe_range.is_none() {
                    probe_range = Some((base, block_end));
                }
            }
        }
        base = block_end;
    }
    // SAFETY: all new descriptors are published before any process can run.
    unsafe {
        core::arch::asm!(
            "dsb ishst",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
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
    spaces: &mut [Space; MAX_THREADS],
    regions: &[(u64, u64)],
    banks: &[(u64, u64)],
    reserved: &[(u64, u64)],
) -> Result<(), &'static str> {
    let l2_tables = unsafe { &mut *(&raw mut HIGH_MMIO_L2) };
    let l3_tables = unsafe { &mut *(&raw mut HIGH_MMIO_L3) };
    let l2_roots = unsafe { &mut *(&raw mut HIGH_MMIO_L2_ROOTS) };
    let l3_keys = unsafe { &mut *(&raw mut HIGH_MMIO_L3_KEYS) };
    let mut l2_used = 0usize;
    let mut l3_used = 0usize;
    let mut mapped_pages = 0usize;

    for &(base, size) in regions {
        let end = base.checked_add(size).ok_or("MMIO range overflow")?;
        if size == 0 {
            return Err("empty MMIO range");
        }
        if end <= RAM_BASE {
            continue; // Already covered by the early low-MMIO Device mapping.
        }
        if base < HIGH_MMIO_FIRST_GB {
            return Err("MMIO range crosses or enters the reserved RAM identity-map aperture");
        }
        let start_page = base & !(PAGE - 1);
        let end_page = end
            .checked_add(PAGE - 1)
            .ok_or("MMIO page alignment overflow")?
            & !(PAGE - 1);
        if end_page > (1u64 << 39) || end_page <= start_page {
            return Err("MMIO range exceeds the AArch64 identity-map address width");
        }

        let mut page = start_page;
        while page < end_page {
            mapped_pages += 1;
            if mapped_pages > MAX_HIGH_MMIO_PAGES {
                return Err("high MMIO page capacity exceeded");
            }
            if range_overlaps(banks, page, PAGE) || range_overlaps(reserved, page, PAGE) {
                return Err("page-rounded high MMIO overlaps RAM or reserved memory");
            }
            let root_index = (page >> 30) as usize;
            if root_index < 3 || root_index >= 512 {
                return Err("high MMIO root index is outside the supported range");
            }
            let root_key = root_index as u16;
            let l2_slot = match l2_roots[..l2_used].iter().position(|&v| v == root_key) {
                Some(index) => index,
                None => {
                    if l2_used == MAX_HIGH_MMIO_L2 {
                        return Err("high MMIO root-table capacity exceeded");
                    }
                    if spaces[0].l1.0[root_index] != 0 {
                        return Err("high MMIO conflicts with an existing root mapping");
                    }
                    let index = l2_used;
                    l2_roots[index] = root_key;
                    l2_used += 1;
                    for space in spaces.iter_mut() {
                        space.l1.0[root_index] = pt::table_desc(l2_tables[index].0.as_ptr() as u64);
                    }
                    index
                }
            };
            let l2_index = ((page >> 21) & 0x1ff) as usize;
            let key = (root_key, l2_index as u16);
            let l3_slot = match l3_keys[..l3_used].iter().position(|&v| v == key) {
                Some(index) => index,
                None => {
                    if l3_used == MAX_HIGH_MMIO_L3 {
                        return Err("high MMIO leaf-table capacity exceeded");
                    }
                    if l2_tables[l2_slot].0[l2_index] != 0 {
                        return Err("high MMIO conflicts with an existing block mapping");
                    }
                    let index = l3_used;
                    l3_keys[index] = key;
                    l3_used += 1;
                    l2_tables[l2_slot].0[l2_index] =
                        pt::table_desc(l3_tables[index].0.as_ptr() as u64);
                    index
                }
            };
            let page_index = ((page >> 12) & 0x1ff) as usize;
            if l3_tables[l3_slot].0[page_index] != 0 {
                return Err("overlapping high MMIO page mappings");
            }
            l3_tables[l3_slot].0[page_index] = pt::page_desc(page, Kind::Device);
            page = page
                .checked_add(PAGE)
                .ok_or("MMIO page iteration overflow")?;
        }
    }
    Ok(())
}

fn qualify_high_mmio_mapper(
    spaces: &mut [Space; MAX_THREADS],
) -> Result<(), &'static str> {
    if install_high_mmio(spaces, &[(RAM_BASE + PAGE, PAGE)], &[], &[]).is_ok() {
        return Err("high MMIO mapper accepted a window inside the RAM aperture");
    }
    install_high_mmio(spaces, &[(HIGH_MMIO_FIRST_GB, PAGE)], &[], &[])?;

    let root = spaces[0].l1.0[3];
    if root & 0b11 != 0b11 {
        return Err("high MMIO mapper self-test did not install an L1 table");
    }
    let l2 = (root & pt::ADDR_MASK) as *const u64;
    // SAFETY: the self-test just installed a static L2 table at this descriptor.
    let l2_entry = unsafe { *l2 };
    if l2_entry & 0b11 != 0b11 {
        return Err("high MMIO mapper self-test did not install an L2 table");
    }
    let l3 = (l2_entry & pt::ADDR_MASK) as *const u64;
    // SAFETY: the self-test just installed a static L3 table at this descriptor.
    let leaf = unsafe { *l3 };
    if leaf != pt::page_desc(HIGH_MMIO_FIRST_GB, Kind::Device) {
        return Err("high MMIO mapper self-test produced an invalid Device leaf");
    }
    if install_high_mmio(spaces, &[(HIGH_MMIO_FIRST_GB, PAGE)], &[], &[]).is_ok() {
        return Err("high MMIO mapper accepted a duplicate page");
    }

    for space in spaces.iter_mut() {
        space.l1.0[3] = 0;
    }
    // SAFETY: the temporary self-test mappings have been detached from every root.
    unsafe {
        core::ptr::write_bytes(
            (&raw mut HIGH_MMIO_L2).cast::<HighMmioTable>(),
            0,
            MAX_HIGH_MMIO_L2,
        );
        core::ptr::write_bytes(
            (&raw mut HIGH_MMIO_L3).cast::<HighMmioTable>(),
            0,
            MAX_HIGH_MMIO_L3,
        );
        (&mut *(&raw mut HIGH_MMIO_L2_ROOTS)).fill(u16::MAX);
        (&mut *(&raw mut HIGH_MMIO_L3_KEYS)).fill((u16::MAX, u16::MAX));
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
        if size == 0 || base < RAM_BASE || end > aperture_end {
            return Err("RAM bank outside supported identity-map aperture");
        }
        highest = highest.max(end);
    }
    if !range_contains(banks, RAM_BASE, PAGE) {
        return Err("kernel boot RAM does not include the image base");
    }
    let mapped = highest - RAM_BASE;
    let (ts, te) = (sym(&raw const __text_start), sym(&raw const __text_end));
    let (rs, re) = (sym(&raw const __rodata_start), sym(&raw const __rodata_end));
    let (us, ue) = user_text();
    // SAFETY: single-CPU early boot, MMU off, tables not yet visible to hardware.
    unsafe {
        let spaces = &mut *(&raw mut SPACES);
        for s in spaces.iter_mut() {
            s.l1.0[0] = pt::block_desc(0, Kind::Device);
            s.l1.0[1] = pt::table_desc(s.l2.0.as_ptr() as u64);
            s.l1.0[2] = pt::table_desc(s.l2_high.0.as_ptr() as u64);
            for i in 0..512usize {
                let base = RAM_BASE + i as u64 * (2 << 20);
                let size = 2 << 20;
                let user_window = base == USER_IMAGE_BASE;
                s.l2.0[i] = if user_window {
                    0
                } else if i == 0 {
                    pt::table_desc(s.l3.0.as_ptr() as u64)
                } else if range_contains(banks, base, size) && !range_overlaps(reserved, base, size)
                {
                    pt::block_desc(base, Kind::Data)
                } else {
                    0
                };
                let high_base = RAM_BASE + (1 << 30) + i as u64 * (2 << 20);
                s.l2_high.0[i] = if range_contains(banks, high_base, size)
                    && !range_overlaps(reserved, high_base, size)
                {
                    pt::block_desc(high_base, Kind::Data)
                } else {
                    0
                };
            }
            for p in 0..512usize {
                let pa = RAM_BASE + p as u64 * PAGE;
                if !range_contains(banks, pa, PAGE) || range_overlaps(reserved, pa, PAGE) {
                    s.l3.0[p] = 0;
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
                s.l3.0[p] = pt::page_desc(pa, kind);
            }
        }
        qualify_high_mmio_mapper(spaces)?;
        install_high_mmio(spaces, mmio, banks, reserved)?;
        let parange: u64;
        asm!("mrs {0}, id_aa64mmfr0_el1", out(reg) parange, options(nomem, nostack));
        asm!(
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "msr ttbr0_el1, {ttbr}",
            "dsb ish",
            "isb",
            "tlbi vmalle1",
            "ic iallu",
            "dsb ish",
            "isb",
            "mrs {t}, sctlr_el1",
            "orr {t}, {t}, {bits}",
            "msr sctlr_el1, {t}",
            "isb",
            mair = in(reg) pt::MAIR,
            tcr = in(reg) pt::tcr(parange & 0xf),
            ttbr = in(reg) spaces[0].l1.0.as_ptr() as u64,
            bits = in(reg) (1u64 | 1 << 2 | 1 << 3 | 1 << 12 | 1 << 19),
            t = out(reg) _,
            options(nostack)
        );
    }
    Ok(mapped)
}

/// Seed a managed root with this slot's established kernel mappings. The user ELF
/// window's 2-MiB block is cleared so the managed address-space engine can install
/// its own leaf table there. Static upper-level kernel tables remain borrowed.
pub fn seed_user_address_space(slot: usize, root_physical: u64) -> Result<(), &'static str> {
    if slot == 0 || slot >= MAX_THREADS || !root_physical.is_multiple_of(PAGE) {
        return Err("invalid managed AArch64 root");
    }
    // SAFETY: caller owns the new root frame; slot tables are stable and this slot is not active.
    unsafe {
        let source = (*(&raw const SPACES))[slot].l1.0.as_ptr();
        core::ptr::copy_nonoverlapping(source, root_physical as usize as *mut u64, 512);
        let user_l2_index = ((nebula_core::elf::USER_MIN >> 21) & 0x1ff) as usize;
        (*(&raw mut SPACES))[slot].l2.0[user_l2_index] = 0;
    }
    Ok(())
}

/// Switch to thread slot `n`'s address space (0 = kernel only) and clear the EL0-writable
/// thread register so it cannot carry data between processes.
pub fn activate(n: usize) {
    // SAFETY: tables are immutable after mmu_enable; every space maps the kernel identically.
    unsafe {
        let ttbr = crate::kernel::address_space_root(n)
            .unwrap_or((*(&raw const SPACES))[n].l1.0.as_ptr() as u64);
        asm!("dsb ish", "msr ttbr0_el1, {0}", "isb", "tlbi vmalle1", "dsb ish", "isb",
             "msr tpidr_el0, xzr", in(reg) ttbr, options(nostack));
    }
}

/// Encoding of a bare "return" instruction, used by the execute-from-data probe.
pub const RETURN_INSN: u32 = 0xd65f_03c0;
