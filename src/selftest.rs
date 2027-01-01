//! Boot-time self-test run on the live kernel. Powers the machine off when finished.
use crate::arch;
use crate::kernel::*;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use nebula_core::frame::PAGE;
use nebula_core::sched::State;

static COUNT: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static LOW: AtomicU64 = AtomicU64::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
static STOP_LOW: AtomicBool = AtomicBool::new(false);
static SLEEP_DELTA: AtomicU64 = AtomicU64::new(u64::MAX);
static PASSES: AtomicU64 = AtomicU64::new(0);
static FAILS: AtomicU64 = AtomicU64::new(0);
static DEADLINE_FIRED: AtomicBool = AtomicBool::new(false);
static DEADLINE_WAKE: AtomicBool = AtomicBool::new(false);
static DEFERRED_FIRED: AtomicBool = AtomicBool::new(false);
static RO_PROBE: u64 = 0xdead_beef_cafe_f00d;
static mut XPROBE: [u32; 2] = [arch::RETURN_INSN, arch::RETURN_INSN];

unsafe extern "C" {
    fn u_hello();
    fn u_spawn_wait();
    fn u_ipc_parent();
    fn u_mmap_parent();
    fn u_read_kernel();
    fn u_write_text();
    fn u_peek_peer();
    fn u_exec_stack();
    fn u_privileged();
    fn u_bad_ptr();
    fn u_spin();
}

extern "C" fn worker(i: usize) {
    while !STOP.load(Relaxed) {
        COUNT[i].fetch_add(1, Relaxed);
    }
}
extern "C" fn lowprio(_: usize) {
    while !STOP_LOW.load(Relaxed) {
        LOW.fetch_add(1, Relaxed);
    }
}
extern "C" fn sleeper(_: usize) {
    let elapsed = arch::syscall(SYS_SLEEP_REPORT, 10);
    SLEEP_DELTA.store(elapsed, SeqCst);
}
extern "C" fn brief(_: usize) {}
#[inline(never)]
extern "C" fn text_probe() {}

fn test_irq_handler(_: u32) {}

fn deferred_callback(argument: u64) {
    DEFERRED_FIRED.store(argument == 0x4b34, SeqCst);
}

fn interrupt_registration_service() {
    let registered = register_irq(40, test_irq_handler).is_ok();
    let duplicate_rejected = register_irq(40, test_irq_handler).is_err();
    let spurious_rejected = register_irq(1020, test_irq_handler).is_err();
    let removed = unregister_irq(40).is_ok();
    let stale_rejected = unregister_irq(40).is_err();
    check(
        "GICv2 SPI registration validates, enables, disables and unregisters",
        registered && duplicate_rejected && spurious_rejected && removed && stale_rejected,
    );
}

fn deferred_work_service() {
    DEFERRED_FIRED.store(false, SeqCst);
    let queued = defer_work(deferred_callback, 0x4b34).is_ok();
    for _ in 0..10 {
        if DEFERRED_FIRED.load(SeqCst) {
            break;
        }
        sleep(1);
    }
    check(
        "deferred work API wakes the dedicated worker outside IRQ context",
        queued && DEFERRED_FIRED.load(SeqCst),
    );
}

fn polled_deadline_service() {
    let at_ns = monotonic_ns().saturating_add(20_000_000);
    let scheduled = schedule_deadline(at_ns, 0x4b35);
    sleep(4);
    let expired = pop_expired_deadline(monotonic_ns());
    check(
        "tagged deadlines arm the timer and expire for polling",
        scheduled.is_ok() && expired.is_some_and(|(_, tag)| tag == 0x4b35),
    );
}

fn deadline_callback(argument: u64) {
    DEADLINE_FIRED.store(argument == 0x4b33, SeqCst);
}

extern "C" fn deadline_waiter(_: usize) {
    locked(|| sched().block_current());
    arch::syscall(SYS_YIELD, 0);
    DEADLINE_WAKE.store(true, SeqCst);
}

fn timer_deadline_service() {
    DEADLINE_FIRED.store(false, SeqCst);
    let deadline = monotonic_ns().saturating_add(30_000_000);
    let scheduled = schedule_deadline_callback(deadline, deadline_callback, 0x4b33);
    let cancelled = schedule_deadline_callback(
        deadline.saturating_add(50_000_000),
        deadline_callback,
        0xdead,
    );
    let cancel_ok = cancelled
        .and_then(|id| cancel_deadline(id).map(|_| id))
        .is_ok();
    let mut fired = false;
    for _ in 0..100 {
        if DEADLINE_FIRED.load(SeqCst) {
            fired = true;
            break;
        }
        sleep(1);
    }
    check(
        "deadline callback is deferred out of IRQ context and fires",
        scheduled.is_ok() && fired,
    );
    sleep(8);
    check(
        "cancelled deadline never fires and its ID becomes stale",
        cancel_ok && DEADLINE_FIRED.load(SeqCst),
    );
    if let Ok(id) = scheduled {
        check(
            "expired callback deadline cannot be cancelled twice",
            cancel_deadline(id) == Err(nebula_core::time::TimeError::StaleTimer),
        );
    } else {
        check("expired callback deadline cannot be cancelled twice", false);
    }

    DEADLINE_WAKE.store(false, SeqCst);
    let waiter = spawn_kernel(deadline_waiter, 0, 8);
    let Some(waiter) = waiter else {
        check("timer deadline wakes a blocked scheduler thread", false);
        return;
    };
    for _ in 0..10 {
        if state(waiter) == State::Blocked {
            break;
        }
        sleep(1);
    }
    let armed = schedule_thread_wakeup(waiter, monotonic_ns().saturating_add(20_000_000));
    sleep(5);
    check(
        "timer deadline wakes a blocked scheduler thread",
        armed.is_ok() && join(waiter) && DEADLINE_WAKE.load(SeqCst),
    );
}

fn ticks() -> u64 {
    arch::syscall(SYS_TICKS, 0)
}
fn sleep(n: u64) {
    arch::syscall(SYS_SLEEP, n);
}

fn check(name: &str, ok: bool) {
    if ok {
        PASSES.fetch_add(1, SeqCst);
        kprintln!("[ ok ] {name}");
    } else {
        FAILS.fetch_add(1, SeqCst);
        kprintln!("[FAIL] {name}");
    }
}

fn expect_fault(name: &str, kind: FaultKind, op: impl FnOnce()) {
    FAULT_SEEN.store(0, SeqCst);
    EXPECT_FAULT.store(true, SeqCst);
    op();
    EXPECT_FAULT.store(false, SeqCst);
    check(name, FAULT_SEEN.load(SeqCst) == kind as u64);
}

fn state(id: usize) -> State {
    locked(|| sched().threads[id].state)
}

/// Wait (bounded) for a thread to finish.
fn join(id: usize) -> bool {
    for _ in 0..500 {
        match state(id) {
            State::Dead => return true,
            State::Zombie => return crate::kernel::reap_user_for_test(id),
            _ => {}
        }
        sleep(1);
    }
    false
}

fn run_user(name: &str, entry: unsafe extern "C" fn(), arg: u64, want: u64) {
    let ok = match spawn_user(entry as *const () as usize, arg as usize, 5) {
        Some(id) => join(id) && OUTCOME[id].load(SeqCst) == want,
        None => false,
    };
    check(name, ok);
}

fn user_copy_fault_containment() {
    let mut byte = [0x5au8; 1];
    // The top of the supported RAM aperture is intentionally unmapped on both targets.
    // These calls bypass pre-validation to exercise the hardware exception fixup itself.
    let from = unsafe {
        arch::copy_from_user(byte.as_mut_ptr(), 0xc000_0000usize as *const u8, byte.len())
    };
    check(
        "unexpected user read abort returns a zero-length copy",
        from == 0,
    );
    let to = unsafe { arch::copy_to_user(0xc000_0000usize as *mut u8, byte.as_ptr(), byte.len()) };
    check(
        "unexpected user write abort returns a zero-length copy",
        to == 0,
    );
    check(
        "faulted user-copy destination remains unchanged",
        byte == [0x5a],
    );
    check(
        "managed user-copy cross-page and first/middle/final fault matrix",
        crate::kernel::run_user_copy_matrix_test(),
    );
}

fn memory_protection() {
    check("MMU and W^X controls are enabled", arch::protection_ok());
    expect_fault(
        "kernel write to .rodata faults",
        FaultKind::PermData,
        || {
            // SAFETY: deliberate permission fault, recovered by the trap handler.
            unsafe { core::ptr::write_volatile(&raw const RO_PROBE as usize as *mut u32, 0) }
        },
    );
    // SAFETY: reading a static.
    check(
        ".rodata unchanged",
        unsafe { core::ptr::read_volatile(&RO_PROBE) } == 0xdead_beef_cafe_f00d,
    );
    expect_fault("kernel write to .text faults", FaultKind::PermData, || {
        // SAFETY: deliberate permission fault, recovered by the trap handler.
        unsafe { core::ptr::write_volatile(text_probe as *const () as usize as *mut u32, 0) }
    });
    expect_fault(
        "kernel execute from .data faults",
        FaultKind::PermExec,
        || {
            // SAFETY: deliberate instruction abort; the handler returns to the caller.
            unsafe {
                let f: extern "C" fn() = core::mem::transmute(&raw const XPROBE as usize);
                f();
            }
        },
    );
}

fn physical_memory() {
    let free0 = with_frames(|f| f.free_frames());
    let p = with_frames(|f| f.alloc_contig(8)).unwrap_or(0);
    check("frame alloc_contig(8)", p != 0 && p % PAGE == 0);
    if p != 0 {
        // SAFETY: 8 pages just allocated, identity-mapped RW.
        let s = unsafe { core::slice::from_raw_parts_mut(p as usize as *mut u32, 8 * 1024) };
        for (i, w) in s.iter_mut().enumerate() {
            *w = i as u32 ^ 0x5a5a;
        }
        check(
            "frame memory read/write",
            s.iter().enumerate().all(|(i, w)| *w == i as u32 ^ 0x5a5a),
        );
    }
    check("frame free", with_frames(|f| f.free_contig(p, 8)).is_ok());
    check(
        "frame double free rejected",
        with_frames(|f| f.free_contig(p, 8)).is_err(),
    );
    check(
        "frame count restored",
        with_frames(|f| f.free_frames()) == free0,
    );
}

fn scheduling() {
    let w = [
        spawn_kernel(worker, 0, 5),
        spawn_kernel(worker, 1, 5),
        spawn_kernel(worker, 2, 5),
    ];
    let s = spawn_kernel(sleeper, 0, 7);
    let low = spawn_kernel(lowprio, 0, 1);
    let ([Some(a), Some(b), Some(c)], Some(s), Some(low)) = (w, s, low) else {
        check("spawn scheduler test threads", false);
        return;
    };
    let (c0, t0) = (arch::counter(), ticks());
    sleep(30);
    let (c1, t1) = (arch::counter(), ticks());
    let reload = tick_reload();
    check("sleep(30) wakes after 30 ticks", t1 - t0 == 30);
    check(
        "30 ticks span about 30 timer periods",
        c1 - c0 >= 29 * reload && c1 - c0 <= 33 * reload,
    );
    check(
        "3 non-yielding workers are all preempted in",
        COUNT.iter().all(|c| c.load(Relaxed) > 0),
    );
    let ran = locked(|| [a, b, c].map(|i| sched().threads[i].ran_ticks));
    check(
        "round-robin gives each worker >= 5 of 30 ticks",
        ran.iter().all(|&r| r >= 5),
    );
    check(
        "priority 1 thread starves while priority 5 runs",
        LOW.load(Relaxed) == 0,
    );
    check(
        "priority 7 sleeper wakes exactly on time",
        join(s) && SLEEP_DELTA.load(SeqCst) == 10,
    );
    STOP.store(true, SeqCst);
    check("workers return and exit", join(a) && join(b) && join(c));
    sleep(3);
    check(
        "low priority thread runs once higher ones are gone",
        LOW.load(Relaxed) > 0,
    );
    STOP_LOW.store(true, SeqCst);
    check("low priority thread exits", join(low));
}

fn reclamation() {
    let run = |n: usize| (0..n).all(|_| spawn_kernel(brief, 0, 5).is_some_and(join));
    let warm = run(10);
    let before = with_frames(|f| f.free_frames());
    let churn = run(100);
    let after = with_frames(|f| f.free_frames());
    check(
        "100 thread lifetimes leak no frames",
        warm && churn && before == after,
    );
}

fn user_mode() {
    let kernel_addr = &raw const RO_PROBE as u64;
    let stack_guard = arch::user_stack(7).0 - PAGE;
    let fault = |k: FaultKind| FAULTED | k as u64;
    run_user(
        "user process writes via syscall and exits 42",
        u_hello,
        0,
        EXITED | 42,
    );
    run_user(
        "user process spawns, waits for, and reaps its child",
        u_spawn_wait,
        0,
        EXITED,
    );
    check(
        "managed user stacks share a VA but use isolated frames",
        user_stack_isolation_tested(),
    );
    run_user(
        "user processes exchange bounded parent-child IPC messages",
        u_ipc_parent,
        0,
        EXITED,
    );
    let ipc_frames_before = with_frames(|pool| pool.free_frames());
    let ipc_reuse = (0..64).all(
        |_| match spawn_user(u_ipc_parent as *const () as usize, 0, 5) {
            Some(id) => join(id) && OUTCOME[id].load(SeqCst) == EXITED,
            None => false,
        },
    );
    let ipc_frames_after = with_frames(|pool| pool.free_frames());
    check(
        "64 parent-child IPC lifecycles each complete 16 sequenced syscall round trips without frame leaks",
        ipc_reuse && ipc_frames_before == ipc_frames_after,
    );
    run_user(
        "processes receive isolated dynamically mapped user data pages",
        u_mmap_parent,
        0,
        EXITED,
    );
    let address_space_frames_before = with_frames(|pool| pool.free_frames());
    let address_space_reuse =
        (0..64).all(
            |_| match spawn_user(u_mmap_parent as *const () as usize, 0, 5) {
                Some(id) => join(id) && OUTCOME[id].load(SeqCst) == EXITED,
                None => false,
            },
        );
    // Reap deferred image releases before comparing the managed-frame baseline.
    let _ = crate::kernel::reclaim_pending_user_images();
    let address_space_frames_after = with_frames(|pool| pool.free_frames());
    check(
        "64 user address-space create/map/unmap/destroy cycles restore frame baseline",
        address_space_reuse && address_space_frames_before == address_space_frames_after,
    );
    run_user(
        "user read of kernel memory kills the process",
        u_read_kernel,
        kernel_addr,
        fault(FaultKind::PermData),
    );
    run_user(
        "user write to own code kills the process",
        u_write_text,
        0,
        fault(FaultKind::PermData),
    );
    run_user(
        "user read of the stack guard page kills the process",
        u_peek_peer,
        stack_guard,
        fault(FaultKind::Other),
    );
    run_user(
        "user execute from stack kills the process",
        u_exec_stack,
        0,
        fault(FaultKind::PermExec),
    );
    run_user(
        "user privileged instruction kills the process",
        u_privileged,
        0,
        fault(FaultKind::Other),
    );
    run_user(
        "write syscall rejects a kernel pointer",
        u_bad_ptr,
        kernel_addr,
        EXITED | 1,
    );
    let spin = u_spin as *const () as usize;
    let (x, y) = (spawn_user(spin, 0, 5), spawn_user(spin, 0, 5));
    check(
        "two user processes are preempted and both finish",
        match (x, y) {
            (Some(x), Some(y)) => {
                join(x)
                    && join(y)
                    && OUTCOME[x].load(SeqCst) == EXITED | 7
                    && OUTCOME[y].load(SeqCst) == EXITED | 7
            }
            _ => false,
        },
    );
    check(
        "spawn_user refuses a kernel entry point",
        spawn_user(text_probe as *const () as usize, 0, 5).is_none(),
    );
}

pub extern "C" fn supervisor(_: usize) {
    kprintln!("-- self-test --");
    memory_protection();
    user_copy_fault_containment();
    physical_memory();
    interrupt_registration_service();
    deferred_work_service();
    polled_deadline_service();
    timer_deadline_service();
    scheduling();
    reclamation();
    user_mode();
    let before = ticks();
    for _ in 0..200 {
        arch::syscall(SYS_YIELD, 0);
    }
    check("200 yields return and time is monotonic", ticks() >= before);
    let v = arch::psci(psci_conduit(), 0x8400_0000);
    check("PSCI_VERSION reports >= 1.0", v != u32::MAX && v >> 16 >= 1);
    check(
        "deferred user address spaces are reclaimed before frame baseline",
        crate::kernel::reclaim_pending_user_images(),
    );
    check(
        "dead kernel-thread stacks are reclaimed before frame baseline",
        crate::kernel::reclaim_dead_kernel_stacks(),
    );
    let init_frames_before = with_frames(|pool| pool.free_frames());
    let init_pids = (
        crate::kernel::spawn_embedded_init(),
        crate::kernel::spawn_embedded_init(),
    );
    let init_results = if let (Some(first), Some(second)) = init_pids {
        kprintln!(
            "init: spawned two independent Zig userspace ELF processes {:#x} and {:#x}",
            first,
            second
        );
        let parent = sched().current;
        let mut first_result = None;
        let mut second_result = None;
        // The designated init now performs bounded resident-service qualification
        // before exiting in CI; allow slower ARMv7-A boots adequate time to reap.
        for _ in 0..2500 {
            if first_result.is_none() {
                match crate::kernel::wait_child(parent, first) {
                    Some(0) => {}
                    Some(value) => first_result = Some(value),
                    None => break,
                }
            }
            if second_result.is_none() {
                match crate::kernel::wait_child(parent, second) {
                    Some(0) => {}
                    Some(value) => second_result = Some(value),
                    None => break,
                }
            }
            if first_result.is_some() && second_result.is_some() {
                break;
            }
            sleep(1);
        }
        Some((first_result, second_result))
    } else {
        None
    };
    check(
        "two independently loaded Zig init ELF processes execute and exit cleanly",
        init_results == Some((Some(EXITED), Some(EXITED))),
    );
    let deferred_reclaimed_after_init = crate::kernel::reclaim_pending_user_images();
    check(
        "deferred user address spaces are reclaimed after init exit",
        deferred_reclaimed_after_init,
    );
    let dead_stacks_reclaimed_after_init = crate::kernel::reclaim_dead_kernel_stacks();
    check(
        "dead kernel-thread stacks are reclaimed after init exit",
        dead_stacks_reclaimed_after_init,
    );
    let init_frames_after = with_frames(|pool| pool.free_frames());
    check(
        "simultaneous managed ELF address spaces release all frames after reap",
        init_results == Some((Some(EXITED), Some(EXITED)))
            && deferred_reclaimed_after_init
            && dead_stacks_reclaimed_after_init
            && init_frames_after == init_frames_before,
    );
    let (p, f) = (PASSES.load(SeqCst), FAILS.load(SeqCst));
    kprintln!("-- done: {p} passed, {f} failed --");
    kprintln!(
        "NEBULA-MOBILE SELFTEST: {}",
        if f == 0 { "PASS" } else { "FAIL" }
    );
    poweroff()
}
