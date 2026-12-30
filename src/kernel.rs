//! Architecture-independent kernel: boot, threads, processes, traps and syscalls.
use crate::arch::{self, FRAME_BYTES, Frame};
use crate::virt::{self, Gic, RAM_BASE, TIMER_PPI};
use core::alloc::Layout;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use nebula_core::address_space::{AddressSpace, AddressSpaceError, PageTableBackend, Permissions};
#[cfg(target_arch = "arm")]
use nebula_core::address_space_a32::{Armv7PageTableBackend, Armv7PageTableState};
#[cfg(target_arch = "aarch64")]
use nebula_core::address_space_a64::{Aarch64PageTableBackend, Aarch64PageTableState};
use nebula_core::boot::{
    AddressRange, Architecture, BootHandoff, CpuTopology, ExceptionLevel, MemoryHandoff, RegionKind,
};
use nebula_core::drivers::framework::{
    DeviceResources, DeviceState, DriverDescriptor, DriverRegistry,
};
use nebula_core::drivers::recovery::{
    DeviceKey as RecoveryDeviceKey, FaultClass, RecoveryController, RecoveryState,
};
use nebula_core::elf::{self, LoadPlan, Machine};
use nebula_core::fdt::{self, GicKind, PsciConduit};
use nebula_core::frame::PAGE;
use nebula_core::frame_pool::{FrameLease, FrameLeaseStore, FramePool};
use nebula_core::handles::{
    HandleTable, ObjectType, RIGHT_CONTROL, RIGHT_READ, RIGHT_TRANSFER, RIGHT_WRITE,
};
use nebula_core::heap::KernelHeap;
use nebula_core::interrupt::{
    DeferredHandler, DeferredWorkQueue, InterruptTable, IrqError, IrqHandler, WorkQueueError,
};
use nebula_core::process::{ProcessState, ProcessTable};
use nebula_core::pt::Kind;
use nebula_core::sched::{MAX_THREADS, Scheduler, State as ThreadState};
use nebula_core::sync::WaitQueue;
use nebula_core::time::{DeadlineHandler, DeadlineQueue, TimeError, Timekeeper, TimerId};
use nebula_core::uaccess;

pub const HZ: u64 = 100;
const STACK_FRAMES: usize = 4; // 16 KiB kernel stacks
const MAX_USER_IMAGE_PAGES: usize = 256;
const MAX_EXEC_IMAGE_BYTES: usize = 64 * PAGE as usize;
static EXEC_IMAGE_BUSY: AtomicBool = AtomicBool::new(false);
static mut EXEC_IMAGE_BUFFER: [u8; MAX_EXEC_IMAGE_BYTES] = [0; MAX_EXEC_IMAGE_BYTES];
const MAX_USER_MAPPING_RANGE_PAGES: usize = 512;
const USER_VA_MIN: u64 = 0x0000_1000;
const USER_VA_MAX: u64 = 0xe000_0000;
const EMBEDDED_INIT_ELF: &[u8] = include_bytes!(env!("NEBULA_INIT_ELF_PATH"));
const BITMAP_WORDS: usize = (arch::MAX_RAM / PAGE / 64) as usize;

pub const SYS_YIELD: u64 = 1;
pub const SYS_SLEEP: u64 = 2;
pub const SYS_EXIT: u64 = 3;
pub const SYS_TICKS: u64 = 4;
pub const SYS_WRITE: u64 = 5;
pub const SYS_SPAWN: u64 = 6;
pub const SYS_WAIT: u64 = 7;
pub const SYS_SEND: u64 = 8;
pub const SYS_RECV: u64 = 9;
pub const SYS_GETPID: u64 = 10;
pub const SYS_GETPPID: u64 = 30;
pub const SYS_MMAP: u64 = 11;
pub const SYS_MUNMAP: u64 = 12;
pub const SYS_BLOCK_READ_SECTOR: u64 = 13;
pub const SYS_BLOCK_WRITE_SECTOR: u64 = 14;
pub const SYS_FILE_OPEN: u64 = 16;
pub const SYS_FILE_READ: u64 = 17;
pub const SYS_FILE_WRITE: u64 = 18;
pub const SYS_FILE_SEEK: u64 = 19;
pub const SYS_FILE_CLOSE: u64 = 20;
pub const SYS_FILE_READ_DIR: u64 = 21;
pub const SYS_CAP_ENUM: u64 = 22;
pub const SYS_CAP_INFO: u64 = 23;
pub const SYS_CAP_CLOSE: u64 = 24;
pub const SYS_CAP_TRANSFER: u64 = 25;
pub const SYS_NET_CONFIG: u64 = 26;
pub const SYS_INPUT_READ: u64 = 27;
pub const SYS_NET_SEND: u64 = 28;
pub const SYS_NET_RECV: u64 = 29;
pub const SYS_GPU_PRESENT: u64 = 31;
pub const SYS_CAP_DEVICE_CLASS: u64 = 32;
pub const SYS_CAP_DUPLICATE: u64 = 33;
pub const SYS_TERMINATE_CHILD: u64 = 34;
pub const SYS_WAIT_NONBLOCK: u64 = 35;
pub const SYS_RECV_NONBLOCK: u64 = 36;
pub const SYS_EXEC_FILE: u64 = 37;
pub const SYS_NET_CONFIG_UPDATE: u64 = 38;

const DEVICE_CLASS_BLOCK: u64 = 1;
const DEVICE_CLASS_NETWORK: u64 = 2;
const DEVICE_CLASS_INPUT: u64 = 3;
const DEVICE_CLASS_GPU: u64 = 4;
const MAX_NETWORK_FRAME_BYTES: usize = crate::virtio_net::MAX_FRAME_BYTES;
/// Internal sleep primitive that reports elapsed scheduler ticks atomically.
pub const SYS_SLEEP_REPORT: u64 = 15;

/// Stable kernel object identity for the QEMU VirtIO block device.
const BLOCK_DEVICE_OBJECT_ID: u32 = 1;
const NETWORK_DEVICE_OBJECT_ID: u32 = 2;
const INPUT_DEVICE_OBJECT_ID: u32 = 3;
const GPU_DEVICE_OBJECT_ID: u32 = 4;
pub const SYS_ABI_VERSION: u64 = 0;
pub const ABI_VERSION: u64 = 1;
pub const ERR: u64 = u64::MAX;

/// Outcome of a user process: flag in the high word, exit code or fault kind in the low.
pub const EXITED: u64 = 1 << 32;
pub const FAULTED: u64 = 2 << 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FaultKind {
    PermData = 1,
    PermExec = 2,
    Other = 3,
}
pub enum Event {
    Irq,
    Syscall,
    Fault(FaultKind),
}

static mut SCHED: Scheduler = Scheduler::new();
static mut ADDRESS_SPACES: [*mut AddressSpace; MAX_THREADS] = [core::ptr::null_mut(); MAX_THREADS];
static mut PENDING_ADDRESS_SPACE_RELEASE: [bool; MAX_THREADS] = [false; MAX_THREADS];
static mut FRAMES: Option<FramePool<'static>> = None;
#[cfg(target_arch = "arm")]
static mut ARMV7_PAGE_TABLE_STATE: Armv7PageTableState = Armv7PageTableState::new();
#[cfg(target_arch = "aarch64")]
static mut AARCH64_PAGE_TABLE_STATE: Aarch64PageTableState = Aarch64PageTableState::new();
static mut KERNEL_HEAP: KernelHeap = KernelHeap::new();
static mut FRAME_LEASE_STORE: FrameLeaseStore = FrameLeaseStore::new();
static mut BITMAP: [u64; BITMAP_WORDS] = [0; BITMAP_WORDS];
static mut KSTACKS: [u64; MAX_THREADS] = [0; MAX_THREADS];
static mut IS_USER: [bool; MAX_THREADS] = [false; MAX_THREADS];
static mut PROCESS_IDS: [u64; MAX_THREADS] = [0; MAX_THREADS];
static mut PARENT_IDS: [u64; MAX_THREADS] = [0; MAX_THREADS];
static mut PROCESS_TABLE: ProcessTable = ProcessTable::new();
static mut HANDLE_TABLE: HandleTable = HandleTable::new();
static mut DRIVER_REGISTRY: DriverRegistry = DriverRegistry::new();
static mut NEBULA_VFS: Option<
    nebula_core::fs::NebulaVfs<crate::virtio_storage::VirtioBlockDevice>,
> = None;
static mut PROCESS_ACCOUNTED_TICKS: [u64; MAX_THREADS] = [0; MAX_THREADS];
static mut SLEEP_REPORT_START: [u64; MAX_THREADS] = [0; MAX_THREADS];
static mut SLEEP_REPORT_PENDING: [bool; MAX_THREADS] = [false; MAX_THREADS];
static mut IPC_QUEUES: [nebula_core::ipc::Queue; MAX_THREADS] =
    [const { nebula_core::ipc::Queue::new() }; MAX_THREADS];
static mut IPC_WAITERS: [WaitQueue; MAX_THREADS] = [const { WaitQueue::new() }; MAX_THREADS];
static mut CHILD_WAITERS: [WaitQueue; MAX_THREADS] = [const { WaitQueue::new() }; MAX_THREADS];
static mut WAIT_CHILD_PID: [u64; MAX_THREADS] = [0; MAX_THREADS];
static mut WAIT_SYSCALL_FRAMES: [*mut Frame; MAX_THREADS] = [core::ptr::null_mut(); MAX_THREADS];
static USER_DATA_MAPPED: [AtomicBool; MAX_THREADS] =
    [const { AtomicBool::new(false) }; MAX_THREADS];
static USER_STACK_ISOLATION_TESTED: AtomicBool = AtomicBool::new(false);
static INPUT_TIMEOUT_TEST_DONE: AtomicBool = AtomicBool::new(false);

#[repr(C)]
#[derive(Clone, Copy)]
struct UserIpcMessage {
    len: u32,
    bytes: [u8; nebula_core::ipc::MESSAGE_CAPACITY],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UserFileIo {
    buffer: u64,
    length: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UserDirectoryEntry {
    name: [u8; nebula_core::fs::vfs::MAX_NAME],
    name_len: u8,
    reserved: [u8; 3],
    size: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UserCapabilityInfo {
    handle: u64,
    rights: u32,
    object_type: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UserInputEvent {
    device_id: u32,
    event_type: u16,
    code: u16,
    value: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UserCapabilityTransfer {
    target_pid: u64,
    rights: u32,
    reserved: u32,
}
static mut ACTIVE_SPACE: usize = 0;
static mut GIC: Option<Gic> = None;
static mut IRQ_TABLE: InterruptTable = InterruptTable::new();
static mut NETWORK_RECOVERY: RecoveryController<1> = RecoveryController::new();
static mut BLOCK_RECOVERY: RecoveryController<1> = RecoveryController::new();
static mut GPU_RECOVERY: RecoveryController<1> = RecoveryController::new();
static mut INPUT_RECOVERY: RecoveryController<2> = RecoveryController::new();
const NETWORK_RECOVERY_KEY: RecoveryDeviceKey = RecoveryDeviceKey {
    slot: 0,
    generation: 1,
};
const BLOCK_RECOVERY_KEY: RecoveryDeviceKey = RecoveryDeviceKey {
    slot: 0,
    generation: 1,
};
const GPU_RECOVERY_KEY: RecoveryDeviceKey = RecoveryDeviceKey {
    slot: 0,
    generation: 1,
};
const INPUT_RECOVERY_KEYS: [RecoveryDeviceKey; 2] = [
    RecoveryDeviceKey {
        slot: 0,
        generation: 1,
    },
    RecoveryDeviceKey {
        slot: 1,
        generation: 1,
    },
];
static mut DEFERRED_WORK: DeferredWorkQueue = DeferredWorkQueue::new();
static mut TIMEKEEPER: Option<Timekeeper> = None;
static mut DEADLINES: DeadlineQueue = DeadlineQueue::new();
static mut PSCI: PsciConduit = PsciConduit::Absent;
static mut TICK_RELOAD: u64 = 0;
static mut NEXT_TICK_NS: u64 = 0;
static mut DEFERRED_WORKER_SLOT: Option<usize> = None;
pub static EXPECT_FAULT: AtomicBool = AtomicBool::new(false);
pub static FAULT_SEEN: AtomicU64 = AtomicU64::new(0);
pub static OUTCOME: [AtomicU64; MAX_THREADS] = [const { AtomicU64::new(0) }; MAX_THREADS];

pub fn print(args: core::fmt::Arguments) {
    use core::fmt::Write;
    let f = arch::irq_save();
    let _ = virt::Uart.write_fmt(args);
    arch::irq_restore(f);
}

/// Run `f` with IRQs masked. The kernel is single-CPU, so this is mutual exclusion.
pub fn locked<R>(f: impl FnOnce() -> R) -> R {
    let d = arch::irq_save();
    let r = f();
    arch::irq_restore(d);
    r
}

/// Mount an existing NebulaFS volume without modifying unknown or unformatted media.
fn mount_nebula_filesystem(capacity: u64) {
    let device = crate::virtio_storage::VirtioBlockDevice::new(capacity);
    match nebula_core::fs::NebulaVfs::mount(device) {
        Ok(filesystem) => {
            // SAFETY: this runs during single-threaded boot before userspace starts.
            unsafe {
                NEBULA_VFS = Some(filesystem);
            }
            kprintln!("nebula-fs: existing volume mounted ({} sectors)", capacity);
        }
        Err(error) => {
            kprintln!(
                "nebula-fs: volume not mounted; media left unchanged: {:?}",
                error
            );
        }
    }
}

/// Execute a bounded VFS operation while serializing the mounted filesystem.
pub fn with_nebula_vfs<R>(
    operation: impl FnOnce(
        &mut nebula_core::fs::NebulaVfs<crate::virtio_storage::VirtioBlockDevice>,
    ) -> R,
) -> Option<R> {
    locked(|| {
        // SAFETY: all VFS access is serialized by the single-CPU IRQ-masked lock.
        unsafe { (&mut *(&raw mut NEBULA_VFS)).as_mut().map(operation) }
    })
}

/// Close every descriptor owned by a terminating scheduler slot before it can be reused.
fn close_vfs_owner(slot: usize) {
    let _ = with_nebula_vfs(|filesystem| filesystem.close_owner(slot));
}

pub fn sched() -> &'static mut Scheduler {
    // SAFETY: single CPU; callers are trap handlers or hold `locked`.
    unsafe { &mut *(&raw mut SCHED) }
}

fn process_table() -> &'static mut ProcessTable {
    // SAFETY: all access is serialized by the single-CPU kernel lock or trap context.
    unsafe { &mut *(&raw mut PROCESS_TABLE) }
}

fn handle_table() -> &'static mut HandleTable {
    // SAFETY: all access is serialized by the single-CPU kernel lock or trap context.
    unsafe { &mut *(&raw mut HANDLE_TABLE) }
}

fn file_open_required_rights(flags: u32) -> Option<u8> {
    let access_mode = flags & 0x3;
    if access_mode > 2 {
        return None;
    }
    let mut required = 0u8;
    if access_mode == 0 || access_mode == 2 {
        required |= 1;
    }
    if access_mode == 1 || access_mode == 2 || (flags & (0x40 | 0x200 | 0x400)) != 0 {
        required |= 2;
    }
    Some(required)
}

#[cfg(test)]
mod file_open_rights_tests {
    use super::*;

    #[test]
    fn read_and_write_open_modes_require_matching_device_rights() {
        assert_eq!(file_open_required_rights(0), Some(1));
        assert_eq!(file_open_required_rights(1), Some(2));
        assert_eq!(file_open_required_rights(2), Some(3));
        assert_eq!(file_open_required_rights(0x40), Some(3));
        assert_eq!(file_open_required_rights(3), None);
    }
}

/// Check a process-scoped grant before entering a privileged device operation.
fn process_has_block_right(slot: usize, required: nebula_core::handles::Rights) -> bool {
    if slot == 0 || slot >= MAX_THREADS {
        return false;
    }
    locked(|| unsafe {
        let pid = PROCESS_IDS[slot];
        handle_table()
            .authorize_object(pid, BLOCK_DEVICE_OBJECT_ID, ObjectType::Device, required)
            .is_ok()
    })
}

/// Check the embedded init's process-owned read grant before exposing DHCP lease data.
fn process_has_network_right(slot: usize, required: nebula_core::handles::Rights) -> bool {
    if slot == 0 || slot >= MAX_THREADS {
        return false;
    }
    locked(|| unsafe {
        let pid = PROCESS_IDS[slot];
        handle_table()
            .authorize_object(pid, NETWORK_DEVICE_OBJECT_ID, ObjectType::Device, required)
            .is_ok()
    })
}

/// Input events are exposed only to processes holding the kernel-issued read grant.
fn process_has_input_right(slot: usize, required: nebula_core::handles::Rights) -> bool {
    if slot == 0 || slot >= MAX_THREADS {
        return false;
    }
    locked(|| unsafe {
        let pid = PROCESS_IDS[slot];
        handle_table()
            .authorize_object(pid, INPUT_DEVICE_OBJECT_ID, ObjectType::Device, required)
            .is_ok()
    })
}

/// The designated init process alone receives the display submission capability.
fn process_has_gpu_right(slot: usize, required: nebula_core::handles::Rights) -> bool {
    if slot == 0 || slot >= MAX_THREADS {
        return false;
    }
    locked(|| unsafe {
        let pid = PROCESS_IDS[slot];
        handle_table()
            .authorize_object(pid, GPU_DEVICE_OBJECT_ID, ObjectType::Device, required)
            .is_ok()
    })
}

/// Stable per-process descriptor identity used only inside the kernel capability table.
fn file_capability_object(slot: usize, fd: usize) -> Option<u32> {
    if slot == 0 || slot >= MAX_THREADS {
        return None;
    }
    let local = fd.checked_sub(nebula_core::fs::vfs::FIRST_FD)?;
    if local >= nebula_core::fs::vfs::MAX_OPEN {
        return None;
    }
    (slot as u32)
        .checked_mul(nebula_core::fs::vfs::MAX_OPEN as u32)?
        .checked_add(local as u32)?
        .checked_add(1)
}

/// Install a non-transferable, process-owned file grant after the VFS accepts an open.
fn grant_file_capability(slot: usize, fd: usize, flags: u32) -> bool {
    let Some(object_id) = file_capability_object(slot, fd) else {
        return false;
    };
    let mut rights = RIGHT_CONTROL;
    match flags & 3 {
        0 => rights |= RIGHT_READ,
        1 => rights |= RIGHT_WRITE,
        2 => rights |= RIGHT_READ | RIGHT_WRITE,
        _ => return false,
    }
    locked(|| unsafe {
        let pid = PROCESS_IDS[slot];
        pid != 0
            && handle_table()
                .insert(pid, object_id, ObjectType::File, rights)
                .is_ok()
    })
}

/// Check a file descriptor's process-owned capability before touching user memory or VFS state.
fn process_has_file_right(slot: usize, fd: usize, required: nebula_core::handles::Rights) -> bool {
    let Some(object_id) = file_capability_object(slot, fd) else {
        return false;
    };
    locked(|| unsafe {
        let pid = PROCESS_IDS[slot];
        pid != 0
            && handle_table()
                .authorize_object(pid, object_id, ObjectType::File, required)
                .is_ok()
    })
}

fn revoke_file_capability(slot: usize, fd: usize) {
    let Some(object_id) = file_capability_object(slot, fd) else {
        return;
    };
    locked(|| unsafe {
        let pid = PROCESS_IDS[slot];
        if pid != 0 {
            handle_table().revoke_object(pid, object_id, ObjectType::File);
        }
    });
}

fn driver_registry() -> &'static mut DriverRegistry {
    // SAFETY: the registry is initialized and mutated during single-threaded boot only.
    unsafe { &mut *(&raw mut DRIVER_REGISTRY) }
}

fn network_recovery() -> &'static mut RecoveryController<1> {
    // SAFETY: all controller transitions are serialized by the kernel lock.
    unsafe { &mut *(&raw mut NETWORK_RECOVERY) }
}

fn block_recovery() -> &'static mut RecoveryController<1> {
    // SAFETY: all controller transitions are serialized by the kernel lock.
    unsafe { &mut *(&raw mut BLOCK_RECOVERY) }
}

fn gpu_recovery() -> &'static mut RecoveryController<1> {
    // SAFETY: all controller transitions are serialized by the kernel lock.
    unsafe { &mut *(&raw mut GPU_RECOVERY) }
}

fn input_recovery() -> &'static mut RecoveryController<2> {
    // SAFETY: all controller transitions are serialized by the kernel lock.
    unsafe { &mut *(&raw mut INPUT_RECOVERY) }
}

fn irq_table() -> &'static mut InterruptTable {
    // SAFETY: registration is IRQ-serialized; dispatch runs with IRQs masked.
    unsafe { &mut *(&raw mut IRQ_TABLE) }
}

fn deferred_work() -> &'static mut DeferredWorkQueue {
    // SAFETY: queue operations are serialized by the single-CPU kernel lock.
    unsafe { &mut *(&raw mut DEFERRED_WORK) }
}

fn timekeeper() -> &'static mut Timekeeper {
    // SAFETY: initialized once before IRQs are enabled; subsequent access is serialized.
    unsafe {
        (*(&raw mut TIMEKEEPER))
            .as_mut()
            .expect("timekeeper initialized")
    }
}

fn deadlines() -> &'static mut DeadlineQueue {
    // SAFETY: queue operations are serialized by the single-CPU kernel lock.
    unsafe { &mut *(&raw mut DEADLINES) }
}

/// Register and enable a shared GIC interrupt. Handlers must be bounded and nonblocking.
pub fn register_irq(id: u32, handler: IrqHandler) -> Result<(), IrqError> {
    locked(|| {
        irq_table().register(id, handler)?;
        let gic = unsafe { (*(&raw const GIC)).as_ref() };
        let Some(gic) = gic else {
            let _ = irq_table().unregister(id);
            return Err(IrqError::NotRegistered);
        };
        if gic.enable_irq(id).is_err() {
            let _ = irq_table().unregister(id);
            return Err(IrqError::InvalidId);
        }
        irq_table().set_enabled(id, true)
    })
}

/// Disable and unregister a previously registered shared interrupt.
pub fn unregister_irq(id: u32) -> Result<(), IrqError> {
    locked(|| {
        let gic = unsafe { (*(&raw const GIC)).as_ref() };
        let Some(gic) = gic else {
            return Err(IrqError::NotRegistered);
        };
        gic.disable_irq(id).map_err(|_| IrqError::InvalidId)?;
        irq_table().unregister(id)
    })
}

fn wake_deferred_worker_locked() {
    if let Some(slot) = unsafe { DEFERRED_WORKER_SLOT } {
        let _ = sched().wake(slot);
    }
}

/// Queue bounded work for execution by the dedicated kernel worker, outside IRQ context.
pub fn defer_work(handler: DeferredHandler, argument: u64) -> Result<(), WorkQueueError> {
    locked(|| {
        deferred_work().enqueue(handler, argument)?;
        wake_deferred_worker_locked();
        Ok(())
    })
}

extern "C" fn deferred_worker_entry(_: usize) {
    loop {
        if run_deferred_work(4) == 0 {
            let should_block = locked(|| {
                if deferred_work().is_empty() {
                    sched().block_current();
                    true
                } else {
                    false
                }
            });
            if should_block {
                arch::syscall(SYS_YIELD, 0);
            }
        }
    }
}

/// Run at most budget queued callbacks without holding the kernel IRQ lock.
pub fn run_deferred_work(budget: usize) -> usize {
    let mut completed = 0;
    while completed < budget {
        let item = locked(|| deferred_work().pop());
        let Some((handler, argument)) = item else {
            break;
        };
        handler(argument);
        completed += 1;
    }
    completed
}

/// Return monotonic nanoseconds since kernel timekeeping initialization.
pub fn monotonic_ns() -> u64 {
    locked(|| timekeeper().update(arch::counter()))
}

/// Recover the single boot-discovered VirtIO network device after a TX timeout.
/// The uncertain frame is deliberately not replayed; userspace receives failure
/// for that send and may issue a new operation after recovery completes.
fn recover_network_after_timeout() -> bool {
    let now = monotonic_ns();
    let started = locked(|| {
        network_recovery().begin_fault(NETWORK_RECOVERY_KEY, FaultClass::Timeout, now, 0)
    });
    if started != Ok(RecoveryState::Quiescing) {
        return false;
    }

    // The controller bounds this to two reset/reinitialization attempts. No
    // packet is resent because a timed-out TX may already have reached the peer.
    for attempt in 0..2 {
        let quiesce = locked(crate::virtio_net::quiesce_for_recovery);
        if quiesce.is_err() {
            let _ = locked(|| network_recovery().fail(NETWORK_RECOVERY_KEY));
            return false;
        }
        if attempt == 0
            && locked(|| network_recovery().mark_quiesced(NETWORK_RECOVERY_KEY)).is_err()
        {
            let _ = locked(|| network_recovery().fail(NETWORK_RECOVERY_KEY));
            return false;
        }
        let now = monotonic_ns();
        if locked(|| network_recovery().begin_reset(NETWORK_RECOVERY_KEY, now)).is_err() {
            let _ = locked(|| network_recovery().fail(NETWORK_RECOVERY_KEY));
            return false;
        }
        let reset = locked(crate::virtio_net::reinitialize_after_recovery);
        let now = monotonic_ns();
        let state =
            locked(|| network_recovery().finish_reset(NETWORK_RECOVERY_KEY, reset.is_ok(), now, 0));
        match state {
            Ok(RecoveryState::Active) => return true,
            Ok(RecoveryState::ResetPending) => continue,
            _ => return false,
        }
    }
    false
}

/// Recover the single boot-discovered VirtIO block device after a request timeout.
/// The request is never replayed: a timed-out write may already have reached media.
fn recover_gpu_after_timeout() -> bool {
    let now = monotonic_ns();
    let started =
        locked(|| gpu_recovery().begin_fault(GPU_RECOVERY_KEY, FaultClass::Timeout, now, 0));
    if started != Ok(RecoveryState::Quiescing) {
        return false;
    }
    // A timed-out command may have reached the device. Reset and rebuild only;
    // never replay the ambiguous transfer/flush command or the user's frame.
    for attempt in 0..2 {
        if locked(crate::virtio_gpu::quiesce_for_recovery).is_err() {
            let _ = locked(|| gpu_recovery().fail(GPU_RECOVERY_KEY));
            return false;
        }
        if attempt == 0 && locked(|| gpu_recovery().mark_quiesced(GPU_RECOVERY_KEY)).is_err() {
            let _ = locked(|| gpu_recovery().fail(GPU_RECOVERY_KEY));
            return false;
        }
        let now = monotonic_ns();
        if locked(|| gpu_recovery().begin_reset(GPU_RECOVERY_KEY, now)).is_err() {
            let _ = locked(|| gpu_recovery().fail(GPU_RECOVERY_KEY));
            return false;
        }
        let reset = locked(crate::virtio_gpu::reinitialize_after_recovery);
        let now = monotonic_ns();
        let state = locked(|| gpu_recovery().finish_reset(GPU_RECOVERY_KEY, reset.is_ok(), now, 0));
        match state {
            Ok(RecoveryState::Active) => return true,
            Ok(RecoveryState::ResetPending) => continue,
            _ => return false,
        }
    }
    false
}

/// Recover only the input device whose queue faulted. A failed keyboard
/// remains quarantined without disabling a healthy pointer, and vice versa.
fn recover_input_after_fault(device_id: u32) -> bool {
    let index = match device_id.checked_sub(1) {
        Some(index) if (index as usize) < INPUT_RECOVERY_KEYS.len() => index as usize,
        _ => return false,
    };
    let key = INPUT_RECOVERY_KEYS[index];
    let now = monotonic_ns();
    let started = locked(|| input_recovery().begin_fault(key, FaultClass::Transient, now, 0));
    if started != Ok(RecoveryState::Quiescing) {
        return false;
    }

    // Two bounded reset/rebuild attempts. Input events are never synthesized
    // or replayed; the queue is reconstructed empty after reset acknowledgement.
    for attempt in 0..2 {
        if locked(|| crate::virtio_input::quiesce_for_recovery(device_id)).is_err() {
            let _ = locked(|| input_recovery().fail(key));
            return false;
        }
        if attempt == 0 && locked(|| input_recovery().mark_quiesced(key)).is_err() {
            let _ = locked(|| input_recovery().fail(key));
            return false;
        }
        let now = monotonic_ns();
        if locked(|| input_recovery().begin_reset(key, now)).is_err() {
            let _ = locked(|| input_recovery().fail(key));
            return false;
        }
        let rebuilt = locked(|| crate::virtio_input::reinitialize_after_recovery(device_id));
        let now = monotonic_ns();
        let state = locked(|| input_recovery().finish_reset(key, rebuilt.is_ok(), now, 0));
        match state {
            Ok(RecoveryState::Active) => return true,
            Ok(RecoveryState::ResetPending) => continue,
            _ => return false,
        }
    }
    false
}

fn gpu_timeout_recovery_self_test() {
    if !crate::virtio_gpu::GPU_TIMEOUT_TEST_ENABLED {
        return;
    }
    crate::virtio_gpu::arm_timeout_injection();
    let timed_out = matches!(
        locked(crate::virtio_gpu::present_logical_frame),
        Err(crate::virtio_gpu::GpuError::CommandTimeout)
    ) && locked(crate::virtio_gpu::timeout_injection_fired);
    let recovered =
        timed_out && recover_gpu_after_timeout() && locked(crate::virtio_gpu::is_initialized);
    if !recovered {
        kprintln!("[FAIL] VirtIO GPU injected timeout recovery and no-replay qualification");
        fatal("VirtIO GPU timeout fault-injection qualification failed");
    }
    kprintln!("[ ok ] VirtIO GPU post-notify timeout observed exactly once");
    kprintln!("[ ok ] VirtIO GPU reset, DMA revocation and queue/resource/scanout rebuild");
    kprintln!(
        "virtio-gpu: injected post-notify timeout recovery PASS; ambiguous frame not replayed"
    );
}

fn network_timeout_recovery_self_test() {
    if !crate::virtio_net::NET_TIMEOUT_TEST_ENABLED {
        return;
    }
    let Some(configuration) = locked(crate::virtio_net::configuration) else {
        fatal("VirtIO network timeout qualification has no DHCP configuration");
    };
    // A private experimental EtherType avoids eliciting a response from the
    // QEMU user network. The injected TX is intentionally never replayed.
    let mut frame = [0u8; 60];
    frame[..6].fill(0xff);
    frame[6..12].copy_from_slice(&configuration.mac);
    frame[12..14].copy_from_slice(&[0x88, 0xb5]);
    frame[14..18].copy_from_slice(b"NEB1");

    crate::virtio_net::arm_timeout_injection();
    let timed_out = matches!(
        locked(|| crate::virtio_net::send_frame(&frame)),
        Err(crate::virtio_net::NetError::TxTimeout)
    ) && locked(crate::virtio_net::timeout_injection_fired);
    let recovered = timed_out && recover_network_after_timeout();
    // This is a new independent frame, not a replay of the ambiguous TX.
    frame[14..18].copy_from_slice(b"NEB2");
    let usable = recovered && locked(|| crate::virtio_net::send_frame(&frame)).is_ok();
    if !usable {
        kprintln!("[FAIL] VirtIO network injected TX timeout recovery");
        fatal("VirtIO network timeout fault-injection qualification failed");
    }
    kprintln!(
        "virtio-net: injected post-notify TX timeout recovery PASS; uncertain frame not replayed"
    );
}

fn block_timeout_recovery_self_test() {
    if !crate::virtio_blk::BLOCK_TIMEOUT_TEST_ENABLED {
        return;
    }
    let mut sector = [0xa5u8; 512];
    crate::virtio_blk::arm_timeout_injection();
    let timed_out = matches!(
        locked(|| crate::virtio_blk::read_sector(0, &mut sector)),
        Err(crate::virtio_blk::BlockError::Timeout)
    ) && locked(crate::virtio_blk::timeout_injection_fired)
        && sector.iter().all(|byte| *byte == 0xa5);
    let recovered = timed_out && recover_block_after_timeout();
    // A fresh read after queue reconstruction proves the device is usable;
    // the ambiguous request itself is never reissued by the recovery path.
    let usable = recovered && locked(|| crate::virtio_blk::read_sector(0, &mut sector)).is_ok();
    if !usable {
        kprintln!("[FAIL] VirtIO block injected read timeout recovery");
        fatal("VirtIO block timeout fault-injection qualification failed");
    }
    kprintln!(
        "virtio-blk: injected post-notify read timeout recovery PASS; original request not replayed"
    );
}

fn input_timeout_recovery_self_test(event: &UserInputEvent) {
    if !crate::virtio_input::INPUT_FAULT_TEST_ENABLED
        || event.event_type != 1
        || event.code != 30
        || event.value != 1
        || INPUT_TIMEOUT_TEST_DONE.swap(true, SeqCst)
    {
        return;
    }
    let device_id = event.device_id;
    let armed = locked(|| crate::virtio_input::arm_fault_injection(device_id));
    // A short key press can leave its release completion queued behind the
    // injected fault. Drain at most both devices' bounded queue capacity until
    // the malformed completion reaches the head of this device's used ring.
    let mut fault = None;
    let mut polling_ok = armed;
    for _ in 0..16 {
        if !matches!(locked(crate::virtio_input::poll_event), Ok(_)) {
            polling_ok = false;
            break;
        }
        fault = locked(crate::virtio_input::take_faulted_device);
        if fault.is_some() {
            break;
        }
    }
    let injected = polling_ok
        && fault
            == Some((
                device_id,
                crate::virtio_input::InputError::InvalidCompletion,
            ))
        && locked(|| crate::virtio_input::fault_injection_fired(device_id));
    let recovered = injected && recover_input_after_fault(device_id);
    let healthy = recovered
        && matches!(locked(crate::virtio_input::poll_event), Ok(_))
        && locked(crate::virtio_input::take_faulted_device).is_none();
    if !healthy {
        kprintln!("[FAIL] VirtIO input injected used-ring fault recovery");
        fatal("VirtIO input fault-injection qualification failed");
    }
    kprintln!(
        "virtio-input: injected malformed completion recovery PASS; events not fabricated or replayed"
    );
}

fn recover_block_after_timeout() -> bool {
    let now = monotonic_ns();
    let started =
        locked(|| block_recovery().begin_fault(BLOCK_RECOVERY_KEY, FaultClass::Timeout, now, 0));
    if started != Ok(RecoveryState::Quiescing) {
        return false;
    }

    // A completion timeout leaves the request outcome ambiguous. Reset first,
    // then rebuild the queue; never issue the original read or write again.
    for attempt in 0..2 {
        let quiesce = locked(crate::virtio_blk::quiesce_for_recovery);
        if quiesce.is_err() {
            let _ = locked(|| block_recovery().fail(BLOCK_RECOVERY_KEY));
            return false;
        }
        if attempt == 0 && locked(|| block_recovery().mark_quiesced(BLOCK_RECOVERY_KEY)).is_err() {
            let _ = locked(|| block_recovery().fail(BLOCK_RECOVERY_KEY));
            return false;
        }
        let now = monotonic_ns();
        if locked(|| block_recovery().begin_reset(BLOCK_RECOVERY_KEY, now)).is_err() {
            let _ = locked(|| block_recovery().fail(BLOCK_RECOVERY_KEY));
            return false;
        }
        let reset = locked(crate::virtio_blk::reinitialize_after_recovery);
        let now = monotonic_ns();
        let state =
            locked(|| block_recovery().finish_reset(BLOCK_RECOVERY_KEY, reset.is_ok(), now, 0));
        match state {
            Ok(RecoveryState::Active) => return true,
            Ok(RecoveryState::ResetPending) => continue,
            _ => return false,
        }
    }
    false
}

pub fn schedule_deadline(at_ns: u64, tag: u64) -> Result<TimerId, TimeError> {
    locked(|| {
        let now = timekeeper().update(arch::counter());
        let id = deadlines().schedule_at(at_ns, tag)?;
        arm_next_timer_locked(now);
        Ok(id)
    })
}

/// Schedule a callback for an absolute monotonic deadline. The callback is transferred
/// to the deferred-work queue by the timer IRQ and never runs in interrupt context.
pub fn schedule_deadline_callback(
    at_ns: u64,
    handler: DeadlineHandler,
    argument: u64,
) -> Result<TimerId, TimeError> {
    locked(|| {
        let now = timekeeper().update(arch::counter());
        let id = deadlines().schedule_callback_at(at_ns, handler, argument)?;
        arm_next_timer_locked(now);
        Ok(id)
    })
}

fn wake_thread_deadline(argument: u64) {
    let slot = (argument & 0xff) as usize;
    let generation = (argument >> 8) as u32;
    locked(|| {
        let _ = sched().wake_if_generation(slot, generation);
    });
}

/// Schedule a generation-safe wakeup for a blocked or sleeping scheduler slot.
pub fn schedule_thread_wakeup(slot: usize, at_ns: u64) -> Result<TimerId, TimeError> {
    let generation = locked(|| {
        if slot == 0 || slot >= MAX_THREADS {
            return Err(TimeError::InvalidTimer);
        }
        let thread = &sched().threads[slot];
        if !matches!(
            thread.state,
            ThreadState::Blocked | ThreadState::Sleeping(_)
        ) {
            return Err(TimeError::InvalidTimer);
        }
        sched().generation(slot).ok_or(TimeError::InvalidTimer)
    })?;
    let argument = ((generation as u64) << 8) | slot as u64;
    schedule_deadline_callback(at_ns, wake_thread_deadline, argument)
}

pub fn cancel_deadline(id: TimerId) -> Result<u64, TimeError> {
    locked(|| {
        let tag = deadlines().cancel(id)?;
        let now = timekeeper().update(arch::counter());
        arm_next_timer_locked(now);
        Ok(tag)
    })
}

/// Retrieve a completed non-callback deadline. Callback deadlines are dispatched
/// automatically through deferred work.
pub fn pop_expired_deadline(now_ns: u64) -> Option<(TimerId, u64)> {
    locked(|| deadlines().pop_expired(now_ns))
}

fn arm_next_timer_locked(now_ns: u64) {
    let next_tick = unsafe { NEXT_TICK_NS };
    let deadline = deadlines().next_deadline_after(now_ns);
    let next = deadline.map_or(next_tick, |deadline| deadline.min(next_tick));
    let delta_ns = next.saturating_sub(now_ns).max(1);
    let scaled = (delta_ns as u128) * (timekeeper().frequency() as u128);
    let ticks = (scaled + 999_999_999) / 1_000_000_000;
    let reload = ticks.clamp(1, i32::MAX as u128) as u64;
    arch::timer_arm(reload);
}

fn collect_expired_deadlines(now_ns: u64) {
    locked(|| {
        while deferred_work().remaining_capacity() != 0 {
            let Some((_, handler, argument)) = deadlines().pop_expired_callback(now_ns) else {
                break;
            };
            if deferred_work().enqueue(handler, argument).is_err() {
                fatal("deferred deadline queue capacity changed unexpectedly");
            }
        }
        if !deferred_work().is_empty() {
            wake_deferred_worker_locked();
        }
        arm_next_timer_locked(now_ns);
    });
}

fn frames() -> &'static mut FramePool<'static> {
    // SAFETY: as for `sched`; FRAMES is set during boot before any use.
    unsafe { (*(&raw mut FRAMES)).as_mut().expect("frames") }
}

pub fn with_frames<R>(f: impl FnOnce(&mut FramePool<'static>) -> R) -> R {
    locked(|| f(frames()))
}

/// Drain address-space releases deferred by earlier user-process exits.
/// The caller must be running under the kernel root; an active process root is
/// never destroyed. This is also used to establish a stable frame baseline in
/// the boot-time process-reclamation qualification.
pub fn reclaim_pending_user_images() -> bool {
    locked(|| {
        let active = unsafe { ACTIVE_SPACE };
        for slot in 1..MAX_THREADS {
            let pending = unsafe { PENDING_ADDRESS_SPACE_RELEASE[slot] };
            if pending && slot != active {
                release_user_image_locked(slot);
            }
        }
        (1..MAX_THREADS).all(|slot| !unsafe { PENDING_ADDRESS_SPACE_RELEASE[slot] })
    })
}

/// Reclaim kernel stacks belonging to dead threads once the caller is running
/// on a different stack. Zombie user processes retain their stacks until reap.
pub fn reclaim_dead_kernel_stacks() -> bool {
    locked(|| {
        let current = sched().current;
        let mut released = true;
        for slot in 1..MAX_THREADS {
            if slot == current || sched().threads[slot].state != ThreadState::Dead {
                continue;
            }
            let stack = unsafe { KSTACKS[slot] };
            if stack == 0 {
                continue;
            }
            if frames().free_contig(stack, STACK_FRAMES).is_err() {
                released = false;
            } else {
                unsafe { KSTACKS[slot] = 0 };
            }
        }
        released
    })
}

/// Physical root for a live dynamic process address space, if the slot has one.
/// Called by the architecture switch path with IRQs masked.
pub fn address_space_root(slot: usize) -> Option<u64> {
    if slot == 0 || slot >= MAX_THREADS {
        return None;
    }
    // SAFETY: ADDRESS_SPACES is mutated only under the kernel lock/IRQ mask.
    unsafe {
        let space = ADDRESS_SPACES[slot];
        (!space.is_null()).then(|| (*space).root_physical())
    }
}

/// Create a managed address space for an ELF process and seed its root with
/// this slot's existing kernel mappings before the process can be scheduled.
fn create_user_address_space_locked(slot: usize, owner: u64) -> Result<(), ()> {
    if slot == 0 || slot >= MAX_THREADS || !unsafe { ADDRESS_SPACES[slot].is_null() } {
        return Err(());
    }
    let layout = Layout::new::<AddressSpace>();
    // The metadata object is heap-backed; keeping eight 512-entry maps in .bss
    // would violate the ARMv7-A first-megabyte image constraint.
    let allocation = unsafe { (&mut *(&raw mut KERNEL_HEAP)).allocate(layout) }.ok_or(())?;
    let pointer = allocation.as_ptr().cast::<AddressSpace>();
    #[cfg(target_arch = "aarch64")]
    let created = with_frames(|pool| -> Result<(), ()> {
        let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
        let mut backend = Aarch64PageTableBackend::new(pool, state);
        // SAFETY: allocation has the exact size/alignment of AddressSpace and is
        // exclusively owned until it is published in ADDRESS_SPACES.
        let destination = unsafe { &mut *pointer.cast::<core::mem::MaybeUninit<AddressSpace>>() };
        AddressSpace::create_in_place(
            destination,
            &mut backend,
            owner,
            &[30, 21, 12],
            &[512, 512, 512],
        )
        .map_err(|_| ())?;
        let space = unsafe { &mut *pointer };
        if arch::seed_user_address_space(slot, space.root_physical()).is_err() {
            space.destroy(&mut backend).map_err(|_| ())?;
            return Err(());
        }
        Ok(())
    });
    #[cfg(target_arch = "arm")]
    let created = with_frames(|pool| -> Result<(), ()> {
        let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
        let mut backend = Armv7PageTableBackend::new(pool, state);
        // SAFETY: allocation has the exact size/alignment of AddressSpace and is
        // exclusively owned until it is published in ADDRESS_SPACES.
        let destination = unsafe { &mut *pointer.cast::<core::mem::MaybeUninit<AddressSpace>>() };
        AddressSpace::create_in_place(destination, &mut backend, owner, &[20, 12], &[4096, 256])
            .map_err(|_| ())?;
        let space = unsafe { &mut *pointer };
        if arch::seed_user_address_space(slot, space.root_physical()).is_err() {
            space.destroy(&mut backend).map_err(|_| ())?;
            return Err(());
        }
        Ok(())
    });
    if created.is_err() {
        // SAFETY: the heap allocation is exclusively owned here; AddressSpace has no Drop.
        unsafe {
            (&mut *(&raw mut KERNEL_HEAP))
                .deallocate(allocation, layout)
                .unwrap_or_else(|_| fatal("address-space metadata rollback failed"));
        }
        return Err(());
    }
    // SAFETY: caller holds the kernel lock and create_in_place initialized the object.
    unsafe {
        ADDRESS_SPACES[slot] = pointer;
    }
    Ok(())
}

fn user_page_permissions(kind: Kind) -> Permissions {
    Permissions {
        user: true,
        writable: kind == Kind::UserData,
        executable: kind == Kind::UserText,
        device: false,
    }
}

/// Transfer a freshly allocated page lease into the process address-space object.
fn map_managed_user_page_locked(
    slot: usize,
    virtual_address: u64,
    lease: FrameLease,
    kind: Kind,
) -> Result<(), ()> {
    if slot == 0 || slot >= MAX_THREADS {
        return Err(());
    }
    let permissions = user_page_permissions(kind);
    #[cfg(target_arch = "aarch64")]
    return with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
        let mut backend = Aarch64PageTableBackend::new(pool, state);
        // SAFETY: caller holds the kernel lock; address-space slot ownership is stable.
        let pointer = unsafe { ADDRESS_SPACES[slot] };
        if pointer.is_null() {
            return Err(());
        }
        match unsafe { &mut *pointer }.map_page(&mut backend, virtual_address, lease, permissions) {
            Ok(()) => Ok(()),
            Err(error) => {
                kprintln!(
                    "managed user map failed: arch=aarch64 slot={} va={:#x} pa={:#x} error={:?}",
                    slot,
                    virtual_address,
                    lease.address,
                    error,
                );
                Err(())
            }
        }
    });
    #[cfg(target_arch = "arm")]
    with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
        let mut backend = Armv7PageTableBackend::new(pool, state);
        // SAFETY: caller holds the kernel lock; address-space slot ownership is stable.
        let pointer = unsafe { ADDRESS_SPACES[slot] };
        if pointer.is_null() {
            return Err(());
        }
        match unsafe { &mut *pointer }.map_page(&mut backend, virtual_address, lease, permissions) {
            Ok(()) => Ok(()),
            Err(error) => {
                kprintln!(
                    "managed user map failed: arch=armv7 slot={} va={:#x} pa={:#x} error={:?}",
                    slot,
                    virtual_address,
                    lease.address,
                    error,
                );
                Err(())
            }
        }
    })
}

/// Create a managed process root and map its private four-page user stack.
/// The page immediately below the stack remains an unmapped guard.
fn initialize_user_stack_locked(slot: usize, owner: u64) -> Option<u64> {
    const USER_STACK_PAGES: u64 = 4;
    let (base, top) = arch::user_stack(slot);
    if !base.is_multiple_of(PAGE) || top.checked_sub(base) != Some(USER_STACK_PAGES * PAGE) {
        return None;
    }
    create_user_address_space_locked(slot, owner).ok()?;
    let mut virtual_address = base;
    while virtual_address < top {
        let lease = frames().alloc_owned(owner)?;
        // SAFETY: this lease uniquely owns the stack page before it is installed.
        unsafe { core::ptr::write_bytes(lease.address as usize as *mut u8, 0, PAGE as usize) };
        if map_managed_user_page_locked(slot, virtual_address, lease, Kind::UserData).is_err() {
            if frames().release_lease(owner, lease).is_err() {
                fatal("user stack frame rollback failed");
            }
            return None;
        }
        virtual_address += PAGE;
    }
    Some(top)
}

/// Confirm concurrently live user processes map the shared stack VA to distinct frames.
fn verify_user_stack_isolation_locked(slot: usize) -> bool {
    let stack_va = arch::user_stack(slot).0;
    #[cfg(target_arch = "aarch64")]
    let isolated = with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
        let backend = Aarch64PageTableBackend::new(pool, state);
        let current = unsafe { ADDRESS_SPACES[slot] };
        if current.is_null() {
            return false;
        }
        let Ok(current_pa) = (unsafe { &*current }).translate(&backend, stack_va) else {
            return false;
        };
        for other in 1..MAX_THREADS {
            if other == slot || !unsafe { IS_USER[other] } {
                continue;
            }
            let pointer = unsafe { ADDRESS_SPACES[other] };
            if pointer.is_null() {
                continue;
            }
            if let Ok(other_pa) = (unsafe { &*pointer }).translate(&backend, stack_va) {
                if (other_pa & !(PAGE - 1)) == (current_pa & !(PAGE - 1)) {
                    return false;
                }
                USER_STACK_ISOLATION_TESTED.store(true, SeqCst);
            }
        }
        true
    });
    #[cfg(target_arch = "arm")]
    let isolated = with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
        let backend = Armv7PageTableBackend::new(pool, state);
        let current = unsafe { ADDRESS_SPACES[slot] };
        if current.is_null() {
            return false;
        }
        let Ok(current_pa) = (unsafe { &*current }).translate(&backend, stack_va) else {
            return false;
        };
        for other in 1..MAX_THREADS {
            if other == slot || !unsafe { IS_USER[other] } {
                continue;
            }
            let pointer = unsafe { ADDRESS_SPACES[other] };
            if pointer.is_null() {
                continue;
            }
            if let Ok(other_pa) = (unsafe { &*pointer }).translate(&backend, stack_va) {
                if (other_pa & !(PAGE - 1)) == (current_pa & !(PAGE - 1)) {
                    return false;
                }
                USER_STACK_ISOLATION_TESTED.store(true, SeqCst);
            }
        }
        true
    });
    isolated
}

pub fn user_stack_isolation_tested() -> bool {
    USER_STACK_ISOLATION_TESTED.load(SeqCst)
}

fn unmap_managed_user_page_locked(slot: usize, virtual_address: u64) -> Result<u64, ()> {
    if slot == 0 || slot >= MAX_THREADS {
        return Err(());
    }
    #[cfg(target_arch = "aarch64")]
    return with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
        let mut backend = Aarch64PageTableBackend::new(pool, state);
        // SAFETY: caller holds the kernel lock.
        let pointer = unsafe { ADDRESS_SPACES[slot] };
        if pointer.is_null() {
            return Err(());
        }
        let space = unsafe { &mut *pointer };
        let physical = space.translate(&backend, virtual_address).map_err(|_| ())?;
        space
            .unmap_page(&mut backend, virtual_address)
            .map_err(|_| ())?;
        Ok(physical & !(PAGE - 1))
    });
    #[cfg(target_arch = "arm")]
    with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
        let mut backend = Armv7PageTableBackend::new(pool, state);
        // SAFETY: caller holds the kernel lock.
        let pointer = unsafe { ADDRESS_SPACES[slot] };
        if pointer.is_null() {
            return Err(());
        }
        let space = unsafe { &mut *pointer };
        let physical = space.translate(&backend, virtual_address).map_err(|_| ())?;
        space
            .unmap_page(&mut backend, virtual_address)
            .map_err(|_| ())?;
        Ok(physical & !(PAGE - 1))
    })
}

fn protect_managed_user_page_locked(
    slot: usize,
    virtual_address: u64,
    kind: Kind,
) -> Result<(), ()> {
    if slot == 0 || slot >= MAX_THREADS {
        return Err(());
    }
    let permissions = user_page_permissions(kind);
    #[cfg(target_arch = "aarch64")]
    return with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
        let mut backend = Aarch64PageTableBackend::new(pool, state);
        // SAFETY: caller holds the kernel lock.
        let pointer = unsafe { ADDRESS_SPACES[slot] };
        if pointer.is_null() {
            return Err(());
        }
        unsafe { &mut *pointer }
            .protect_page(&mut backend, virtual_address, permissions)
            .map_err(|_| ())
    });
    #[cfg(target_arch = "arm")]
    with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
        let mut backend = Armv7PageTableBackend::new(pool, state);
        // SAFETY: caller holds the kernel lock.
        let pointer = unsafe { ADDRESS_SPACES[slot] };
        if pointer.is_null() {
            return Err(());
        }
        unsafe { &mut *pointer }
            .protect_page(&mut backend, virtual_address, permissions)
            .map_err(|_| ())
    })
}

fn destroy_user_address_space_locked(slot: usize) -> Result<(), ()> {
    if slot == 0 || slot >= MAX_THREADS {
        return Err(());
    }
    // SAFETY: caller holds the kernel lock and has stopped the process from running.
    let pointer = unsafe { ADDRESS_SPACES[slot] };
    if pointer.is_null() {
        return Ok(());
    }
    #[cfg(target_arch = "aarch64")]
    let result = with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
        let mut backend = Aarch64PageTableBackend::new(pool, state);
        unsafe { &mut *pointer }
            .destroy(&mut backend)
            .map_err(|_| ())
    });
    #[cfg(target_arch = "arm")]
    let result = with_frames(|pool| {
        let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
        let mut backend = Armv7PageTableBackend::new(pool, state);
        unsafe { &mut *pointer }
            .destroy(&mut backend)
            .map_err(|_| ())
    });
    if result.is_ok() {
        // SAFETY: the address space has released its page-table tree and is no longer live.
        unsafe {
            ADDRESS_SPACES[slot] = core::ptr::null_mut();
            core::ptr::drop_in_place(pointer);
            let allocation = NonNull::new_unchecked(pointer.cast::<u8>());
            (&mut *(&raw mut KERNEL_HEAP))
                .deallocate(allocation, Layout::new::<AddressSpace>())
                .unwrap_or_else(|_| fatal("address-space metadata deallocation failed"));
        }
    }
    result
}

pub fn psci_conduit() -> PsciConduit {
    // SAFETY: written once during single-threaded boot.
    unsafe { PSCI }
}

pub fn tick_reload() -> u64 {
    // SAFETY: written once during single-threaded boot.
    unsafe { TICK_RELOAD }
}

pub fn poweroff() -> ! {
    let _ = arch::psci(psci_conduit(), 0x8400_0008); // SYSTEM_OFF
    arch::park()
}

fn fatal(why: &str) -> ! {
    kprintln!("NEBULA FATAL: {why}");
    poweroff()
}

fn early_console_init() {
    virt::uart_init();
}

fn cpu_architecture_init() {
    if arch::privilege() != 1 || !arch::required_features_ok() {
        fatal(
            "CPU is not in the required EL1/SVC execution environment or lacks required timer/MMU features",
        );
    }
}

fn discover_platform(blob: &[u8]) -> fdt::BootInfo {
    match fdt::parse(blob) {
        Ok(info) => info,
        Err(error) => {
            kprintln!("device tree error: {error:?}");
            fatal("device tree rejected");
        }
    }
}

fn architecture_mmu_init(
    banks: &[(u64, u64)],
    reserved: &[(u64, u64)],
    mmio: &[(u64, u64)],
) -> u64 {
    match arch::mmu_enable(banks, reserved, mmio) {
        Ok(mapped) => mapped,
        Err(error) => fatal(error),
    }
}

// ---- boot ---------------------------------------------------------------------------
#[unsafe(no_mangle)]
pub extern "C" fn kmain(dtb_ptr: usize) -> ! {
    early_console_init();
    kprintln!(
        "Nebula Mobile {} ({}) - privilege level {}",
        env!("CARGO_PKG_VERSION"),
        arch::NAME,
        arch::privilege()
    );
    cpu_architecture_init();
    let dtb = dtb_ptr as u64;
    let Some(limit) = RAM_BASE.checked_add(arch::MAX_RAM) else {
        fatal("platform RAM range overflow");
    };
    let Some(header_end) = dtb.checked_add(40) else {
        fatal("device tree pointer overflow");
    };
    if !dtb.is_multiple_of(8) || dtb < RAM_BASE || header_end > limit {
        fatal("invalid device tree handoff pointer");
    }
    let image =
        AddressRange::from_base_size(arch::image_start(), arch::image_end() - arch::image_start())
            .unwrap_or_else(|_| fatal("invalid kernel image range"));
    let header_range = AddressRange::from_base_size(dtb, 40)
        .unwrap_or_else(|_| fatal("invalid device tree header range"));
    let ram = AddressRange::from_base_size(RAM_BASE, arch::MAX_RAM)
        .unwrap_or_else(|_| fatal("invalid platform RAM range"));
    if !ram.contains(header_range) || header_range.overlaps(image) {
        fatal("device tree header overlaps image or lies outside RAM");
    }
    // SAFETY: the aligned 40-byte header is in RAM and disjoint from the kernel image.
    let total = u32::from_be(unsafe { core::ptr::read((dtb_ptr + 4) as *const u32) }) as u64;
    #[cfg(target_arch = "aarch64")]
    let (boot_arch, boot_level) = (Architecture::Aarch64, ExceptionLevel::El1);
    #[cfg(target_arch = "arm")]
    let (boot_arch, boot_level) = (Architecture::Armv7A, ExceptionLevel::Svc);
    let handoff = BootHandoff {
        architecture: boot_arch,
        entry_level: boot_level,
        dtb_address: dtb,
        dtb_size: total,
    };
    if handoff.validate_level().is_err() {
        fatal("unsupported architecture boot level");
    }
    let dtb_range = handoff
        .validate_dtb(ram, image)
        .unwrap_or_else(|_| fatal("device tree range rejected"));
    // SAFETY: BootHandoff checked alignment, RAM containment, bounded size and image overlap.
    let blob = unsafe { core::slice::from_raw_parts(dtb_ptr as *const u8, total as usize) };
    let info = discover_platform(blob);
    let mut memory_map = MemoryHandoff::new();
    for bank in info.memory_banks.iter().flatten() {
        if memory_map
            .push(bank.base, bank.size, RegionKind::UsableRam)
            .is_err()
        {
            fatal("overlapping or invalid RAM banks in device tree");
        }
    }
    for reserved in info.reserved_regions.iter().flatten() {
        if memory_map
            .push(reserved.base, reserved.size, RegionKind::ReservedRam)
            .is_err()
        {
            fatal("reserved-memory range conflicts with RAM topology");
        }
    }
    for mmio in info.mmio_regions.iter().flatten() {
        if memory_map
            .push(mmio.base, mmio.size, RegionKind::Mmio)
            .is_err()
        {
            fatal("MMIO range conflicts with platform memory topology");
        }
    }
    if memory_map
        .push(
            image.start,
            image.end - image.start,
            RegionKind::KernelImage,
        )
        .is_err()
        || memory_map
            .push(
                dtb_range.start,
                dtb_range.end - dtb_range.start,
                RegionKind::DeviceTree,
            )
            .is_err()
    {
        fatal("kernel image or DTB conflicts with reserved memory");
    }
    if !memory_map.is_in_ram(image)
        || !memory_map.is_in_ram(dtb_range)
        || memory_map.is_usable(image)
        || memory_map.is_usable(dtb_range)
    {
        fatal("boot-owned memory was not safely classified");
    }
    let mut cpu_topology = CpuTopology::new(arch::hardware_cpu_id());
    for hardware_id in info.cpu_hardware_ids.iter().flatten().copied() {
        if hardware_id != arch::hardware_cpu_id()
            && cpu_topology.add_secondary(hardware_id).is_err()
        {
            fatal("invalid or excessive CPU topology in device tree");
        }
    }
    let parked_cpus = cpu_topology.iter().filter(|cpu| !cpu.boot_cpu).count();
    kprintln!(
        "cpu topology: boot MPIDR {:#x}; {} secondary CPUs discovered and parked (SMP disabled)",
        arch::hardware_cpu_id(),
        parked_cpus
    );
    // SAFETY: single-threaded boot.
    unsafe { PSCI = info.psci };
    if let Some(base) = info.uart_base {
        if let Err(e) = virt::uart_configure(base) {
            fatal(e);
        }
    }
    kprintln!(
        "dtb: {:#x} ({} bytes)  ram: {:#x}+{} MiB  cpus(dt): {}  psci: {:?}",
        dtb,
        total,
        info.mem_base,
        info.mem_size >> 20,
        info.cpus,
        info.psci
    );
    kprintln!(
        "fdt devices: pl011 {:#x}, virtio-mmio {}",
        virt::uart_base(),
        info.virtio_count
    );
    if dtb + total > arch::image_start() && dtb < arch::image_end() {
        fatal("device tree overlaps the kernel image");
    }
    if info.memory_count == 0 {
        fatal("device tree contains no usable RAM banks");
    }
    let GicKind::V2 { dist, cpu } = info.gic else {
        kprintln!("gic: {:?}", info.gic);
        fatal("only GICv2 is supported");
    };
    let mut bank_ranges = [(0u64, 0u64); fdt::MAX_MEMORY_BANKS];
    let mut bank_count = 0usize;
    for bank in info.memory_banks.iter().flatten() {
        bank_ranges[bank_count] = (bank.base, bank.size);
        bank_count += 1;
    }
    let mut reserved_ranges = [(0u64, 0u64); fdt::MAX_RESERVED_REGIONS + 1];
    let mut reserved_count = 0usize;
    for region in info.reserved_regions.iter().flatten() {
        reserved_ranges[reserved_count] = (region.base, region.size);
        reserved_count += 1;
    }
    reserved_ranges[reserved_count] = (dtb_range.start, dtb_range.end - dtb_range.start);
    reserved_count += 1;
    let mut mmio_ranges = [(0u64, 0u64); fdt::MAX_MMIO_REGIONS];
    let mut mmio_count = 0usize;
    for region in info.mmio_regions.iter().flatten() {
        mmio_ranges[mmio_count] = (region.base, region.size);
        mmio_count += 1;
    }
    let banks = &bank_ranges[..bank_count];
    let reserved = &reserved_ranges[..reserved_count];
    let mmio = &mmio_ranges[..mmio_count];
    let mapped = architecture_mmu_init(banks, reserved, mmio);
    kprintln!(
        "mmu: on, {} MiB mapped; image {:#x}..{:#x}",
        mapped >> 20,
        arch::image_start(),
        arch::image_end()
    );
    driver_registry()
        .register_driver(DriverDescriptor::new("virtio-mmio-block", None, 2))
        .unwrap_or_else(|error| {
            kprintln!(
                "driver registry: block driver registration failed: {:?}",
                error
            );
            fatal("could not register the VirtIO block driver");
        });
    driver_registry()
        .register_driver(DriverDescriptor::new("virtio-mmio-gpu", None, 16))
        .unwrap_or_else(|error| {
            kprintln!(
                "driver registry: GPU driver registration failed: {:?}",
                error
            );
            fatal("could not register the VirtIO GPU driver");
        });
    driver_registry()
        .register_driver(DriverDescriptor::new("virtio-mmio-net", None, 1))
        .unwrap_or_else(|error| {
            kprintln!(
                "driver registry: network driver registration failed: {:?}",
                error
            );
            fatal("could not register the VirtIO network driver");
        });
    driver_registry()
        .register_driver(DriverDescriptor::new("virtio-mmio-input", None, 18))
        .unwrap_or_else(|error| {
            kprintln!(
                "driver registry: input driver registration failed: {:?}",
                error
            );
            fatal("could not register the VirtIO input driver");
        });
    let mut gpu_device: Option<(u64, u64, nebula_core::drivers::framework::DeviceHandle)> = None;
    for device in info.virtio.iter().flatten() {
        match crate::virtio::probe(device.base, device.size) {
            Ok(found) => {
                kprintln!(
                    "virtio-mmio: {:?} id={} vendor={:#x} base={:#x} irq={:?}",
                    found.kind,
                    found.device_id,
                    found.vendor_id,
                    found.base,
                    device.irq
                );
                let resources = DeviceResources {
                    mmio_base: device.base,
                    mmio_size: device.size,
                    irq: device.irq,
                    irq_shared: false,
                };
                let handle = driver_registry()
                    .discover(found.vendor_id, found.device_id, resources)
                    .unwrap_or_else(|error| {
                        kprintln!(
                            "driver registry: rejected {:?} at {:#x}: {:?}",
                            found.kind,
                            found.base,
                            error
                        );
                        fatal("device resource claim rejected");
                    });
                if let crate::virtio::DeviceKind::Network = found.kind {
                    let driver = driver_registry().bind(handle).unwrap_or_else(|error| {
                        kprintln!("driver registry: network device match failed: {:?}", error);
                        fatal("no driver matched the VirtIO network device");
                    });
                    if driver_registry().begin_probe(handle).is_err() {
                        fatal("invalid VirtIO network driver probe transition");
                    }
                    if driver_registry()
                        .authorize_mmio(handle, found.base, device.size)
                        .is_err()
                    {
                        let _ = driver_registry().fail_probe(handle);
                        fatal("VirtIO network driver MMIO authorization failed");
                    }
                    match crate::virtio_net::initialize(found.base, device.size) {
                        Ok(mac) => match crate::virtio_net::dhcp_smoke_test() {
                            Ok(configuration) => {
                                kprintln!(
                                    "network: DHCP lease {}.{}.{}.{}/{} gateway {}.{}.{}.{} DNS {}.{}.{}.{}",
                                    configuration.address[0],
                                    configuration.address[1],
                                    configuration.address[2],
                                    configuration.address[3],
                                    configuration.prefix,
                                    configuration.gateway[0],
                                    configuration.gateway[1],
                                    configuration.gateway[2],
                                    configuration.gateway[3],
                                    configuration.dns[0],
                                    configuration.dns[1],
                                    configuration.dns[2],
                                    configuration.dns[3]
                                );
                                if driver_registry().activate(handle).is_err()
                                    || driver_registry().snapshot(handle).map(|d| d.state)
                                        != Ok(DeviceState::Active)
                                {
                                    fatal("VirtIO network driver activation transition failed");
                                }
                                if locked(|| network_recovery().register(NETWORK_RECOVERY_KEY, 2))
                                    .is_err()
                                {
                                    fatal("VirtIO network recovery registration failed");
                                }
                                kprintln!(
                                    "driver: {} active; MAC {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}; DHCP discover/offer PASS",
                                    driver,
                                    mac[0],
                                    mac[1],
                                    mac[2],
                                    mac[3],
                                    mac[4],
                                    mac[5]
                                );
                                kprintln!("virtio-net: DHCP discover/offer PASS");
                            }
                            Err(error) => {
                                let _ = driver_registry().fail_probe(handle);
                                kprintln!("virtio-net: DHCP TX/RX smoke test failed: {:?}", error);
                            }
                        },
                        Err(error) => {
                            let _ = driver_registry().fail_probe(handle);
                            kprintln!("virtio-net: initialization failed: {:?}", error);
                        }
                    }
                } else if let crate::virtio::DeviceKind::Block = found.kind {
                    let driver = driver_registry().bind(handle).unwrap_or_else(|error| {
                        kprintln!("driver registry: block device match failed: {:?}", error);
                        fatal("no driver matched the discovered block device");
                    });
                    if driver_registry().begin_probe(handle).is_err() {
                        fatal("invalid VirtIO block driver probe transition");
                    }
                    if driver_registry()
                        .authorize_mmio(handle, found.base, device.size)
                        .is_err()
                    {
                        let _ = driver_registry().fail_probe(handle);
                        fatal("VirtIO block driver MMIO authorization failed");
                    }
                    kprintln!(
                        "driver: {} bound to {:?} at {:#x}; probe started",
                        driver,
                        found.kind,
                        found.base
                    );
                    match crate::virtio_blk::initialize(found.base, device.size) {
                        Ok(capacity) => {
                            if driver_registry().activate(handle).is_err()
                                || driver_registry().snapshot(handle).map(|d| d.state)
                                    != Ok(DeviceState::Active)
                            {
                                fatal("VirtIO block driver activation transition failed");
                            }
                            if locked(|| block_recovery().register(BLOCK_RECOVERY_KEY, 2)).is_err()
                            {
                                fatal("VirtIO block recovery registration failed");
                            }
                            kprintln!(
                                "driver: {} active; MMIO {:#x}+{:#x}, IRQ {:?}, capacity {} sectors",
                                driver,
                                device.base,
                                device.size,
                                device.irq,
                                capacity
                            );
                            if crate::virtio_blk::supports_flush() {
                                match locked(crate::virtio_blk::flush) {
                                    Ok(()) => kprintln!("virtio-blk: flush barrier PASS"),
                                    Err(error) => {
                                        kprintln!("virtio-blk: flush barrier failed: {:?}", error)
                                    }
                                }
                            } else {
                                kprintln!(
                                    "virtio-blk: flush barrier unsupported; durability not claimed"
                                );
                            }
                            // Never write test markers into an attached disk. Mount only
                            // an existing, validated NebulaFS volume; unknown media stays untouched.
                            mount_nebula_filesystem(capacity);
                        }
                        Err(error) => {
                            if driver_registry().fail_probe(handle).is_err() {
                                fatal("VirtIO block driver failure transition rejected");
                            }
                            kprintln!("virtio-blk: initialization failed: {:?}", error)
                        }
                    }
                } else if let crate::virtio::DeviceKind::Gpu = found.kind {
                    let driver = driver_registry().bind(handle).unwrap_or_else(|error| {
                        kprintln!("driver registry: GPU device match failed: {:?}", error);
                        fatal("no driver matched the VirtIO GPU device");
                    });
                    if driver_registry().begin_probe(handle).is_err() {
                        fatal("invalid VirtIO GPU driver probe transition");
                    }
                    if driver_registry()
                        .authorize_mmio(handle, found.base, device.size)
                        .is_err()
                    {
                        let _ = driver_registry().fail_probe(handle);
                        fatal("VirtIO GPU driver MMIO authorization failed");
                    }
                    gpu_device = Some((found.base, device.size, handle));
                    kprintln!(
                        "driver: {} bound to GPU at {:#x}; presentation deferred until managed RAM is ready",
                        driver,
                        found.base
                    );
                } else if let crate::virtio::DeviceKind::Input = found.kind {
                    let driver = driver_registry().bind(handle).unwrap_or_else(|error| {
                        kprintln!("driver registry: input device match failed: {:?}", error);
                        fatal("no driver matched the VirtIO input device");
                    });
                    if driver_registry().begin_probe(handle).is_err() {
                        fatal("invalid VirtIO input driver probe transition");
                    }
                    if driver_registry()
                        .authorize_mmio(handle, found.base, device.size)
                        .is_err()
                    {
                        let _ = driver_registry().fail_probe(handle);
                        fatal("VirtIO input driver MMIO authorization failed");
                    }
                    match crate::virtio_input::initialize(found.base, device.size) {
                        Ok(device_id) => {
                            if driver_registry().activate(handle).is_err()
                                || driver_registry().snapshot(handle).map(|d| d.state)
                                    != Ok(DeviceState::Active)
                            {
                                fatal("VirtIO input driver activation transition failed");
                            }
                            kprintln!(
                                "driver: {} active; input device {} has a bounded polling event queue",
                                driver,
                                device_id
                            );
                            kprintln!("virtio-input: device {} event queue ready", device_id);
                            let key = INPUT_RECOVERY_KEYS[(device_id - 1) as usize];
                            if locked(|| input_recovery().register(key, 2)).is_err() {
                                fatal("VirtIO input recovery registration failed");
                            }
                        }
                        Err(error) => {
                            if driver_registry().fail_probe(handle).is_err() {
                                fatal("VirtIO input driver failure transition rejected");
                            }
                            kprintln!("virtio-input: initialization failed: {:?}", error);
                        }
                    }
                } else {
                    kprintln!(
                        "driver: no registered match for {:?}; device remains discovery-only",
                        found.kind
                    );
                }
            }
            Err(e) => kprintln!(
                "virtio-mmio: rejected base={:#x} size={:#x}: {:?}",
                device.base,
                device.size,
                e
            ),
        }
    }

    let Some(image_aligned) = arch::image_end().checked_add(PAGE - 1) else {
        fatal("kernel image alignment overflow");
    };
    let base = image_aligned & !(PAGE - 1);
    let Some(end) = RAM_BASE.checked_add(mapped) else {
        fatal("mapped RAM range overflow");
    };
    let Some(end) = info
        .memory_banks
        .iter()
        .flatten()
        .filter_map(|bank| bank.base.checked_add(bank.size))
        .max()
        .map(|bank_end| bank_end.min(end))
    else {
        fatal("invalid maximum RAM bank end");
    };
    if base >= end {
        fatal("no allocatable RAM after kernel image");
    }
    let count = ((end - base) / PAGE) as usize;
    // SAFETY: single-threaded boot; BITMAP is used only through FRAMES afterwards.
    unsafe {
        let bits: &'static mut [u64] = &mut *(&raw mut BITMAP);
        let lease_store: &'static mut FrameLeaseStore = &mut *(&raw mut FRAME_LEASE_STORE);
        let Ok(mut fa) = FramePool::new(bits, lease_store, base, count, banks) else {
            fatal("managed frame pool metadata or memory map invalid")
        };
        if dtb
            .checked_add(total)
            .is_some_and(|dtb_end| dtb_end > base && dtb < end)
        {
            if fa.reserve(dtb, total).is_err() {
                fatal("could not reserve device tree frames");
            }
        }
        for region in info.reserved_regions.iter().flatten() {
            if fa.reserve(region.base, region.size).is_err() {
                fatal("could not reserve platform memory region");
            }
        }
        // The fixed user ELF virtual window must never be reused as identity-mapped RAM.
        if fa
            .reserve(elf::USER_MIN, elf::USER_MAX - elf::USER_MIN)
            .is_err()
        {
            fatal("could not reserve user ELF window");
        }
        *(&raw mut FRAMES) = Some(fa);
    }
    // Complete the direct map at 4-KiB granularity for partially covered banks and
    // reserved overlays. Page-table frames come only from ranges already identity mapped.
    let (granular_tables, granular_pages) =
        with_frames(|pool| arch::install_granular_ram_mappings(pool, banks, reserved, base))
            .unwrap_or_else(|error| fatal(error));
    kprintln!(
        "mmu: granular RAM mappings installed ({} tables, {} usable pages)",
        granular_tables,
        granular_pages
    );
    // Allocate the heap arena from managed RAM instead of placing it in .bss.
    // This preserves the A32 boot-image size limit while keeping the arena identity mapped.
    const KERNEL_HEAP_FRAMES: usize = 256; // 1 MiB
    let heap_backing = with_frames(|pool| pool.alloc_contig(KERNEL_HEAP_FRAMES))
        .unwrap_or_else(|| fatal("kernel heap backing allocation failed"));
    let heap_backing = usize::try_from(heap_backing)
        .unwrap_or_else(|_| fatal("kernel heap backing address is not representable"));
    kprintln!(
        "kernel heap backing: {:#x}..{:#x}",
        heap_backing,
        heap_backing + KERNEL_HEAP_FRAMES * PAGE as usize,
    );
    // SAFETY: the frame pool owns these 16 contiguous frames; the identity map covers RAM.
    unsafe {
        let heap = &mut *(&raw mut KERNEL_HEAP);
        if heap
            .initialize(heap_backing as *mut u8, KERNEL_HEAP_FRAMES * PAGE as usize)
            .is_err()
        {
            fatal("kernel heap initialization failed");
        }
    }
    kprintln!("kernel heap: 256 KiB initialized from managed frames (single-CPU serialized)");
    if let Some((gpu_base, gpu_size, gpu_handle)) = gpu_device {
        if let Some(framebuffer_address) =
            with_frames(|pool| pool.alloc_contig(crate::virtio_gpu::FRAMEBUFFER_FRAMES))
        {
            match crate::virtio_gpu::initialize(gpu_base, gpu_size, framebuffer_address) {
                Ok((width, height)) => {
                    if driver_registry().activate(gpu_handle).is_err()
                        || driver_registry().snapshot(gpu_handle).map(|d| d.state)
                            != Ok(DeviceState::Active)
                    {
                        fatal("VirtIO GPU driver activation transition failed");
                    }
                    kprintln!(
                        "driver: VirtIO GPU active; scanout {}x{}; 2D resource attach/set-scanout/transfer/flush PASS",
                        width,
                        height
                    );
                    if locked(|| gpu_recovery().register(GPU_RECOVERY_KEY, 2)).is_err() {
                        fatal("VirtIO GPU recovery registration failed");
                    }
                    kprintln!("virtio-gpu: 2D presentation PASS");
                }
                Err(error) => {
                    if driver_registry().fail_probe(gpu_handle).is_err() {
                        fatal("VirtIO GPU driver failure transition rejected");
                    }
                    kprintln!(
                        "virtio-gpu: initialization/presentation failed: {:?}",
                        error
                    );
                }
            }
        } else {
            if driver_registry().fail_probe(gpu_handle).is_err() {
                fatal("VirtIO GPU framebuffer allocation failure transition rejected");
            }
            kprintln!("virtio-gpu: managed framebuffer allocation failed");
        }
    }
    managed_page_table_backend_self_test();
    if !managed_process_mapping_api_self_test() {
        fatal("managed process mapping API self-test failed");
    }
    kprintln!("managed process mapping APIs: arbitrary map, shared lease, protect and unmap PASS");
    if !failed_user_elf_spawn_rollback_self_test() {
        fatal("failed ELF process creation rollback self-test failed");
    }
    kprintln!(
        "failed ELF process creation: partial image, address-space, PID and kernel-stack rollback PASS"
    );
    if !managed_table_registry_exhaustion_self_test() {
        fatal("managed page-table registry exhaustion self-test failed");
    }
    kprintln!("managed table registry: 512 entries, deterministic exhaustion and recovery PASS");
    let free = with_frames(|f| f.free_frames());
    kprintln!("frames: {} free ({} MiB)", free, (free as u64 * PAGE) >> 20);

    let gic = match Gic::init(dist, cpu) {
        Ok(g) => g,
        Err(e) => fatal(e),
    };
    let freq = arch::timer_freq();
    if freq < HZ {
        fatal("timer frequency not set by firmware");
    }
    let clock = Timekeeper::new(freq, arch::counter())
        .unwrap_or_else(|_| fatal("invalid architectural timer frequency"));
    let first_tick_ns = clock.now_ns().saturating_add(1_000_000_000 / HZ);
    // SAFETY: single-threaded boot.
    unsafe {
        *(&raw mut GIC) = Some(gic);
        *(&raw mut TIMEKEEPER) = Some(clock);
        TICK_RELOAD = freq / HZ;
        NEXT_TICK_NS = first_tick_ns;
    }
    kprintln!(
        "timer: {} Hz counter, {} Hz tick; gic: dist {:#x} cpu {:#x}",
        freq,
        HZ,
        dist,
        cpu
    );

    // Run the deterministic fault test only in a dedicated qualification build,
    // after the GPU recovery controller and monotonic clock are both initialized.
    gpu_timeout_recovery_self_test();
    network_timeout_recovery_self_test();
    block_timeout_recovery_self_test();

    let Some(worker) = spawn_kernel(deferred_worker_entry, 0, 9) else {
        fatal("cannot start deferred-work worker");
    };
    // SAFETY: worker identity is published before IRQs are enabled.
    unsafe { DEFERRED_WORKER_SLOT = Some(worker) };
    if spawn_kernel(crate::selftest::supervisor, 0, 9).is_none() {
        fatal("cannot start the first thread");
    }
    arch::timer_arm(tick_reload());
    arch::enable_irqs();
    loop {
        collect_expired_deadlines(monotonic_ns());
        arch::syscall(SYS_YIELD, 0);
        arch::wfi(); // thread 0 is the idle thread; deferred callbacks run on the worker
    }
}

/// Exercise the real managed-frame page-table backend on the boot CPU before
/// user processes are enabled. This validates allocation, descriptor walking,
/// permissions, unmap, intermediate-table reclamation and final frame release;
/// it deliberately does not activate the test root.
fn managed_page_table_backend_self_test() {
    let before = with_frames(|pool| pool.free_frames());
    let layout = Layout::new::<AddressSpace>();
    let allocation = unsafe { (&mut *(&raw mut KERNEL_HEAP)).allocate(layout) }
        .unwrap_or_else(|| fatal("managed page-table self-test metadata allocation failed"));
    let shared_allocation = unsafe { (&mut *(&raw mut KERNEL_HEAP)).allocate(layout) }
        .unwrap_or_else(|| fatal("shared address-space self-test metadata allocation failed"));
    let pointer = allocation.as_ptr().cast::<AddressSpace>();
    let shared_pointer = shared_allocation.as_ptr().cast::<AddressSpace>();
    let mut initialized = false;
    let mut shared_initialized = false;
    let result = with_frames(|pool| -> Result<(), AddressSpaceError> {
        const SOURCE_OWNER: u64 = u64::MAX - 17;
        const TARGET_OWNER: u64 = u64::MAX - 18;
        let lease = pool
            .alloc_owned(SOURCE_OWNER)
            .ok_or(AddressSpaceError::TableExhausted)?;
        let permissions = Permissions {
            user: true,
            writable: true,
            executable: false,
            device: false,
        };
        #[cfg(target_arch = "aarch64")]
        {
            let create_source = {
                let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
                let mut backend = Aarch64PageTableBackend::new(pool, state);
                let destination =
                    unsafe { &mut *pointer.cast::<core::mem::MaybeUninit<AddressSpace>>() };
                AddressSpace::create_in_place(
                    destination,
                    &mut backend,
                    SOURCE_OWNER,
                    &[30, 21, 12],
                    &[512, 512, 512],
                )
            };
            if let Err(error) = create_source {
                pool.release_lease(SOURCE_OWNER, lease)
                    .map_err(|_| AddressSpaceError::Backend)?;
                return Err(error);
            }
            initialized = true;
            let create_target = {
                let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
                let mut backend = Aarch64PageTableBackend::new(pool, state);
                let destination =
                    unsafe { &mut *shared_pointer.cast::<core::mem::MaybeUninit<AddressSpace>>() };
                AddressSpace::create_in_place(
                    destination,
                    &mut backend,
                    TARGET_OWNER,
                    &[30, 21, 12],
                    &[512, 512, 512],
                )
            };
            if let Err(error) = create_target {
                let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
                let mut backend = Aarch64PageTableBackend::new(pool, state);
                unsafe { &mut *pointer }.destroy(&mut backend)?;
                initialized = false;
                return Err(error);
            }
            shared_initialized = true;
            let operations = {
                let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
                let mut backend = Aarch64PageTableBackend::new(pool, state);
                let source = unsafe { &mut *pointer };
                let target = unsafe { &mut *shared_pointer };
                (|| {
                    source.map_page(&mut backend, 0x4000_1000, lease, permissions)?;
                    if source.translate(&backend, 0x4000_1abc)? != lease.address + 0xabc {
                        return Err(AddressSpaceError::InvalidDescriptor);
                    }
                    target.map_shared_page(
                        &mut backend,
                        SOURCE_OWNER,
                        lease,
                        0x5000_1000,
                        permissions,
                    )?;
                    if target.translate(&backend, 0x5000_1abc)? != lease.address + 0xabc {
                        return Err(AddressSpaceError::InvalidDescriptor);
                    }
                    target.unmap_page(&mut backend, 0x5000_1000)?;
                    target.map_shared_page(
                        &mut backend,
                        SOURCE_OWNER,
                        lease,
                        0x5000_1000,
                        permissions,
                    )?;
                    target.protect_page(
                        &mut backend,
                        0x5000_1000,
                        Permissions {
                            writable: false,
                            ..permissions
                        },
                    )?;
                    source.protect_page(
                        &mut backend,
                        0x4000_1000,
                        Permissions {
                            writable: false,
                            ..permissions
                        },
                    )?;
                    Ok(())
                })()
            };
            let source_teardown = {
                let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
                let mut backend = Aarch64PageTableBackend::new(pool, state);
                unsafe { &mut *pointer }.destroy(&mut backend)
            };
            let shared_survives_source = {
                let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
                let backend = Aarch64PageTableBackend::new(pool, state);
                unsafe { &*shared_pointer }.translate(&backend, 0x5000_1abc)
                    == Ok(lease.address + 0xabc)
            };
            let frames_while_shared = pool.free_frames();
            let target_teardown = {
                let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
                let mut backend = Aarch64PageTableBackend::new(pool, state);
                unsafe { &mut *shared_pointer }.destroy(&mut backend)
            };
            operations?;
            source_teardown?;
            if !shared_survives_source || frames_while_shared >= before {
                return Err(AddressSpaceError::InvalidLease);
            }
            target_teardown?;
        }
        #[cfg(target_arch = "arm")]
        {
            let create_source = {
                let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
                let mut backend = Armv7PageTableBackend::new(pool, state);
                let destination =
                    unsafe { &mut *pointer.cast::<core::mem::MaybeUninit<AddressSpace>>() };
                AddressSpace::create_in_place(
                    destination,
                    &mut backend,
                    SOURCE_OWNER,
                    &[20, 12],
                    &[4096, 256],
                )
            };
            if let Err(error) = create_source {
                pool.release_lease(SOURCE_OWNER, lease)
                    .map_err(|_| AddressSpaceError::Backend)?;
                return Err(error);
            }
            initialized = true;
            let create_target = {
                let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
                let mut backend = Armv7PageTableBackend::new(pool, state);
                let destination =
                    unsafe { &mut *shared_pointer.cast::<core::mem::MaybeUninit<AddressSpace>>() };
                AddressSpace::create_in_place(
                    destination,
                    &mut backend,
                    TARGET_OWNER,
                    &[20, 12],
                    &[4096, 256],
                )
            };
            if let Err(error) = create_target {
                let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
                let mut backend = Armv7PageTableBackend::new(pool, state);
                unsafe { &mut *pointer }.destroy(&mut backend)?;
                initialized = false;
                return Err(error);
            }
            shared_initialized = true;
            let operations = {
                let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
                let mut backend = Armv7PageTableBackend::new(pool, state);
                let source = unsafe { &mut *pointer };
                let target = unsafe { &mut *shared_pointer };
                (|| {
                    source.map_page(&mut backend, 0x6000_1000, lease, permissions)?;
                    if source.translate(&backend, 0x6000_1abc)? != lease.address + 0xabc {
                        return Err(AddressSpaceError::InvalidDescriptor);
                    }
                    target.map_shared_page(
                        &mut backend,
                        SOURCE_OWNER,
                        lease,
                        0x7000_1000,
                        permissions,
                    )?;
                    if target.translate(&backend, 0x7000_1abc)? != lease.address + 0xabc {
                        return Err(AddressSpaceError::InvalidDescriptor);
                    }
                    target.unmap_page(&mut backend, 0x7000_1000)?;
                    target.map_shared_page(
                        &mut backend,
                        SOURCE_OWNER,
                        lease,
                        0x7000_1000,
                        permissions,
                    )?;
                    target.protect_page(
                        &mut backend,
                        0x7000_1000,
                        Permissions {
                            writable: false,
                            ..permissions
                        },
                    )?;
                    source.protect_page(
                        &mut backend,
                        0x6000_1000,
                        Permissions {
                            writable: false,
                            ..permissions
                        },
                    )?;
                    Ok(())
                })()
            };
            let source_teardown = {
                let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
                let mut backend = Armv7PageTableBackend::new(pool, state);
                unsafe { &mut *pointer }.destroy(&mut backend)
            };
            let shared_survives_source = {
                let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
                let backend = Armv7PageTableBackend::new(pool, state);
                unsafe { &*shared_pointer }.translate(&backend, 0x7000_1abc)
                    == Ok(lease.address + 0xabc)
            };
            let frames_while_shared = pool.free_frames();
            let target_teardown = {
                let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
                let mut backend = Armv7PageTableBackend::new(pool, state);
                unsafe { &mut *shared_pointer }.destroy(&mut backend)
            };
            operations?;
            source_teardown?;
            if !shared_survives_source || frames_while_shared >= before {
                return Err(AddressSpaceError::InvalidLease);
            }
            target_teardown?;
        }
        Ok(())
    });
    if initialized {
        // SAFETY: create_in_place initialized the object; destroy completed on success.
        unsafe { core::ptr::drop_in_place(pointer) };
    }
    if shared_initialized {
        // SAFETY: create_in_place initialized the shared object; destroy completed on success.
        unsafe { core::ptr::drop_in_place(shared_pointer) };
    }
    unsafe {
        (&mut *(&raw mut KERNEL_HEAP))
            .deallocate(allocation, layout)
            .unwrap_or_else(|_| fatal("managed page-table self-test metadata deallocation failed"));
        (&mut *(&raw mut KERNEL_HEAP))
            .deallocate(shared_allocation, layout)
            .unwrap_or_else(|_| {
                fatal("shared address-space self-test metadata deallocation failed")
            });
    }
    if result.is_err() {
        fatal("managed page-table backend or shared-lease self-test failed");
    }
    let after = with_frames(|pool| pool.free_frames());
    if before != after {
        fatal("managed page-table backend leaked frames during teardown");
    }
    kprintln!("managed page tables: mapping, sharing, protection, unmap and reclamation PASS");
}

// ---- threads and processes ----------------------------------------------------------
extern "C" fn thread_exit() -> ! {
    loop {
        arch::syscall(SYS_EXIT, 0);
    }
}

pub fn spawn_kernel(entry: extern "C" fn(usize), arg: usize, prio: u8) -> Option<usize> {
    spawn(entry as *const () as usize, arg, prio, false)
}

fn ipc_channel_object(receiver_slot: usize) -> u32 {
    0x8000_0000 | receiver_slot as u32
}

/// Grant each user process read access to its own inbox and only parent/child write endpoints.
/// Caller holds the kernel lock; a failed grant rolls back every partial insertion.
fn grant_ipc_channel_rights_locked(
    parent_slot: usize,
    child_slot: usize,
    parent_pid: u64,
    child_pid: u64,
) -> bool {
    if child_pid == 0 || child_slot == 0 || child_slot >= MAX_THREADS {
        return false;
    }
    let child_channel = ipc_channel_object(child_slot);
    if handle_table()
        .insert(child_pid, child_channel, ObjectType::Channel, RIGHT_READ)
        .is_err()
    {
        return false;
    }
    if parent_pid == 0 {
        return true;
    }
    if parent_slot == 0 || parent_slot >= MAX_THREADS {
        handle_table().revoke_all(child_pid);
        return false;
    }
    let parent_channel = ipc_channel_object(parent_slot);
    let parent_read_exists = handle_table()
        .authorize_object(parent_pid, parent_channel, ObjectType::Channel, RIGHT_READ)
        .is_ok();
    let parent_read_added = if parent_read_exists {
        false
    } else if handle_table()
        .insert(parent_pid, parent_channel, ObjectType::Channel, RIGHT_READ)
        .is_ok()
    {
        true
    } else {
        handle_table().revoke_all(child_pid);
        return false;
    };
    if handle_table()
        .insert(parent_pid, child_channel, ObjectType::Channel, RIGHT_WRITE)
        .is_err()
    {
        if parent_read_added {
            handle_table().revoke_object(parent_pid, parent_channel, ObjectType::Channel);
        }
        handle_table().revoke_all(child_pid);
        return false;
    }
    if handle_table()
        .insert(child_pid, parent_channel, ObjectType::Channel, RIGHT_WRITE)
        .is_err()
    {
        handle_table().revoke_object(parent_pid, child_channel, ObjectType::Channel);
        if parent_read_added {
            handle_table().revoke_object(parent_pid, parent_channel, ObjectType::Channel);
        }
        handle_table().revoke_all(child_pid);
        return false;
    }
    true
}

/// Revoke every sender's grant to a process inbox before its slot can be reused.
/// Caller holds the kernel lock.
fn revoke_ipc_channel_locked(receiver_slot: usize) {
    if receiver_slot == 0 || receiver_slot >= MAX_THREADS {
        return;
    }
    let object_id = ipc_channel_object(receiver_slot);
    // SAFETY: callers hold the IRQ-masked kernel lock while process identities are stable.
    unsafe {
        for owner in 1..MAX_THREADS {
            let owner_pid = PROCESS_IDS[owner];
            if owner_pid != 0 {
                handle_table().revoke_object(owner_pid, object_id, ObjectType::Channel);
            }
        }
    }
}

fn spawn(entry: usize, arg: usize, prio: u8, user: bool) -> Option<usize> {
    locked(|| {
        let stack = frames().alloc_contig(STACK_FRAMES)?;
        let Some(id) = sched().spawn(0, prio) else {
            let _ = frames().free_contig(stack, STACK_FRAMES);
            return None;
        };
        let parent = sched().current;
        let parent_pid = unsafe { PROCESS_IDS[parent] };
        let process_pid = if user {
            match process_table().reserve(parent_pid, id as u16) {
                Ok(pid) => {
                    if process_table()
                        .transition(pid, ProcessState::Runnable)
                        .is_err()
                    {
                        fatal("new process registry transition failed");
                    }
                    pid
                }
                Err(_) => {
                    sched().threads[id].state = ThreadState::Dead;
                    let _ = frames().free_contig(stack, STACK_FRAMES);
                    return None;
                }
            }
        } else {
            0
        };
        // SAFETY: IRQs are masked. A reused slot's old thread is Dead and no longer on its
        // stack, and the new kernel stack is fresh identity-mapped memory.
        unsafe {
            release_user_image_locked(id);
            let old = KSTACKS[id];
            if old != 0 && frames().free_contig(old, STACK_FRAMES).is_err() {
                fatal("kernel stack bookkeeping is corrupt");
            }
            KSTACKS[id] = stack;
            IS_USER[id] = user;
            PROCESS_IDS[id] = process_pid;
            PARENT_IDS[id] = parent_pid;
            PROCESS_ACCOUNTED_TICKS[id] = 0;
            SLEEP_REPORT_START[id] = 0;
            SLEEP_REPORT_PENDING[id] = false;
            PENDING_ADDRESS_SPACE_RELEASE[id] = false;
            IPC_QUEUES[id].clear();
            USER_DATA_MAPPED[id].store(false, SeqCst);
            OUTCOME[id].store(0, SeqCst);
        }
        let user_sp = if user {
            match initialize_user_stack_locked(id, process_pid) {
                Some(sp) if verify_user_stack_isolation_locked(id) => Some(sp),
                _ => {
                    rollback_spawn_locked(id, stack, process_pid, parent_pid);
                    return None;
                }
            }
        } else {
            None
        };
        if user && !grant_ipc_channel_rights_locked(parent, id, parent_pid, process_pid) {
            rollback_spawn_locked(id, stack, process_pid, parent_pid);
            return None;
        }
        let len = STACK_FRAMES * PAGE as usize;
        // SAFETY: the stack run is owned by this new thread and is not yet scheduled.
        unsafe { core::ptr::write_bytes(stack as usize as *mut u8, 0, len) };
        let fp = stack as usize + len - FRAME_BYTES;
        // SAFETY: fp is the architecture frame at the top of the fresh kernel stack.
        unsafe {
            (*(fp as *mut Frame)).init(entry, arg, thread_exit as *const () as usize, user_sp);
            sched().threads[id].sp = fp;
        }
        Some(id)
    })
}

/// Reclaim process mappings and their managed address-space tree.
/// Caller holds the kernel lock and has stopped the process from running.
fn release_user_image_locked(slot: usize) {
    unsafe {
        PENDING_ADDRESS_SPACE_RELEASE[slot] = false;
        USER_DATA_MAPPED[slot].store(false, SeqCst);
    }
    if destroy_user_address_space_locked(slot).is_err() {
        fatal("could not destroy managed user address space");
    }
}

/// Roll back a user slot whose managed root or stack could not be initialized.
/// The process was never scheduled, so its address space can be destroyed immediately.
fn rollback_spawn_locked(slot: usize, kernel_stack: u64, pid: u64, parent_pid: u64) {
    release_user_image_locked(slot);
    sched().threads[slot].state = ThreadState::Dead;
    if pid != 0 {
        revoke_ipc_channel_locked(slot);
        if process_table()
            .transition(pid, ProcessState::Exited(-1))
            .is_err()
            || process_table().reap(parent_pid, pid).is_err()
        {
            fatal("failed user spawn could not roll back process identity");
        }
        handle_table().revoke_all(pid);
    }
    unsafe {
        KSTACKS[slot] = 0;
        IS_USER[slot] = false;
        PROCESS_IDS[slot] = 0;
        PARENT_IDS[slot] = 0;
        PROCESS_ACCOUNTED_TICKS[slot] = 0;
        USER_DATA_MAPPED[slot].store(false, SeqCst);
    }
    if frames().free_contig(kernel_stack, STACK_FRAMES).is_err() {
        fatal("failed user spawn could not release its kernel stack");
    }
}

/// Defer destruction when a process is still executing on its own TTBR root.
/// reschedule() switches to another root before performing the actual teardown.
fn defer_release_user_image_locked(slot: usize) {
    if slot == 0 || slot >= MAX_THREADS {
        fatal("invalid user address-space release slot");
    }
    unsafe {
        PENDING_ADDRESS_SPACE_RELEASE[slot] = true;
    }
}

/// Exercise the real architecture user-copy fixups against a managed test address space.
/// IRQs remain masked while its TTBR is active so the supervisor cannot be preempted onto
/// another root. The test deliberately leaves one virtual page absent to qualify fault
/// positions at the first, middle, and final byte of a copy.
pub fn run_user_copy_matrix_test() -> bool {
    locked(|| {
        const SLOT: usize = 1;
        const OWNER: u64 = u64::MAX - 7;
        let base = elf::USER_MIN;
        if !unsafe { ADDRESS_SPACES[SLOT].is_null() } {
            return false;
        }
        if create_user_address_space_locked(SLOT, OWNER).is_err() {
            kprintln!("user-copy matrix: address-space creation failed");
            return false;
        }

        let map_test_page = |virtual_address: u64, prefix: &[u8]| -> Option<u64> {
            let Some(lease) = frames().alloc_owned(OWNER) else {
                kprintln!("user-copy matrix: test-frame allocation failed");
                return None;
            };
            // SAFETY: this lease uniquely owns a managed, identity-mapped physical page.
            unsafe {
                core::ptr::write_bytes(lease.address as usize as *mut u8, 0, PAGE as usize);
                if !prefix.is_empty() {
                    core::ptr::copy_nonoverlapping(
                        prefix.as_ptr(),
                        (lease.address as usize as *mut u8).add(PAGE as usize - prefix.len()),
                        prefix.len(),
                    );
                }
            }
            if map_managed_user_page_locked(SLOT, virtual_address, lease, Kind::UserData).is_err() {
                if frames().release_lease(OWNER, lease).is_err() {
                    fatal("user-copy matrix lease rollback failed");
                }
                return None;
            }
            Some(lease.address)
        };

        let first = match map_test_page(base, &[0x11, 0x22]) {
            Some(frame) => frame,
            None => {
                if destroy_user_address_space_locked(SLOT).is_err() {
                    kprintln!("user-copy matrix: address-space rollback failed after map setup");
                    fatal("user-copy matrix address-space rollback failed");
                }
                return false;
            }
        };
        let mut ok = true;
        arch::activate(SLOT);
        unsafe { ACTIVE_SPACE = SLOT };

        // First byte faults: no byte may be reported as copied.
        let mut first_fault = [0u8; 3];
        let first_read = unsafe {
            arch::copy_from_user(
                first_fault.as_mut_ptr(),
                (base + PAGE) as usize as *const u8,
                3,
            )
        };
        ok &= first_read == 0;

        // The fault is at byte 2 of 3 (middle position); only the prefix is returned.
        let mut middle_fault = [0u8; 3];
        let middle_read = unsafe {
            arch::copy_from_user(
                middle_fault.as_mut_ptr(),
                (base + PAGE - 1) as usize as *const u8,
                3,
            )
        };
        ok &= middle_read == 1 && middle_fault[0] == 0x22;

        // The fault is at byte 3 of 3 (final position).
        let mut final_fault = [0u8; 3];
        let final_read = unsafe {
            arch::copy_from_user(
                final_fault.as_mut_ptr(),
                (base + PAGE - 2) as usize as *const u8,
                3,
            )
        };
        ok &= final_read == 2 && final_fault[..2] == [0x11, 0x22];

        // Add the middle page temporarily to qualify a successful cross-page copy.
        let middle_frame = map_test_page(base + PAGE, &[0x33, 0x44]);
        if let Some(middle_frame) = middle_frame {
            // SAFETY: the temporary page is still uniquely mapped and owned by this test.
            unsafe {
                core::ptr::write_volatile(middle_frame as usize as *mut u8, 0x33);
                core::ptr::write_volatile((middle_frame + 1) as usize as *mut u8, 0x44);
            }
            let mut cross_page = [0u8; 4];
            let copied = unsafe {
                arch::copy_from_user(
                    cross_page.as_mut_ptr(),
                    (base + PAGE - 2) as usize as *const u8,
                    cross_page.len(),
                )
            };
            ok &= copied == 4 && cross_page == [0x11, 0x22, 0x33, 0x44];

            let outgoing = [0xa1, 0xb2, 0xc3, 0xd4];
            let written = unsafe {
                arch::copy_to_user(
                    (base + PAGE - 2) as usize as *mut u8,
                    outgoing.as_ptr(),
                    outgoing.len(),
                )
            };
            ok &= written == 4;
            let observed =
                unsafe { core::slice::from_raw_parts(middle_frame as usize as *const u8, 2) };
            ok &= observed == [0xc3, 0xd4];

            let unmapped = unmap_managed_user_page_locked(SLOT, base + PAGE);
            ok &= unmapped == Ok(middle_frame);
        } else {
            ok = false;
        }

        // Write-side first, middle, and final fault positions mirror the read tests.
        let outgoing = [0x51, 0x62, 0x73];
        let first_write =
            unsafe { arch::copy_to_user((base + PAGE) as usize as *mut u8, outgoing.as_ptr(), 3) };
        let middle_write = unsafe {
            arch::copy_to_user((base + PAGE - 1) as usize as *mut u8, outgoing.as_ptr(), 3)
        };
        let final_write = unsafe {
            arch::copy_to_user((base + PAGE - 2) as usize as *mut u8, outgoing.as_ptr(), 3)
        };
        ok &= first_write == 0 && middle_write == 1 && final_write == 2;
        // SAFETY: first is the still-owned frame backing the mapped first test page.
        let tail = unsafe {
            core::slice::from_raw_parts((first as usize as *const u8).add(PAGE as usize - 2), 2)
        };
        ok &= tail == [0x51, 0x62];

        arch::activate(0);
        unsafe { ACTIVE_SPACE = 0 };
        if destroy_user_address_space_locked(SLOT).is_err() {
            fatal("user-copy matrix address-space teardown failed");
        }
        ok
    })
}

/// Validate a page-aligned address in the supported user virtual-address range.
fn valid_user_page_address(address: u64) -> bool {
    address.is_multiple_of(PAGE)
        && address >= USER_VA_MIN
        && address
            .checked_add(PAGE)
            .is_some_and(|end| end <= USER_VA_MAX)
}

/// Allocate and map one zeroed user page at any supported user virtual address.
/// Ownership of the returned physical frame is transferred to the address space.
pub fn map_user_page(slot: usize, virtual_address: u64, kind: Kind) -> Result<u64, ()> {
    locked(|| {
        if slot == 0
            || slot >= MAX_THREADS
            || !valid_user_page_address(virtual_address)
            || !unsafe { IS_USER[slot] }
        {
            return Err(());
        }
        let owner = unsafe { PROCESS_IDS[slot] };
        if owner == 0 {
            return Err(());
        }
        let lease = frames().alloc_owned(owner).ok_or(())?;
        // SAFETY: this lease uniquely owns the frame before the mapping is published.
        unsafe { core::ptr::write_bytes(lease.address as usize as *mut u8, 0, PAGE as usize) };
        if map_managed_user_page_locked(slot, virtual_address, lease, kind).is_err() {
            if frames().release_lease(owner, lease).is_err() {
                fatal("new user page mapping rollback failed");
            }
            return Err(());
        }
        Ok(lease.address)
    })
}

/// Map an existing process-owned page into another process at any supported user VA.
/// The target receives a genuine second lease; both roots may use the same VA safely.
pub fn map_shared_user_page(
    source_slot: usize,
    source_address: u64,
    target_slot: usize,
    target_address: u64,
    kind: Kind,
) -> Result<(), ()> {
    locked(|| {
        if source_slot == 0
            || target_slot == 0
            || source_slot >= MAX_THREADS
            || target_slot >= MAX_THREADS
            || source_slot == target_slot
            || !valid_user_page_address(source_address)
            || !valid_user_page_address(target_address)
            || !unsafe { IS_USER[source_slot] }
            || !unsafe { IS_USER[target_slot] }
        {
            return Err(());
        }
        let (source_pid, target_pid, source_lease) = unsafe {
            let source_pointer = ADDRESS_SPACES[source_slot];
            let target_pointer = ADDRESS_SPACES[target_slot];
            if source_pointer.is_null() || target_pointer.is_null() {
                return Err(());
            }
            let source_lease = (&*source_pointer).mapping_lease(source_address).ok_or(())?;
            let source_pid = PROCESS_IDS[source_slot];
            let target_pid = PROCESS_IDS[target_slot];
            if source_pid == 0 || target_pid == 0 {
                return Err(());
            }
            (source_pid, target_pid, source_lease)
        };
        let shared = frames()
            .clone_lease(source_pid, target_pid, source_lease)
            .map_err(|_| ())?;
        if map_managed_user_page_locked(target_slot, target_address, shared, kind).is_err() {
            if frames().release_lease(target_pid, shared).is_err() {
                fatal("failed to roll back shared-frame lease");
            }
            return Err(());
        }
        Ok(())
    })
}

/// Unmap any managed user page and release its owner-bound frame lease.
pub fn unmap_user_page(slot: usize, virtual_address: u64) -> Result<(), ()> {
    locked(|| {
        if slot == 0
            || slot >= MAX_THREADS
            || !unsafe { IS_USER[slot] }
            || !valid_user_page_address(virtual_address)
        {
            return Err(());
        }
        unmap_managed_user_page_locked(slot, virtual_address).map(|_| ())
    })
}

/// Change permissions on any managed user page without changing its backing lease.
pub fn protect_user_page(slot: usize, virtual_address: u64, kind: Kind) -> Result<(), ()> {
    locked(|| {
        if slot == 0
            || slot >= MAX_THREADS
            || !unsafe { IS_USER[slot] }
            || !valid_user_page_address(virtual_address)
        {
            return Err(());
        }
        protect_managed_user_page_locked(slot, virtual_address, kind)
    })
}

fn valid_user_page_range(start: u64, page_count: usize) -> bool {
    if page_count == 0 || page_count > MAX_USER_MAPPING_RANGE_PAGES {
        return false;
    }
    let Some(length) = (page_count as u64).checked_mul(PAGE) else {
        return false;
    };
    valid_user_page_address(start)
        && start
            .checked_add(length)
            .is_some_and(|end| end <= USER_VA_MAX)
}

/// Atomically map a contiguous user virtual range backed by independently leased pages.
pub fn map_user_range(
    slot: usize,
    virtual_start: u64,
    page_count: usize,
    kind: Kind,
) -> Result<(), ()> {
    locked(|| {
        if slot == 0
            || slot >= MAX_THREADS
            || !unsafe { IS_USER[slot] }
            || !valid_user_page_range(virtual_start, page_count)
        {
            return Err(());
        }
        let mut mapped = 0usize;
        while mapped < page_count {
            let address = virtual_start + mapped as u64 * PAGE;
            if map_user_page(slot, address, kind).is_err() {
                for rollback in (0..mapped).rev() {
                    let rollback_address = virtual_start + rollback as u64 * PAGE;
                    if unmap_user_page(slot, rollback_address).is_err() {
                        fatal("user range mapping rollback failed");
                    }
                }
                return Err(());
            }
            mapped += 1;
        }
        Ok(())
    })
}

/// Share a contiguous source range at a target range, rolling back all target pages on failure.
pub fn map_shared_user_range(
    source_slot: usize,
    source_start: u64,
    target_slot: usize,
    target_start: u64,
    page_count: usize,
    kind: Kind,
) -> Result<(), ()> {
    locked(|| {
        if source_slot == 0
            || target_slot == 0
            || source_slot >= MAX_THREADS
            || target_slot >= MAX_THREADS
            || source_slot == target_slot
            || !unsafe { IS_USER[source_slot] }
            || !unsafe { IS_USER[target_slot] }
            || !valid_user_page_range(source_start, page_count)
            || !valid_user_page_range(target_start, page_count)
        {
            return Err(());
        }
        let mut mapped = 0usize;
        while mapped < page_count {
            let source_address = source_start + mapped as u64 * PAGE;
            let target_address = target_start + mapped as u64 * PAGE;
            if map_shared_user_page(
                source_slot,
                source_address,
                target_slot,
                target_address,
                kind,
            )
            .is_err()
            {
                for rollback in (0..mapped).rev() {
                    let rollback_address = target_start + rollback as u64 * PAGE;
                    if unmap_user_page(target_slot, rollback_address).is_err() {
                        fatal("shared user range rollback failed");
                    }
                }
                return Err(());
            }
            mapped += 1;
        }
        Ok(())
    })
}

/// Unmap a complete user range after verifying every page is present.
pub fn unmap_user_range(slot: usize, virtual_start: u64, page_count: usize) -> Result<(), ()> {
    locked(|| {
        if slot == 0
            || slot >= MAX_THREADS
            || !unsafe { IS_USER[slot] }
            || !valid_user_page_range(virtual_start, page_count)
        {
            return Err(());
        }
        let pointer = unsafe { ADDRESS_SPACES[slot] };
        if pointer.is_null() {
            return Err(());
        }
        for index in 0..page_count {
            if unsafe { &*pointer }
                .mapping_lease(virtual_start + index as u64 * PAGE)
                .is_none()
            {
                return Err(());
            }
        }
        for index in (0..page_count).rev() {
            unmap_user_page(slot, virtual_start + index as u64 * PAGE)?;
        }
        Ok(())
    })
}

/// Change permissions across a complete mapped user range.
pub fn protect_user_range(
    slot: usize,
    virtual_start: u64,
    page_count: usize,
    kind: Kind,
) -> Result<(), ()> {
    locked(|| {
        if slot == 0
            || slot >= MAX_THREADS
            || !unsafe { IS_USER[slot] }
            || !valid_user_page_range(virtual_start, page_count)
        {
            return Err(());
        }
        let pointer = unsafe { ADDRESS_SPACES[slot] };
        if pointer.is_null() {
            return Err(());
        }
        for index in 0..page_count {
            if unsafe { &*pointer }
                .mapping_lease(virtual_start + index as u64 * PAGE)
                .is_none()
            {
                return Err(());
            }
        }
        for index in 0..page_count {
            protect_user_page(slot, virtual_start + index as u64 * PAGE, kind)?;
        }
        Ok(())
    })
}

/// Exercise the public process mapping APIs outside the fixed ELF window.
/// Two roots map the same virtual address to one shared frame with independent leases.
pub fn managed_process_mapping_api_self_test() -> bool {
    locked(|| {
        const SOURCE_SLOT: usize = 1;
        const TARGET_SLOT: usize = 2;
        const SOURCE_OWNER: u64 = u64::MAX - 41;
        const TARGET_OWNER: u64 = u64::MAX - 42;
        const TEST_VA: u64 = 0xd100_0000;
        if !unsafe { ADDRESS_SPACES[SOURCE_SLOT].is_null() }
            || !unsafe { ADDRESS_SPACES[TARGET_SLOT].is_null() }
        {
            return false;
        }
        let before = frames().free_frames();
        unsafe {
            IS_USER[SOURCE_SLOT] = true;
            IS_USER[TARGET_SLOT] = true;
            PROCESS_IDS[SOURCE_SLOT] = SOURCE_OWNER;
            PROCESS_IDS[TARGET_SLOT] = TARGET_OWNER;
        }
        let mut source_created = false;
        let mut target_created = false;
        let result = (|| {
            create_user_address_space_locked(SOURCE_SLOT, SOURCE_OWNER)?;
            source_created = true;
            create_user_address_space_locked(TARGET_SLOT, TARGET_OWNER)?;
            target_created = true;

            let physical = map_user_page(SOURCE_SLOT, TEST_VA, Kind::UserData)?;
            let source_lease = unsafe { &*ADDRESS_SPACES[SOURCE_SLOT] }
                .mapping_lease(TEST_VA)
                .ok_or(())?;
            if source_lease.address != physical {
                return Err(());
            }
            map_shared_user_page(SOURCE_SLOT, TEST_VA, TARGET_SLOT, TEST_VA, Kind::UserData)?;
            protect_user_page(TARGET_SLOT, TEST_VA, Kind::UserRodata)?;
            let target_lease = unsafe { &*ADDRESS_SPACES[TARGET_SLOT] }
                .mapping_lease(TEST_VA)
                .ok_or(())?;
            if target_lease.address != physical {
                return Err(());
            }

            const RANGE_VA: u64 = TEST_VA + PAGE;
            const ROLLBACK_VA: u64 = RANGE_VA + 2 * PAGE;
            map_user_page(SOURCE_SLOT, ROLLBACK_VA + PAGE, Kind::UserData)?;
            if map_user_range(SOURCE_SLOT, ROLLBACK_VA, 2, Kind::UserData).is_ok() {
                return Err(());
            }
            if unsafe { &*ADDRESS_SPACES[SOURCE_SLOT] }
                .mapping_lease(ROLLBACK_VA)
                .is_some()
                || unsafe { &*ADDRESS_SPACES[SOURCE_SLOT] }
                    .mapping_lease(ROLLBACK_VA + PAGE)
                    .is_none()
            {
                return Err(());
            }
            unmap_user_page(SOURCE_SLOT, ROLLBACK_VA + PAGE)?;

            map_user_range(SOURCE_SLOT, RANGE_VA, 2, Kind::UserData)?;
            const SHARED_ROLLBACK_VA: u64 = ROLLBACK_VA + 2 * PAGE;
            map_user_page(TARGET_SLOT, SHARED_ROLLBACK_VA + PAGE, Kind::UserData)?;
            if map_shared_user_range(
                SOURCE_SLOT,
                RANGE_VA,
                TARGET_SLOT,
                SHARED_ROLLBACK_VA,
                2,
                Kind::UserData,
            )
            .is_ok()
            {
                return Err(());
            }
            if unsafe { &*ADDRESS_SPACES[TARGET_SLOT] }
                .mapping_lease(SHARED_ROLLBACK_VA)
                .is_some()
                || unsafe { &*ADDRESS_SPACES[TARGET_SLOT] }
                    .mapping_lease(SHARED_ROLLBACK_VA + PAGE)
                    .is_none()
            {
                return Err(());
            }
            unmap_user_page(TARGET_SLOT, SHARED_ROLLBACK_VA + PAGE)?;

            map_shared_user_range(
                SOURCE_SLOT,
                RANGE_VA,
                TARGET_SLOT,
                RANGE_VA,
                2,
                Kind::UserData,
            )?;
            protect_user_range(TARGET_SLOT, RANGE_VA, 2, Kind::UserRodata)?;
            for index in 0..2 {
                let address = RANGE_VA + index * PAGE;
                let source = unsafe { &*ADDRESS_SPACES[SOURCE_SLOT] }
                    .mapping_lease(address)
                    .ok_or(())?;
                let target = unsafe { &*ADDRESS_SPACES[TARGET_SLOT] }
                    .mapping_lease(address)
                    .ok_or(())?;
                if source.address != target.address {
                    return Err(());
                }
            }
            unmap_user_range(SOURCE_SLOT, RANGE_VA, 2)?;
            for index in 0..2 {
                let address = RANGE_VA + index * PAGE;
                if unsafe { &*ADDRESS_SPACES[TARGET_SLOT] }
                    .mapping_lease(address)
                    .is_none()
                {
                    return Err(());
                }
            }
            unmap_user_range(TARGET_SLOT, RANGE_VA, 2)?;
            for index in 0..2 {
                let address = RANGE_VA + index * PAGE;
                if unsafe { &*ADDRESS_SPACES[TARGET_SLOT] }
                    .mapping_lease(address)
                    .is_some()
                {
                    return Err(());
                }
            }

            unmap_user_page(SOURCE_SLOT, TEST_VA)?;
            let surviving_lease = unsafe { &*ADDRESS_SPACES[TARGET_SLOT] }
                .mapping_lease(TEST_VA)
                .ok_or(())?;
            if surviving_lease.address != physical {
                return Err(());
            }
            unmap_user_page(TARGET_SLOT, TEST_VA)?;
            if unsafe { &*ADDRESS_SPACES[TARGET_SLOT] }
                .mapping_lease(TEST_VA)
                .is_some()
            {
                return Err(());
            }
            Ok(())
        })();
        if target_created && destroy_user_address_space_locked(TARGET_SLOT).is_err() {
            fatal("target mapping API self-test teardown failed");
        }
        if source_created && destroy_user_address_space_locked(SOURCE_SLOT).is_err() {
            fatal("source mapping API self-test teardown failed");
        }
        unsafe {
            IS_USER[SOURCE_SLOT] = false;
            IS_USER[TARGET_SLOT] = false;
            PROCESS_IDS[SOURCE_SLOT] = 0;
            PROCESS_IDS[TARGET_SLOT] = 0;
        }
        result.is_ok() && frames().free_frames() == before
    })
}

/// Fill each architecture's managed-table registry, verify deterministic exhaustion,
/// then release every table and prove the frame pool is fully recovered.
pub fn managed_table_registry_exhaustion_self_test() -> bool {
    with_frames(|pool| {
        const OWNER: u64 = u64::MAX - 43;
        const MAX_REGISTRY_TEST: usize = 512;
        let before = pool.free_frames();
        #[cfg(target_arch = "aarch64")]
        {
            let state = unsafe { &mut *(&raw mut AARCH64_PAGE_TABLE_STATE) };
            let capacity = state.registry_capacity();
            if state.live_tables() != 0 || capacity > MAX_REGISTRY_TEST {
                return false;
            }
            let mut addresses = [0u64; MAX_REGISTRY_TEST];
            let mut backend = Aarch64PageTableBackend::new(pool, state);
            let mut allocated = 0usize;
            while allocated < capacity {
                let Some(address) = backend.allocate_table(OWNER, 1) else {
                    break;
                };
                addresses[allocated] = address;
                allocated += 1;
            }
            let overflow = if allocated == capacity {
                backend.allocate_table(OWNER, 1)
            } else {
                None
            };
            let exhausted = overflow.is_none() && allocated == capacity;
            let mut released = true;
            if let Some(address) = overflow {
                released &= backend.release_table(OWNER, 1, address).is_ok();
            }
            for index in (0..allocated).rev() {
                released &= backend.release_table(OWNER, 1, addresses[index]).is_ok();
            }
            drop(backend);
            released && exhausted && state.live_tables() == 0 && pool.free_frames() == before
        }
        #[cfg(target_arch = "arm")]
        {
            let state = unsafe { &mut *(&raw mut ARMV7_PAGE_TABLE_STATE) };
            let capacity = state.registry_capacity();
            if state.live_tables() != 0 || capacity > MAX_REGISTRY_TEST {
                return false;
            }
            let mut addresses = [0u64; MAX_REGISTRY_TEST];
            let mut backend = Armv7PageTableBackend::new(pool, state);
            let mut allocated = 0usize;
            while allocated < capacity {
                let Some(address) = backend.allocate_table(OWNER, 1) else {
                    break;
                };
                addresses[allocated] = address;
                allocated += 1;
            }
            let overflow = if allocated == capacity {
                backend.allocate_table(OWNER, 1)
            } else {
                None
            };
            let exhausted = overflow.is_none() && allocated == capacity;
            let mut released = true;
            if let Some(address) = overflow {
                released &= backend.release_table(OWNER, 1, address).is_ok();
            }
            for index in (0..allocated).rev() {
                released &= backend.release_table(OWNER, 1, addresses[index]).is_ok();
            }
            drop(backend);
            released && exhausted && state.live_tables() == 0 && pool.free_frames() == before
        }
    })
}

/// Build a valid two-page ELF whose second page allocation can be forced to fail.
fn build_two_page_failure_elf() -> [u8; 257] {
    const FILE_OFFSET: usize = 0x100;
    let mut bytes = [0u8; 257];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[5] = 1; // little endian
    bytes[6] = 1; // ELF version
    if cfg!(target_arch = "aarch64") {
        bytes[4] = 2;
        bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&183u16.to_le_bytes());
        bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        bytes[24..32].copy_from_slice(&nebula_core::elf::USER_MIN.to_le_bytes());
        bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
        bytes[52..54].copy_from_slice(&64u16.to_le_bytes());
        bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
        bytes[56..58].copy_from_slice(&1u16.to_le_bytes());
        let p = 64;
        bytes[p..p + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[p + 4..p + 8].copy_from_slice(&5u32.to_le_bytes());
        bytes[p + 8..p + 16].copy_from_slice(&(FILE_OFFSET as u64).to_le_bytes());
        bytes[p + 16..p + 24].copy_from_slice(&nebula_core::elf::USER_MIN.to_le_bytes());
        bytes[p + 32..p + 40].copy_from_slice(&1u64.to_le_bytes());
        bytes[p + 40..p + 48].copy_from_slice(&(2 * PAGE).to_le_bytes());
        bytes[p + 48..p + 56].copy_from_slice(&1u64.to_le_bytes());
    } else {
        bytes[4] = 1;
        bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&40u16.to_le_bytes());
        bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        bytes[24..28].copy_from_slice(&(nebula_core::elf::USER_MIN as u32).to_le_bytes());
        bytes[28..32].copy_from_slice(&52u32.to_le_bytes());
        bytes[40..42].copy_from_slice(&52u16.to_le_bytes());
        bytes[42..44].copy_from_slice(&32u16.to_le_bytes());
        bytes[44..46].copy_from_slice(&1u16.to_le_bytes());
        let p = 52;
        bytes[p..p + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[p + 4..p + 8].copy_from_slice(&(FILE_OFFSET as u32).to_le_bytes());
        bytes[p + 8..p + 12].copy_from_slice(&(nebula_core::elf::USER_MIN as u32).to_le_bytes());
        bytes[p + 12..p + 16].copy_from_slice(&(nebula_core::elf::USER_MIN as u32).to_le_bytes());
        bytes[p + 16..p + 20].copy_from_slice(&1u32.to_le_bytes());
        bytes[p + 20..p + 24].copy_from_slice(&((2 * PAGE) as u32).to_le_bytes());
        bytes[p + 24..p + 28].copy_from_slice(&5u32.to_le_bytes());
        bytes[p + 28..p + 32].copy_from_slice(&1u32.to_le_bytes());
    }
    bytes[FILE_OFFSET] = 0;
    bytes
}

/// Force a valid two-page ELF spawn to fail only after its first image page is mapped.
/// All held frames are returned after the test; the complete process slot must be clean.
fn failed_user_elf_spawn_rollback_self_test() -> bool {
    const HELD_RUNS: usize = 256;
    // The four-page user stack and architecture-specific page-table roots must be
    // established before the rollback probe can starve the second ELF image page.
    #[cfg(target_arch = "aarch64")]
    const KEEP_FREE: usize = 14;
    #[cfg(target_arch = "arm")]
    const KEEP_FREE: usize = 16;

    let baseline_active = process_table().active();
    let reservation = with_frames(|pool| {
        let before = pool.free_frames();
        // Leave one aligned contiguous budget so the ARMv7-A 16-KiB root allocation
        // can succeed before the second ELF page is deliberately starved.
        let raw_count = KEEP_FREE + 3;
        let raw_start = pool.alloc_contig(raw_count)?;
        let alignment = 4 * PAGE;
        let budget = raw_start.checked_add(alignment - 1)? & !(alignment - 1);
        let prefix = ((budget - raw_start) / PAGE) as usize;
        let suffix_start = budget + KEEP_FREE as u64 * PAGE;
        let suffix = raw_count - prefix - KEEP_FREE;
        let mut held = [(0u64, 0usize); HELD_RUNS];
        let mut held_count = 0usize;
        if prefix != 0 {
            held[held_count] = (raw_start, prefix);
            held_count += 1;
        }
        if suffix != 0 {
            held[held_count] = (suffix_start, suffix);
            held_count += 1;
        }
        while pool.free_frames() != 0 {
            let wanted = pool.free_frames().min(64);
            let allocation = pool
                .alloc_contig(wanted)
                .map(|address| (address, wanted))
                .or_else(|| pool.alloc_contig(1).map(|address| (address, 1)));
            let Some((address, count)) = allocation else {
                for &(start, pages) in held[..held_count].iter().rev() {
                    let _ = pool.free_contig(start, pages);
                }
                let _ = pool.free_contig(budget, KEEP_FREE);
                return None;
            };
            if held_count != 0
                && held[held_count - 1].0 + held[held_count - 1].1 as u64 * PAGE == address
            {
                held[held_count - 1].1 += count;
            } else if held_count < HELD_RUNS {
                held[held_count] = (address, count);
                held_count += 1;
            } else {
                let _ = pool.free_contig(address, count);
                for &(start, pages) in held[..held_count].iter().rev() {
                    let _ = pool.free_contig(start, pages);
                }
                let _ = pool.free_contig(budget, KEEP_FREE);
                return None;
            }
        }
        if pool.free_contig(budget, KEEP_FREE).is_err() {
            for &(start, pages) in held[..held_count].iter().rev() {
                let _ = pool.free_contig(start, pages);
            }
            return None;
        }
        Some((held, held_count, before))
    });
    let Some((held, held_count, before)) = reservation else {
        kprintln!("ELF rollback probe: could not reserve an aligned frame budget");
        return false;
    };

    const ROLLBACK_CYCLES: usize = 8;
    let image = build_two_page_failure_elf();
    let mut late_failure = true;
    let mut completed_cycles = 0usize;
    for _ in 0..ROLLBACK_CYCLES {
        let outcome = spawn_user_elf_detailed(&image, 7);
        let mapped_pages = match outcome {
            Err(mapped_pages) => mapped_pages,
            Ok(_) => usize::MAX,
        };
        if let Ok(slot) = outcome {
            locked(|| {
                let (stack, pid, parent) =
                    unsafe { (KSTACKS[slot], PROCESS_IDS[slot], PARENT_IDS[slot]) };
                rollback_spawn_locked(slot, stack, pid, parent);
            });
        }
        if mapped_pages != 1
            || with_frames(|pool| pool.free_frames()) != KEEP_FREE
            || process_table().active() != baseline_active
        {
            late_failure = false;
            break;
        }
        completed_cycles += 1;
    }

    let slot_clean = (1..MAX_THREADS).all(|slot| unsafe {
        ADDRESS_SPACES[slot].is_null()
            && KSTACKS[slot] == 0
            && !IS_USER[slot]
            && PROCESS_IDS[slot] == 0
            && PARENT_IDS[slot] == 0
    });
    let budget_recovered = with_frames(|pool| pool.free_frames() == KEEP_FREE);
    let identity_recovered = process_table().active() == baseline_active;

    let all_frames_recovered = with_frames(|pool| {
        let mut released = true;
        for &(start, pages) in held[..held_count].iter().rev() {
            released &= pool.free_contig(start, pages).is_ok();
        }
        released && pool.free_frames() == before
    });
    kprintln!(
        "ELF rollback probe: cycles={}/{} late={} slot={} budget={} identity={} all_frames={}",
        completed_cycles,
        ROLLBACK_CYCLES,
        late_failure,
        slot_clean,
        budget_recovered,
        identity_recovered,
        all_frames_recovered
    );
    late_failure && slot_clean && budget_recovered && identity_recovered && all_frames_recovered
}

/// Map and populate validated PT_LOAD segments in a process-private 1 MiB window.
fn load_user_elf_pages(slot: usize, bytes: &[u8], plan: &LoadPlan) -> Result<usize, usize> {
    locked(|| {
        let mut image_pages = 0usize;
        let result = (|| {
            let owner = unsafe { PROCESS_IDS[slot] };
            if unsafe { ADDRESS_SPACES[slot].is_null() } {
                create_user_address_space_locked(slot, owner)?;
            }
            for segment in plan.iter() {
                let page_start = segment.memory.start & !(PAGE - 1);
                let page_end = segment.memory.end.checked_add(PAGE - 1).ok_or(())? & !(PAGE - 1);
                let file_virtual_end = segment
                    .memory
                    .start
                    .checked_add(segment.file.len())
                    .ok_or(())?;
                let kind = if segment.flags & 1 != 0 {
                    Kind::UserText
                } else if segment.flags & 2 != 0 {
                    Kind::UserData
                } else {
                    Kind::UserRodata
                };
                let mut virtual_page = page_start;
                while virtual_page < page_end {
                    if image_pages >= MAX_USER_IMAGE_PAGES {
                        return Err(());
                    }
                    let copy_start = virtual_page.max(segment.memory.start);
                    let copy_end = (virtual_page + PAGE).min(file_virtual_end);
                    let source = if copy_start < copy_end {
                        let source_start = segment
                            .file
                            .start
                            .checked_add(copy_start - segment.memory.start)
                            .ok_or(())?;
                        let source_end =
                            source_start.checked_add(copy_end - copy_start).ok_or(())?;
                        Some((
                            bytes
                                .get(source_start as usize..source_end as usize)
                                .ok_or(())?,
                            (copy_start - virtual_page) as usize,
                        ))
                    } else {
                        None
                    };
                    let lease = frames().alloc_owned(owner).ok_or(())?;
                    let frame = lease.address;
                    // SAFETY: the allocator returned a unique identity-mapped page.
                    unsafe { core::ptr::write_bytes(frame as usize as *mut u8, 0, PAGE as usize) };
                    if let Some((src, destination_offset)) = source {
                        // SAFETY: destination is within the freshly allocated frame.
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                src.as_ptr(),
                                (frame as usize as *mut u8).add(destination_offset),
                                src.len(),
                            );
                        }
                    }
                    if map_managed_user_page_locked(slot, virtual_page, lease, kind).is_err() {
                        if frames().release_lease(owner, lease).is_err() {
                            fatal("ELF page mapping rollback failed");
                        }
                        return Err(());
                    }
                    image_pages += 1;
                    virtual_page += PAGE;
                }
            }
            Ok(())
        })();
        if result.is_err() {
            release_user_image_locked(slot);
            Err(image_pages)
        } else {
            Ok(image_pages)
        }
    })
}

/// Load an executable from the caller's mounted VFS and create a direct child.
/// The single shared staging buffer is guarded across preemption; no userspace
/// pointer or device DMA address is ever passed to the ELF loader.
fn spawn_user_file(slot: usize, path: &str) -> Option<u64> {
    if !process_has_block_right(slot, RIGHT_READ) {
        kprintln!("file-exec: caller lacks block READ capability");
        return None;
    }
    if EXEC_IMAGE_BUSY
        .compare_exchange(false, true, SeqCst, SeqCst)
        .is_err()
    {
        kprintln!("file-exec: staging buffer is busy");
        return None;
    }
    struct BusyGuard;
    impl Drop for BusyGuard {
        fn drop(&mut self) {
            EXEC_IMAGE_BUSY.store(false, SeqCst);
        }
    }
    let _busy_guard = BusyGuard;

    let fd = match with_nebula_vfs(|filesystem| filesystem.open(slot, path, 0)) {
        Some(Ok(fd)) => fd,
        Some(Err(error)) => {
            kprintln!("file-exec: VFS open failed: {:?}", error);
            return None;
        }
        None => {
            kprintln!("file-exec: VFS is unavailable");
            return None;
        }
    };
    let mut image_len = 0usize;
    let mut failed = false;
    loop {
        let mut chunk = [0u8; nebula_core::fs::MAX_FILE_BYTES];
        let read = with_nebula_vfs(|filesystem| filesystem.read(slot, fd, &mut chunk));
        match read {
            Some(Ok(0)) => break,
            Some(Ok(count)) if count <= chunk.len() => {
                let Some(end) = image_len.checked_add(count) else {
                    failed = true;
                    break;
                };
                if end > MAX_EXEC_IMAGE_BYTES {
                    failed = true;
                    break;
                }
                // SAFETY: EXEC_IMAGE_BUSY grants exclusive ownership of this
                // bounded kernel buffer until BusyGuard drops.
                unsafe {
                    EXEC_IMAGE_BUFFER[image_len..end].copy_from_slice(&chunk[..count]);
                }
                image_len = end;
            }
            Some(Err(error)) => {
                kprintln!("file-exec: VFS read failed: {:?}", error);
                failed = true;
                break;
            }
            None => {
                kprintln!("file-exec: VFS read unavailable");
                failed = true;
                break;
            }
            Some(Ok(count)) => {
                kprintln!("file-exec: invalid VFS read count {}", count);
                failed = true;
                break;
            }
        }
    }
    let close = with_nebula_vfs(|filesystem| filesystem.close(slot, fd));
    let close_ok = matches!(close, Some(Ok(())));
    if failed || !close_ok || image_len == 0 {
        if !close_ok {
            kprintln!("file-exec: VFS close failed");
        }
        if image_len == 0 {
            kprintln!("file-exec: executable is empty");
        }
        unsafe {
            EXEC_IMAGE_BUFFER[..image_len].fill(0);
        }
        return None;
    }
    // SAFETY: the busy guard prevents another exec syscall from modifying the
    // staging bytes until the validated ELF has been copied into owned frames.
    let load_result = {
        let image = unsafe { &EXEC_IMAGE_BUFFER[..image_len] };
        spawn_user_elf_detailed(image, 5)
    };
    // Do not retain executable bytes in the shared kernel staging buffer after
    // the process owns its private mapped image.
    unsafe {
        EXEC_IMAGE_BUFFER[..image_len].fill(0);
    }
    let child_slot = match load_result {
        Ok(child_slot) => child_slot,
        Err(mapped_pages) => {
            kprintln!(
                "file-exec: ELF spawn failed after {} mapped pages",
                mapped_pages
            );
            return None;
        }
    };
    Some(process_id(child_slot))
}

/// Start a kernel-resident EL0/PL0 test task. Production userspace children must use
/// `spawn_embedded_entry`, which maps the embedded ELF into the new address space.
pub fn spawn_user(entry: usize, arg: usize, prio: u8) -> Option<usize> {
    let (lo, hi) = arch::user_text();
    if (entry as u64) < lo || entry as u64 >= hi {
        return None;
    }
    spawn(entry, arg, prio, true)
}

/// Detailed internal spawn result retains the number of successfully mapped ELF pages
/// when loading fails, allowing the boot regression test to prove a late rollback.
fn spawn_user_elf_detailed(bytes: &[u8], prio: u8) -> Result<usize, usize> {
    let machine = if cfg!(target_arch = "aarch64") {
        Machine::Aarch64
    } else {
        Machine::Arm
    };
    let plan = elf::validate(bytes, machine).map_err(|error| {
        kprintln!("file-exec: ELF validation rejected image: {:?}", error);
        0usize
    })?;
    spawn_user_elf_plan(bytes, &plan, prio, plan.entry as usize, 0)
}

/// Load the same validated embedded image at a caller-selected executable entry.
/// The requested entry must belong to a PF_X segment; arbitrary user addresses are rejected.
fn spawn_user_elf_detailed_at(
    bytes: &[u8],
    prio: u8,
    entry: usize,
    arg: usize,
) -> Result<usize, usize> {
    let machine = if cfg!(target_arch = "aarch64") {
        Machine::Aarch64
    } else {
        Machine::Arm
    };
    let plan = elf::validate(bytes, machine).map_err(|_| 0usize)?;
    let entry = entry as u64;
    if !plan.iter().any(|segment| {
        segment.flags & 1 != 0 && entry >= segment.memory.start && entry < segment.memory.end
    }) {
        return Err(0);
    }
    spawn_user_elf_plan(bytes, &plan, prio, entry as usize, arg)
}

fn spawn_user_elf_plan(
    bytes: &[u8],
    plan: &LoadPlan,
    prio: u8,
    entry: usize,
    arg: usize,
) -> Result<usize, usize> {
    // Keep the new thread unrunnable until its managed root and every ELF page
    // are installed. The outer lock prevents IRQ-driven scheduling from observing
    // a partially initialized process.
    locked(|| {
        let slot = spawn(entry, arg, prio, true).ok_or_else(|| {
            kprintln!("file-exec: no scheduler slot or kernel stack available");
            0usize
        })?;
        match load_user_elf_pages(slot, bytes, plan) {
            Ok(_) => Ok(slot),
            Err(mapped_pages) => {
                let (stack, pid, parent) =
                    unsafe { (KSTACKS[slot], PROCESS_IDS[slot], PARENT_IDS[slot]) };
                // Reuse the same complete rollback path used by stack/root creation.
                // This also frees the kernel stack and clears every slot-owned field.
                rollback_spawn_locked(slot, stack, pid, parent);
                Err(mapped_pages)
            }
        }
    })
}

/// Create a new isolated user process from a validated, statically linked ELF image.
pub fn spawn_user_elf(bytes: &[u8], prio: u8) -> Option<usize> {
    spawn_user_elf_detailed(bytes, prio).ok()
}

/// Spawn a child from the embedded init image at one of its executable entry points.
/// Child address spaces receive a complete private image and stack; device capabilities
/// remain ungranted unless a separate explicit grant is performed.
pub fn spawn_embedded_entry(entry: usize, arg: usize) -> Option<u64> {
    if EMBEDDED_INIT_ELF.is_empty() {
        return None;
    }
    let slot = spawn_user_elf_detailed_at(EMBEDDED_INIT_ELF, 5, entry, arg).ok()?;
    Some(process_id(slot))
}

/// Spawn the build-integrated Zig init executable. Returns its process identifier.
pub fn spawn_embedded_init() -> Option<u64> {
    if EMBEDDED_INIT_ELF.is_empty() {
        return None;
    }
    let slot = spawn_user_elf(EMBEDDED_INIT_ELF, 7)?;
    let pid = process_id(slot);
    // The embedded init service receives the only initial block-device grant.
    // Child processes do not inherit device authority implicitly.
    let grant = locked(|| {
        handle_table().insert(
            pid,
            BLOCK_DEVICE_OBJECT_ID,
            ObjectType::Device,
            RIGHT_READ | RIGHT_WRITE | RIGHT_TRANSFER,
        )
    });
    if grant.is_err() {
        fatal("could not grant embedded init its block-device capability");
    }
    let network_grant = locked(|| {
        handle_table().insert(
            pid,
            NETWORK_DEVICE_OBJECT_ID,
            ObjectType::Device,
            RIGHT_READ | RIGHT_WRITE | RIGHT_TRANSFER,
        )
    });
    if network_grant.is_err() {
        fatal("could not grant embedded init its network packet/configuration capability");
    }
    if crate::virtio_input::device_count() != 0 {
        let input_grant = locked(|| {
            handle_table().insert(
                pid,
                INPUT_DEVICE_OBJECT_ID,
                ObjectType::Device,
                RIGHT_READ | RIGHT_TRANSFER,
            )
        });
        if input_grant.is_err() {
            fatal("could not grant embedded init its input-event capability");
        }
    }
    // Only the designated odd-PID init instance may submit compositor frames.
    // Child processes never inherit device authority implicitly.
    if (pid & 1) == 1 && crate::virtio_gpu::is_initialized() {
        let gpu_grant = locked(|| {
            handle_table().insert(
                pid,
                GPU_DEVICE_OBJECT_ID,
                ObjectType::Device,
                RIGHT_WRITE | RIGHT_TRANSFER,
            )
        });
        if gpu_grant.is_err() {
            fatal("could not grant designated init its GPU presentation capability");
        }
    }
    kprintln!(
        "capability: granted block read/write, network packet/configuration read-write and available input-event read to init pid={:#x}",
        pid
    );
    Some(pid)
}

// ---- traps ---------------------------------------------------------------------------
/// Save the outgoing context, pick the next thread and install its address space.
fn reschedule(f: *mut Frame) -> *mut Frame {
    let s = sched();
    let sp = s.switch(f as usize);
    // Complete an elapsed-sleep report only after the sleeping thread is selected again.
    let resumed = s.current;
    unsafe {
        if SLEEP_REPORT_PENDING[resumed] {
            let elapsed = s.now.saturating_sub(SLEEP_REPORT_START[resumed]);
            (*(sp as *mut Frame)).set_ret(elapsed);
            SLEEP_REPORT_PENDING[resumed] = false;
        }
    }
    // Synchronize the kernel-owned process registry with the scheduler's live states.
    // This is deliberately metadata synchronization: scheduler slots still own execution.
    for slot in 1..MAX_THREADS {
        let pid = unsafe { PROCESS_IDS[slot] };
        if pid == 0 {
            continue;
        }
        let current = process_table().get(pid).map(|p| p.state);
        let thread_state = s.threads[slot].state;
        let next = match (thread_state, current) {
            (ThreadState::Ready, Ok(ProcessState::Running | ProcessState::Blocked)) => {
                Some(ProcessState::Runnable)
            }
            (ThreadState::Running, Ok(ProcessState::Runnable)) => Some(ProcessState::Running),
            (ThreadState::Running, Ok(ProcessState::Blocked)) => Some(ProcessState::Running),
            (ThreadState::Sleeping(_), Ok(ProcessState::Running)) => Some(ProcessState::Blocked),
            (ThreadState::Blocked, Ok(ProcessState::Running)) => Some(ProcessState::Blocked),
            (
                ThreadState::Zombie,
                Ok(ProcessState::Running | ProcessState::Runnable | ProcessState::Blocked),
            ) => Some(ProcessState::Exited(
                (OUTCOME[slot].load(SeqCst) & 0xffff_ffff) as i32,
            )),
            _ => None,
        };
        if let Some(next) = next {
            if process_table().transition(pid, next).is_err() {
                fatal("scheduler/process registry state mismatch");
            }
            if matches!(next, ProcessState::Exited(_)) {
                wake_child_waiter_locked(s, slot);
            }
        }
        let ran = s.threads[slot].ran_ticks;
        let delta = unsafe {
            let previous = PROCESS_ACCOUNTED_TICKS[slot];
            PROCESS_ACCOUNTED_TICKS[slot] = ran;
            ran.saturating_sub(previous)
        };
        let pages = unsafe {
            let pointer = ADDRESS_SPACES[slot];
            if pointer.is_null() {
                0
            } else {
                (*pointer).mapping_count().min(u16::MAX as usize) as u16
            }
        };
        let handles = handle_table().count_owner(pid).min(u16::MAX as usize) as u16;
        if process_table().account(pid, pages, handles, delta).is_err() {
            fatal("process resource accounting failed");
        }
    }
    // SAFETY: trap context, IRQs masked.
    unsafe {
        let space = if IS_USER[s.current] { s.current } else { 0 };
        if space != ACTIVE_SPACE {
            arch::activate(space);
            ACTIVE_SPACE = space;
        }
    }
    // The outgoing process is no longer running under its old root. Reclaim deferred
    // address spaces only after the new TTBR root has been installed.
    for slot in 1..MAX_THREADS {
        let pending = unsafe { PENDING_ADDRESS_SPACE_RELEASE[slot] };
        if pending && slot != unsafe { ACTIVE_SPACE } {
            release_user_image_locked(slot);
        }
    }
    sp as *mut Frame
}

pub fn on_trap(f: *mut Frame, ev: Event, from_user: bool) -> *mut Frame {
    // SAFETY: f is the frame the vector stub just pushed on the current kernel stack.
    let fr = unsafe { &mut *f };
    match ev {
        Event::Irq => {
            // SAFETY: GIC is initialised before IRQs are unmasked.
            let Some(gic) = (unsafe { (*(&raw const GIC)).as_ref() }) else {
                fatal("irq before gic")
            };
            let id = gic.ack();
            if id >= 1020 {
                return f; // spurious
            }
            if id == TIMER_PPI {
                let mut tick_due = false;
                let mut work_queued = false;
                let now_ns = locked(|| {
                    let now = timekeeper().update(arch::counter());
                    let next_tick = unsafe { NEXT_TICK_NS };
                    let interval = 1_000_000_000 / HZ;
                    if now >= next_tick {
                        let elapsed = 1 + (now - next_tick) / interval;
                        sched().advance_time_by(elapsed);
                        let advance = elapsed.saturating_mul(interval);
                        // Saturation prevents a wrapped next-tick deadline.
                        unsafe { NEXT_TICK_NS = next_tick.saturating_add(advance) };
                        tick_due = true;
                    }
                    while deferred_work().remaining_capacity() != 0 {
                        let Some((_, handler, argument)) = deadlines().pop_expired_callback(now)
                        else {
                            break;
                        };
                        if deferred_work().enqueue(handler, argument).is_err() {
                            fatal("deferred deadline queue capacity changed unexpectedly");
                        }
                        work_queued = true;
                    }
                    if work_queued {
                        wake_deferred_worker_locked();
                    }
                    arm_next_timer_locked(now);
                    now
                });
                let _ = now_ns;
                gic.eoi(id);
                return if tick_due || work_queued {
                    reschedule(f)
                } else {
                    f
                };
            }
            let _ = irq_table().dispatch(id);
            gic.eoi(id);
            f
        }
        Event::Syscall => syscall(f, fr, from_user),
        Event::Fault(kind) => {
            if from_user {
                // A faulting process is terminated; retain architectural fault details for
                // unexpected translation/access faults during address-space integration.
                let id = sched().current;
                if matches!(kind, FaultKind::Other | FaultKind::PermExec) {
                    kprintln!(
                        "user fault detail: slot={} pid={:#x} root={:#x}",
                        id,
                        unsafe { PROCESS_IDS[id] },
                        address_space_root(id).unwrap_or(0),
                    );
                    fr.describe();
                }
                USER_DATA_MAPPED[id].store(false, SeqCst);
                locked(|| defer_release_user_image_locked(id));
                OUTCOME[id].store(FAULTED | kind as u64, SeqCst);
                close_vfs_owner(id);
                locked(|| unsafe {
                    revoke_ipc_channel_locked(id);
                    handle_table().revoke_all(PROCESS_IDS[id]);
                    IPC_WAITERS[id].clear();
                    CHILD_WAITERS[id].clear();
                    WAIT_CHILD_PID[id] = 0;
                    WAIT_SYSCALL_FRAMES[id] = core::ptr::null_mut();
                });
                sched().exit_current_zombie();
                return reschedule(f);
            }
            if kind != FaultKind::Other && EXPECT_FAULT.swap(false, SeqCst) {
                FAULT_SEEN.store(kind as u64, SeqCst);
                match kind {
                    FaultKind::PermExec => fr.return_to_caller(),
                    _ => fr.skip_instruction(),
                }
                return f;
            }
            kprintln!("NEBULA FATAL: unexpected kernel exception");
            fr.describe();
            poweroff()
        }
    }
}

fn process_id(slot: usize) -> u64 {
    locked(|| unsafe { PROCESS_IDS[slot] })
}

/// Return Some(0) while a child is still running, its encoded exit result when reaped,
/// and None when the PID is not a live child of this caller.
fn terminate_child_locked(parent_slot: usize, pid: u64, code: u32) -> Option<usize> {
    // SAFETY: caller holds the IRQ-masked single-core kernel lock.
    unsafe {
        let parent_pid = PROCESS_IDS[parent_slot];
        for child in 1..MAX_THREADS {
            if PROCESS_IDS[child] != pid
                || PARENT_IDS[child] != parent_pid
                || !IS_USER[child]
                || matches!(
                    sched().threads[child].state,
                    ThreadState::Zombie | ThreadState::Dead | ThreadState::Free
                )
            {
                continue;
            }
            if process_table()
                .transition(pid, ProcessState::Exited(code as i32))
                .is_err()
            {
                return None;
            }
            OUTCOME[child].store(EXITED | code as u64, SeqCst);
            USER_DATA_MAPPED[child].store(false, SeqCst);
            defer_release_user_image_locked(child);
            sched().threads[child].state = ThreadState::Zombie;
            return Some(child);
        }
    }
    None
}

fn wait_child_locked(parent_slot: usize, pid: u64) -> Option<u64> {
    // SAFETY: caller holds the IRQ-masked single-CPU kernel lock.
    unsafe {
        let parent_pid = PROCESS_IDS[parent_slot];
        for child in 1..MAX_THREADS {
            if PROCESS_IDS[child] != pid || PARENT_IDS[child] != parent_pid || !IS_USER[child] {
                continue;
            }
            match sched().threads[child].state {
                ThreadState::Zombie => {
                    if !matches!(process_table().wait_child(parent_pid, pid), Ok(Some(_))) {
                        return None;
                    }
                    let result = OUTCOME[child].load(SeqCst);
                    kprintln!("process: wait reaped pid {:#x} outcome {:#x}", pid, result);
                    release_user_image_locked(child);
                    if process_table().reap(parent_pid, pid).is_err() {
                        fatal("process registry refused child reap");
                    }
                    // A zombie no longer executes on its kernel stack. Reclaim it
                    // during reap instead of retaining four frames until slot reuse.
                    let kernel_stack = KSTACKS[child];
                    if kernel_stack != 0 {
                        if frames().free_contig(kernel_stack, STACK_FRAMES).is_err() {
                            fatal("reaped child kernel stack bookkeeping is corrupt");
                        }
                        KSTACKS[child] = 0;
                    }
                    revoke_ipc_channel_locked(child);
                    handle_table().revoke_all(pid);
                    sched().threads[child].state = ThreadState::Dead;
                    PROCESS_IDS[child] = 0;
                    PARENT_IDS[child] = 0;
                    IPC_QUEUES[child].clear();
                    IPC_WAITERS[child].clear();
                    CHILD_WAITERS[child].clear();
                    WAIT_CHILD_PID[child] = 0;
                    WAIT_SYSCALL_FRAMES[child] = core::ptr::null_mut();
                    USER_DATA_MAPPED[child].store(false, SeqCst);
                    PROCESS_ACCOUNTED_TICKS[child] = 0;
                    return Some(result);
                }
                ThreadState::Ready
                | ThreadState::Running
                | ThreadState::Sleeping(_)
                | ThreadState::Blocked => return Some(0),
                _ => return None,
            }
        }
        None
    }
}

pub fn wait_child(parent_slot: usize, pid: u64) -> Option<u64> {
    locked(|| wait_child_locked(parent_slot, pid))
}

/// Wake the next live waiter and rewind its saved trap frame so the syscall retries.
fn wake_one_waiter_locked(queue: &mut WaitQueue, scheduler: &mut Scheduler) -> bool {
    while let Some(key) = queue.wake_one() {
        let slot = key.slot as usize;
        if !scheduler.wake_key(key) {
            continue;
        }
        // SAFETY: each blocked slot's saved trap frame remains on its kernel stack until resumed.
        unsafe {
            let frame = WAIT_SYSCALL_FRAMES[slot];
            if !frame.is_null() {
                (*frame).retry_syscall();
            }
            WAIT_SYSCALL_FRAMES[slot] = core::ptr::null_mut();
        }
        return true;
    }
    false
}

/// Notify a parent waiting for this exact child PID. Called during scheduler transition
/// while the single-CPU kernel lock is held.
fn wake_child_waiter_locked(scheduler: &mut Scheduler, child_slot: usize) {
    // SAFETY: caller serializes process and scheduler state with IRQs masked.
    unsafe {
        let child_pid = PROCESS_IDS[child_slot];
        let parent_pid = PARENT_IDS[child_slot];
        if child_pid == 0 || parent_pid == 0 {
            return;
        }
        let Some(parent_slot) = (1..MAX_THREADS).find(|&slot| PROCESS_IDS[slot] == parent_pid)
        else {
            return;
        };
        if WAIT_CHILD_PID[parent_slot] != child_pid {
            return;
        }
        if wake_one_waiter_locked(&mut CHILD_WAITERS[parent_slot], scheduler) {
            WAIT_CHILD_PID[parent_slot] = 0;
        }
    }
}

/// Reap a user process from kernel self-tests after observing its zombie state.
pub fn reap_user_for_test(id: usize) -> bool {
    locked(|| {
        if id == 0 || id >= MAX_THREADS {
            return false;
        }
        // SAFETY: the slot is inspected and reclaimed with IRQs masked.
        unsafe {
            if sched().threads[id].state != ThreadState::Zombie {
                return false;
            }
            let pid = PROCESS_IDS[id];
            let parent = PARENT_IDS[id];
            if pid == 0 || process_table().reap(parent, pid).is_err() {
                return false;
            }
            revoke_ipc_channel_locked(id);
            handle_table().revoke_all(pid);
            release_user_image_locked(id);
            // The self-test reaper has the same ownership duty as wait_child:
            // a dead slot must not retain its kernel-stack allocation.
            let kernel_stack = KSTACKS[id];
            if kernel_stack != 0 {
                if frames().free_contig(kernel_stack, STACK_FRAMES).is_err() {
                    fatal("self-test reaped kernel stack bookkeeping is corrupt");
                }
                KSTACKS[id] = 0;
            }
            sched().threads[id].state = ThreadState::Dead;
            PROCESS_IDS[id] = 0;
            PARENT_IDS[id] = 0;
            PROCESS_ACCOUNTED_TICKS[id] = 0;
            IPC_QUEUES[id].clear();
            IPC_WAITERS[id].clear();
            CHILD_WAITERS[id].clear();
            WAIT_CHILD_PID[id] = 0;
            WAIT_SYSCALL_FRAMES[id] = core::ptr::null_mut();
            USER_DATA_MAPPED[id].store(false, SeqCst);
            true
        }
    })
}

fn send_message(sender_slot: usize, destination_pid: u64, payload: &[u8]) -> bool {
    let Some(message) = nebula_core::ipc::Message::new(process_id(sender_slot), payload) else {
        return false;
    };
    locked(|| unsafe {
        let sender_pid = PROCESS_IDS[sender_slot];
        for destination in 1..MAX_THREADS {
            if PROCESS_IDS[destination] != destination_pid || !IS_USER[destination] {
                continue;
            }
            let related =
                PARENT_IDS[destination] == sender_pid || PARENT_IDS[sender_slot] == destination_pid;
            if handle_table()
                .authorize_object(
                    sender_pid,
                    ipc_channel_object(destination),
                    ObjectType::Channel,
                    RIGHT_WRITE,
                )
                .is_err()
            {
                return false;
            }
            let alive = matches!(
                sched().threads[destination].state,
                ThreadState::Ready
                    | ThreadState::Running
                    | ThreadState::Sleeping(_)
                    | ThreadState::Blocked
            );
            if !related || !alive || IPC_QUEUES[destination].enqueue(message).is_err() {
                return false;
            }
            let scheduler = sched();
            let _ = wake_one_waiter_locked(&mut IPC_WAITERS[destination], scheduler);
            return true;
        }
        false
    })
}

fn receive_message_or_block(
    slot: usize,
    frame: *mut Frame,
    block_if_empty: bool,
) -> Result<Option<nebula_core::ipc::Message>, ()> {
    locked(|| unsafe {
        let receiver_pid = PROCESS_IDS[slot];
        if receiver_pid == 0
            || handle_table()
                .authorize_object(
                    receiver_pid,
                    ipc_channel_object(slot),
                    ObjectType::Channel,
                    RIGHT_READ,
                )
                .is_err()
        {
            return Err(());
        }
        if let Some(message) = IPC_QUEUES[slot].dequeue() {
            return Ok(Some(message));
        }
        if !block_if_empty {
            return Ok(None);
        }
        let key = sched().thread_key(slot).ok_or(())?;
        IPC_WAITERS[slot].enqueue(key).map_err(|_| ())?;
        WAIT_SYSCALL_FRAMES[slot] = frame;
        sched().block_current();
        Ok(None)
    })
}

fn readable_user_ranges(_slot: usize) -> [(u64, u64); 1] {
    [(USER_VA_MIN, USER_VA_MAX)]
}

fn writable_user_ranges(_slot: usize) -> [(u64, u64); 1] {
    [(USER_VA_MIN, USER_VA_MAX)]
}

fn user_buffer_valid(
    slot: usize,
    address: u64,
    length: u64,
    write: bool,
    allowed: &[(u64, u64)],
) -> bool {
    uaccess::range_ok_limit(address, length, allowed, length)
        && arch::user_range_access_ok(slot, address, length, write)
}

fn copy_from_user(slot: usize, address: u64, output: &mut [u8], allowed: &[(u64, u64)]) -> bool {
    let Ok(length) = u64::try_from(output.len()) else {
        return false;
    };
    if !user_buffer_valid(slot, address, length, false, allowed) {
        return false;
    }
    // SAFETY: output is a valid kernel slice. The architecture copy routine catches
    // an unexpected hardware fault and returns the copied prefix length.
    unsafe {
        arch::copy_from_user(output.as_mut_ptr(), address as *const u8, output.len())
            == output.len()
    }
}

fn copy_to_user(slot: usize, address: u64, input: &[u8], allowed: &[(u64, u64)]) -> bool {
    let Ok(length) = u64::try_from(input.len()) else {
        return false;
    };
    if !user_buffer_valid(slot, address, length, true, allowed) {
        return false;
    }
    // SAFETY: input is a valid kernel slice. The architecture copy routine catches
    // an unexpected hardware fault and returns the copied prefix length.
    unsafe { arch::copy_to_user(address as *mut u8, input.as_ptr(), input.len()) == input.len() }
}

fn copy_user_path(
    slot: usize,
    address: u64,
    output: &mut [u8; nebula_core::fs::vfs::MAX_PATH],
) -> Option<usize> {
    let allowed = readable_user_ranges(slot);
    for (index, byte) in output.iter_mut().enumerate() {
        let source = address.checked_add(index as u64)?;
        let mut value = [0u8; 1];
        if !copy_from_user(slot, source, &mut value, &allowed) {
            return None;
        }
        if value[0] == 0 {
            return Some(index);
        }
        *byte = value[0];
    }
    None
}

fn syscall(f: *mut Frame, fr: &mut Frame, from_user: bool) -> *mut Frame {
    let (n, a0, a1) = fr.syscall_args();
    if n == SYS_ABI_VERSION {
        fr.set_ret(ABI_VERSION);
        return f;
    }
    if n == SYS_SPAWN {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let parent = sched().current;
        let entry = usize::try_from(a0);
        let argument = usize::try_from(a1);
        match (entry, argument) {
            (Ok(entry), Ok(argument)) => {
                let (user_lo, user_hi) = arch::user_text();
                if (entry as u64) >= user_lo && (entry as u64) < user_hi {
                    match spawn_user(entry, argument, 5) {
                        Some(slot) => {
                            let pid = process_id(slot);
                            kprintln!(
                                "process: parent slot {} spawned built-in child pid {:#x} entry {:#x}",
                                parent,
                                pid,
                                entry
                            );
                            fr.set_ret(pid);
                        }
                        None => fr.set_ret(ERR),
                    }
                } else {
                    match spawn_embedded_entry(entry, argument) {
                        Some(pid) => {
                            kprintln!(
                                "process: parent slot {} spawned embedded child pid {:#x} entry {:#x}",
                                parent,
                                pid,
                                entry
                            );
                            fr.set_ret(pid);
                        }
                        None => {
                            kprintln!("process: rejected child entry {:#x}", a0);
                            fr.set_ret(ERR);
                        }
                    }
                }
            }
            _ => fr.set_ret(ERR),
        }
        return f;
    }
    if n == SYS_EXEC_FILE {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let mut path_bytes = [0u8; nebula_core::fs::vfs::MAX_PATH];
        let Some(path_len) = copy_user_path(slot, a0, &mut path_bytes) else {
            fr.set_ret(ERR);
            return f;
        };
        let Ok(path) = core::str::from_utf8(&path_bytes[..path_len]) else {
            fr.set_ret(ERR);
            return f;
        };
        fr.set_ret(spawn_user_file(slot, path).unwrap_or(ERR));
        return f;
    }
    if n == SYS_TERMINATE_CHILD {
        if !from_user || a1 > i32::MAX as u64 || a0 == 0 {
            fr.set_ret(ERR);
            return f;
        }
        let parent = sched().current;
        let child = locked(|| terminate_child_locked(parent, a0, a1 as u32));
        if let Some(child_slot) = child {
            close_vfs_owner(child_slot);
            fr.set_ret(0);
        } else {
            fr.set_ret(ERR);
        }
        return f;
    }
    if n == SYS_WAIT {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let parent = sched().current;
        let (result, blocked) = locked(|| unsafe {
            match wait_child_locked(parent, a0) {
                Some(0) => {
                    let Some(key) = sched().thread_key(parent) else {
                        return (None, false);
                    };
                    if CHILD_WAITERS[parent].enqueue(key).is_err() {
                        return (None, false);
                    }
                    WAIT_CHILD_PID[parent] = a0;
                    WAIT_SYSCALL_FRAMES[parent] = f;
                    sched().block_current();
                    (Some(0), true)
                }
                other => (other, false),
            }
        });
        if blocked {
            return reschedule(f);
        }
        match result {
            Some(value @ 1..=u64::MAX) => fr.set_ret(value),
            Some(0) => fr.set_ret(ERR),
            None => {
                kprintln!(
                    "process: wait rejected parent slot {} pid {:#x}, child pid {:#x}",
                    parent,
                    process_id(parent),
                    a0
                );
                fr.set_ret(ERR);
            }
        }
        return f;
    }
    if n == SYS_WAIT_NONBLOCK {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let parent = sched().current;
        match locked(|| wait_child_locked(parent, a0)) {
            Some(0) => fr.set_ret(0),
            Some(value) => fr.set_ret(value),
            None => fr.set_ret(ERR),
        }
        return f;
    }
    if n == SYS_GETPID {
        if from_user {
            fr.set_ret(process_id(sched().current));
        } else {
            fr.set_ret(ERR);
        }
        return f;
    }
    if n == SYS_GETPPID {
        if from_user {
            let slot = sched().current;
            fr.set_ret(locked(|| unsafe { PARENT_IDS[slot] }));
        } else {
            fr.set_ret(ERR);
        }
        return f;
    }
    if n == SYS_MMAP {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let mapped = locked(|| {
            if USER_DATA_MAPPED[slot].load(SeqCst)
                || map_user_page(slot, arch::user_data_window().0, Kind::UserData).is_err()
            {
                return false;
            }
            USER_DATA_MAPPED[slot].store(true, SeqCst);
            true
        });
        fr.set_ret(if mapped {
            arch::user_data_window().0
        } else {
            ERR
        });
        return f;
    }
    if n == SYS_MUNMAP {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let unmapped = locked(|| {
            if !USER_DATA_MAPPED[slot].load(SeqCst)
                || unmap_user_page(slot, arch::user_data_window().0).is_err()
            {
                return false;
            }
            USER_DATA_MAPPED[slot].store(false, SeqCst);
            true
        });
        fr.set_ret(if unmapped { 0 } else { ERR });
        return f;
    }
    if n == SYS_BLOCK_READ_SECTOR {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        if !process_has_block_right(slot, RIGHT_READ) {
            kprintln!(
                "security: denied block read for pid={:#x}",
                process_id(slot)
            );
            fr.set_ret(ERR);
            return f;
        }
        let sector_bytes = 512u64;
        kprintln!(
            "syscall: block-read pid={:#x} sector={} dst={:#x}",
            process_id(slot),
            a0,
            a1
        );
        let writable = writable_user_ranges(slot);
        if !user_buffer_valid(slot, a1, sector_bytes, true, &writable) {
            kprintln!("syscall: block-read rejected user range");
            fr.set_ret(ERR);
            return f;
        }
        let mut sector = [0u8; 512];
        let read = locked(|| crate::virtio_blk::read_sector(a0, &mut sector));
        if matches!(read, Err(crate::virtio_blk::BlockError::Timeout)) {
            if recover_block_after_timeout() {
                kprintln!("virtio-blk: read timeout recovery PASS; request not replayed");
            } else {
                kprintln!("virtio-blk: read timeout recovery FAILED; device unavailable");
            }
        }
        if read.is_ok() {
            kprintln!("syscall: block-read completed");
            fr.set_ret(if copy_to_user(slot, a1, &sector, &writable) {
                sector_bytes
            } else {
                ERR
            });
        } else {
            kprintln!("syscall: block-read failed: {:?}", read.err());
            fr.set_ret(ERR);
        }
        return f;
    }

    if n == SYS_BLOCK_WRITE_SECTOR {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        if !process_has_block_right(slot, RIGHT_WRITE) {
            kprintln!(
                "security: denied block write for pid={:#x}",
                process_id(slot)
            );
            fr.set_ret(ERR);
            return f;
        }
        let sector_bytes = 512u64;
        let allowed = readable_user_ranges(slot);
        let mut sector = [0u8; 512];
        if !copy_from_user(slot, a1, &mut sector, &allowed) {
            fr.set_ret(ERR);
            return f;
        }
        let written = locked(|| crate::virtio_blk::write_sector(a0, &sector));
        if matches!(written, Err(crate::virtio_blk::BlockError::Timeout)) {
            if recover_block_after_timeout() {
                kprintln!("virtio-blk: write timeout recovery PASS; uncertain write not replayed");
            } else {
                kprintln!("virtio-blk: write timeout recovery FAILED; device unavailable");
            }
        }
        fr.set_ret(if written.is_ok() { sector_bytes } else { ERR });
        return f;
    }

    if n == SYS_INPUT_READ {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        if !process_has_input_right(slot, RIGHT_READ) {
            fr.set_ret(ERR);
            return f;
        }
        let event_result = locked(crate::virtio_input::poll_event);
        for _ in 0..2 {
            let fault = locked(crate::virtio_input::take_faulted_device);
            let Some((device_id, error)) = fault else {
                break;
            };
            kprintln!(
                "virtio-input: device {} queue fault: {:?}",
                device_id,
                error
            );
            if recover_input_after_fault(device_id) {
                kprintln!("virtio-input: device {} runtime recovery PASS", device_id);
            } else {
                kprintln!(
                    "virtio-input: device {} recovery exhausted; device quarantined",
                    device_id
                );
            }
        }
        let event = match event_result {
            Ok(Some((device_id, event))) => UserInputEvent {
                device_id,
                event_type: event.event_type,
                code: event.code,
                value: event.value,
            },
            Ok(None) => {
                fr.set_ret(0);
                return f;
            }
            Err(error) => {
                kprintln!("virtio-input: event poll failed: {:?}", error);
                fr.set_ret(ERR);
                return f;
            }
        };
        let bytes = unsafe {
            core::slice::from_raw_parts(
                (&event as *const UserInputEvent).cast::<u8>(),
                core::mem::size_of::<UserInputEvent>(),
            )
        };
        let writable = writable_user_ranges(slot);
        if copy_to_user(slot, a0, bytes, &writable) {
            input_timeout_recovery_self_test(&event);
            fr.set_ret(bytes.len() as u64);
        } else {
            fr.set_ret(ERR);
        }
        return f;
    }

    if n == SYS_NET_SEND {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        if !process_has_network_right(slot, RIGHT_WRITE)
            || a1 < 14
            || a1 as usize > MAX_NETWORK_FRAME_BYTES
        {
            fr.set_ret(ERR);
            return f;
        }
        let allowed = readable_user_ranges(slot);
        let mut packet = [0u8; MAX_NETWORK_FRAME_BYTES];
        let length = a1 as usize;
        if !copy_from_user(slot, a0, &mut packet[..length], &allowed) {
            fr.set_ret(ERR);
            return f;
        }
        let result = locked(|| crate::virtio_net::send_frame(&packet[..length]));
        if matches!(result, Err(crate::virtio_net::NetError::TxTimeout)) {
            if recover_network_after_timeout() {
                kprintln!("virtio-net: timeout recovery PASS; uncertain frame not replayed");
            } else {
                kprintln!("virtio-net: timeout recovery FAILED; device unavailable");
            }
        }
        fr.set_ret(if result.is_ok() { length as u64 } else { ERR });
        return f;
    }

    if n == SYS_NET_RECV {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        if !process_has_network_right(slot, RIGHT_READ)
            || a1 < 14
            || a1 as usize > MAX_NETWORK_FRAME_BYTES
        {
            fr.set_ret(ERR);
            return f;
        }
        let writable = writable_user_ranges(slot);
        if !user_buffer_valid(slot, a0, a1, true, &writable) {
            fr.set_ret(ERR);
            return f;
        }
        let mut packet = [0u8; MAX_NETWORK_FRAME_BYTES];
        match locked(|| crate::virtio_net::receive_frame(&mut packet[..a1 as usize])) {
            Ok(Some(length)) => {
                fr.set_ret(if copy_to_user(slot, a0, &packet[..length], &writable) {
                    length as u64
                } else {
                    ERR
                });
            }
            Ok(None) => fr.set_ret(0),
            Err(_) => fr.set_ret(ERR),
        }
        return f;
    }

    if n == SYS_GPU_PRESENT {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let frame_bytes = crate::virtio_gpu::USER_FRAME_BYTES as u64;
        if !process_has_gpu_right(slot, RIGHT_WRITE) || a1 != frame_bytes {
            fr.set_ret(ERR);
            return f;
        }
        let readable = readable_user_ranges(slot);
        if !user_buffer_valid(slot, a0, frame_bytes, false, &readable) {
            fr.set_ret(ERR);
            return f;
        }
        // One bounded row fits on the 16 KiB kernel stack. The complete frame is
        // copied before the single GPU transfer/flush makes it visible.
        let mut row = [0u32; crate::virtio_gpu::USER_WIDTH];
        for y in 0..crate::virtio_gpu::USER_HEIGHT {
            let offset = (y * crate::virtio_gpu::USER_ROW_BYTES) as u64;
            let Some(address) = a0.checked_add(offset) else {
                fr.set_ret(ERR);
                return f;
            };
            let row_bytes = unsafe {
                core::slice::from_raw_parts_mut(
                    row.as_mut_ptr().cast::<u8>(),
                    crate::virtio_gpu::USER_ROW_BYTES,
                )
            };
            if !copy_from_user(slot, address, row_bytes, &readable)
                || locked(|| crate::virtio_gpu::write_logical_row(y, &row)).is_err()
            {
                fr.set_ret(ERR);
                return f;
            }
        }
        let presented = locked(crate::virtio_gpu::present_logical_frame);
        if matches!(presented, Err(crate::virtio_gpu::GpuError::CommandTimeout)) {
            if recover_gpu_after_timeout() {
                kprintln!(
                    "virtio-gpu: command timeout recovery PASS; ambiguous frame not replayed"
                );
            } else {
                kprintln!("virtio-gpu: command timeout recovery FAILED; display unavailable");
            }
        }
        fr.set_ret(if presented.is_ok() { frame_bytes } else { ERR });
        return f;
    }

    if n == SYS_NET_CONFIG {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        if !process_has_network_right(slot, RIGHT_READ) {
            kprintln!(
                "security: denied network configuration read for pid={:#x}",
                process_id(slot)
            );
            fr.set_ret(ERR);
            return f;
        }
        let Some(configuration) = crate::virtio_net::configuration() else {
            fr.set_ret(ERR);
            return f;
        };
        let bytes = unsafe {
            core::slice::from_raw_parts(
                (&configuration as *const nebula_core::net::DhcpConfiguration).cast::<u8>(),
                core::mem::size_of::<nebula_core::net::DhcpConfiguration>(),
            )
        };
        let writable = writable_user_ranges(slot);
        fr.set_ret(if copy_to_user(slot, a0, bytes, &writable) {
            bytes.len() as u64
        } else {
            ERR
        });
        return f;
    }

    if n == SYS_NET_CONFIG_UPDATE {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        if !process_has_network_right(slot, RIGHT_WRITE) {
            kprintln!(
                "security: denied network configuration update for pid={:#x}",
                process_id(slot)
            );
            fr.set_ret(ERR);
            return f;
        }
        let readable = readable_user_ranges(slot);
        let mut configuration = match crate::virtio_net::configuration() {
            Some(value) => value,
            None => {
                fr.set_ret(ERR);
                return f;
            }
        };
        let config_size = core::mem::size_of::<nebula_core::net::DhcpConfiguration>();
        let copied = {
            let bytes = unsafe {
                core::slice::from_raw_parts_mut(
                    (&mut configuration as *mut nebula_core::net::DhcpConfiguration).cast::<u8>(),
                    config_size,
                )
            };
            copy_from_user(slot, a0, bytes, &readable)
        };
        if !copied || crate::virtio_net::update_configuration(configuration).is_err() {
            fr.set_ret(ERR);
        } else {
            fr.set_ret(config_size as u64);
        }
        return f;
    }

    if n == SYS_FILE_OPEN {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let Ok(flags) = u32::try_from(a1) else {
            fr.set_ret(ERR);
            return f;
        };
        let Some(required_rights) = file_open_required_rights(flags) else {
            fr.set_ret(ERR);
            return f;
        };
        if (required_rights & 1 != 0 && !process_has_block_right(slot, RIGHT_READ))
            || (required_rights & 2 != 0 && !process_has_block_right(slot, RIGHT_WRITE))
        {
            fr.set_ret(ERR);
            return f;
        }
        let mut path_bytes = [0u8; nebula_core::fs::vfs::MAX_PATH];
        let Some(path_len) = copy_user_path(slot, a0, &mut path_bytes) else {
            fr.set_ret(ERR);
            return f;
        };
        let Ok(path) = core::str::from_utf8(&path_bytes[..path_len]) else {
            fr.set_ret(ERR);
            return f;
        };
        let opened = with_nebula_vfs(|filesystem| filesystem.open(slot, path, flags));
        let Some(Ok(fd)) = opened else {
            fr.set_ret(ERR);
            return f;
        };
        if grant_file_capability(slot, fd, a1 as u32) {
            fr.set_ret(fd as u64);
        } else {
            let _ = with_nebula_vfs(|filesystem| filesystem.close(slot, fd));
            fr.set_ret(ERR);
        }
        return f;
    }
    if n == SYS_FILE_READ || n == SYS_FILE_WRITE {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let Ok(fd) = usize::try_from(a0) else {
            fr.set_ret(ERR);
            return f;
        };
        let required = if n == SYS_FILE_READ {
            RIGHT_READ
        } else {
            RIGHT_WRITE
        };
        if !process_has_file_right(slot, fd, required) {
            fr.set_ret(ERR);
            return f;
        }
        let readable = readable_user_ranges(slot);
        let mut request = UserFileIo {
            buffer: 0,
            length: 0,
        };
        let request_bytes = unsafe {
            core::slice::from_raw_parts_mut(
                (&mut request as *mut UserFileIo).cast::<u8>(),
                core::mem::size_of::<UserFileIo>(),
            )
        };
        if !copy_from_user(slot, a1, request_bytes, &readable)
            || request.length > nebula_core::fs::MAX_FILE_BYTES as u64
        {
            fr.set_ret(ERR);
            return f;
        }
        let length = request.length as usize;
        if n == SYS_FILE_READ {
            let writable = writable_user_ranges(slot);
            if !user_buffer_valid(slot, request.buffer, request.length, true, &writable) {
                fr.set_ret(ERR);
                return f;
            }
            let mut buffer = [0u8; nebula_core::fs::MAX_FILE_BYTES];
            let result =
                with_nebula_vfs(|filesystem| filesystem.read(slot, fd, &mut buffer[..length]));
            match result {
                Some(Ok(0)) => fr.set_ret(0),
                Some(Ok(count))
                    if copy_to_user(slot, request.buffer, &buffer[..count], &writable) =>
                {
                    fr.set_ret(count as u64);
                }
                _ => fr.set_ret(ERR),
            }
        } else {
            let mut buffer = [0u8; nebula_core::fs::MAX_FILE_BYTES];
            if !copy_from_user(slot, request.buffer, &mut buffer[..length], &readable) {
                fr.set_ret(ERR);
                return f;
            }
            let result =
                with_nebula_vfs(|filesystem| filesystem.write(slot, fd, &buffer[..length]));
            fr.set_ret(match result {
                Some(Ok(count)) => count as u64,
                _ => ERR,
            });
        }
        return f;
    }
    if n == SYS_FILE_SEEK {
        if !from_user || a1 > u32::MAX as u64 {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let Ok(fd) = usize::try_from(a0) else {
            fr.set_ret(ERR);
            return f;
        };
        if !process_has_file_right(slot, fd, RIGHT_CONTROL) {
            fr.set_ret(ERR);
            return f;
        }
        let result = with_nebula_vfs(|filesystem| filesystem.seek(slot, fd, a1 as u32));
        fr.set_ret(match result {
            Some(Ok(offset)) => offset as u64,
            _ => ERR,
        });
        return f;
    }
    if n == SYS_FILE_CLOSE {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let Ok(fd) = usize::try_from(a0) else {
            fr.set_ret(ERR);
            return f;
        };
        if !process_has_file_right(slot, fd, RIGHT_CONTROL) {
            fr.set_ret(ERR);
            return f;
        }
        let result = with_nebula_vfs(|filesystem| filesystem.close(slot, fd));
        // VFS close releases the descriptor before syncing; revoke even if the sync reports I/O failure.
        revoke_file_capability(slot, fd);
        fr.set_ret(match result {
            Some(Ok(())) => 0,
            _ => ERR,
        });
        return f;
    }
    if n == SYS_FILE_READ_DIR {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let Ok(fd) = usize::try_from(a0) else {
            fr.set_ret(ERR);
            return f;
        };
        if !process_has_file_right(slot, fd, RIGHT_READ) {
            fr.set_ret(ERR);
            return f;
        }
        let writable = writable_user_ranges(slot);
        if !user_buffer_valid(
            slot,
            a1,
            core::mem::size_of::<UserDirectoryEntry>() as u64,
            true,
            &writable,
        ) {
            fr.set_ret(ERR);
            return f;
        }
        let result = with_nebula_vfs(|filesystem| filesystem.read_dir(slot, fd));
        match result {
            Some(Ok(Some(entry))) => {
                let value = UserDirectoryEntry {
                    name: entry.name,
                    name_len: entry.name_len,
                    reserved: [0; 3],
                    size: entry.node.size,
                };
                let bytes = unsafe {
                    core::slice::from_raw_parts(
                        (&value as *const UserDirectoryEntry).cast::<u8>(),
                        core::mem::size_of::<UserDirectoryEntry>(),
                    )
                };
                fr.set_ret(if copy_to_user(slot, a1, bytes, &writable) {
                    1
                } else {
                    ERR
                });
            }
            Some(Ok(None)) => fr.set_ret(0),
            _ => fr.set_ret(ERR),
        }
        return f;
    }
    if n == SYS_CAP_ENUM {
        if !from_user || a0 > nebula_core::handles::MAX_HANDLES as u64 {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let pid = process_id(slot);
        let next = locked(|| handle_table().owned_from(pid, a0 as usize));
        let Some((handle_slot, entry)) = next else {
            fr.set_ret(0);
            return f;
        };
        let object_type = match entry.object_type {
            ObjectType::Channel => 1,
            ObjectType::Event => 2,
            ObjectType::File => 3,
            ObjectType::Device => 4,
            ObjectType::Process => 5,
        };
        let info = UserCapabilityInfo {
            handle: entry.handle,
            rights: u32::from(entry.rights),
            object_type,
        };
        let bytes = unsafe {
            core::slice::from_raw_parts(
                (&info as *const UserCapabilityInfo).cast::<u8>(),
                core::mem::size_of::<UserCapabilityInfo>(),
            )
        };
        fr.set_ret(
            if copy_to_user(slot, a1, bytes, &writable_user_ranges(slot)) {
                (handle_slot + 1) as u64
            } else {
                ERR
            },
        );
        return f;
    }
    if n == SYS_CAP_DUPLICATE {
        if !from_user || a1 == 0 || a1 > u16::MAX as u64 {
            fr.set_ret(ERR);
            return f;
        }
        let owner = process_id(sched().current);
        let duplicated =
            locked(|| handle_table().duplicate(owner, a0, a1 as nebula_core::handles::Rights));
        fr.set_ret(duplicated.unwrap_or(ERR));
        return f;
    }
    if n == SYS_CAP_DEVICE_CLASS {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let owner = process_id(sched().current);
        let class = locked(|| {
            let entry = handle_table().lookup(owner, a0).ok()?;
            if entry.object_type != ObjectType::Device {
                return None;
            }
            match entry.object_id {
                BLOCK_DEVICE_OBJECT_ID => Some(DEVICE_CLASS_BLOCK),
                NETWORK_DEVICE_OBJECT_ID => Some(DEVICE_CLASS_NETWORK),
                INPUT_DEVICE_OBJECT_ID => Some(DEVICE_CLASS_INPUT),
                GPU_DEVICE_OBJECT_ID => Some(DEVICE_CLASS_GPU),
                _ => None,
            }
        });
        fr.set_ret(class.unwrap_or(ERR));
        return f;
    }
    if n == SYS_CAP_INFO {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let pid = process_id(slot);
        let entry = locked(|| handle_table().lookup(pid, a0));
        let Ok(entry) = entry else {
            fr.set_ret(ERR);
            return f;
        };
        let object_type = match entry.object_type {
            ObjectType::Channel => 1,
            ObjectType::Event => 2,
            ObjectType::File => 3,
            ObjectType::Device => 4,
            ObjectType::Process => 5,
        };
        let info = UserCapabilityInfo {
            handle: entry.handle,
            rights: u32::from(entry.rights),
            object_type,
        };
        let bytes = unsafe {
            core::slice::from_raw_parts(
                (&info as *const UserCapabilityInfo).cast::<u8>(),
                core::mem::size_of::<UserCapabilityInfo>(),
            )
        };
        fr.set_ret(
            if copy_to_user(slot, a1, bytes, &writable_user_ranges(slot)) {
                0
            } else {
                ERR
            },
        );
        return f;
    }
    if n == SYS_CAP_CLOSE {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let pid = process_id(slot);
        let entry = locked(|| handle_table().lookup(pid, a0));
        let Ok(entry) = entry else {
            fr.set_ret(ERR);
            return f;
        };
        if entry.object_type == ObjectType::File {
            // File object IDs encode the owning scheduler slot and local VFS descriptor.
            // Closing the capability must also release the descriptor, not strand it.
            let local = entry.object_id.checked_sub(1).map(|value| value as usize);
            let Some(local) = local else {
                fr.set_ret(ERR);
                return f;
            };
            let owner_slot = local / nebula_core::fs::vfs::MAX_OPEN;
            let fd = nebula_core::fs::vfs::FIRST_FD + local % nebula_core::fs::vfs::MAX_OPEN;
            if owner_slot != slot {
                fr.set_ret(ERR);
                return f;
            }
            let closed = with_nebula_vfs(|filesystem| filesystem.close(slot, fd));
            revoke_file_capability(slot, fd);
            fr.set_ret(if matches!(closed, Some(Ok(()))) {
                0
            } else {
                ERR
            });
        } else {
            let revoked = locked(|| handle_table().revoke(pid, a0));
            fr.set_ret(if revoked.is_ok() { 0 } else { ERR });
        }
        return f;
    }
    if n == SYS_CAP_TRANSFER {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let readable = readable_user_ranges(slot);
        let mut request = UserCapabilityTransfer {
            target_pid: 0,
            rights: 0,
            reserved: 0,
        };
        let request_bytes = unsafe {
            core::slice::from_raw_parts_mut(
                (&mut request as *mut UserCapabilityTransfer).cast::<u8>(),
                core::mem::size_of::<UserCapabilityTransfer>(),
            )
        };
        if !copy_from_user(slot, a1, request_bytes, &readable)
            || request.target_pid == 0
            || request.rights == 0
            || request.rights > u16::MAX as u32
            || request.reserved != 0
        {
            fr.set_ret(ERR);
            return f;
        }
        let sender_pid = process_id(slot);
        let permitted_target = locked(|| unsafe {
            (1..MAX_THREADS).any(|target| {
                PROCESS_IDS[target] == request.target_pid
                    && (PARENT_IDS[target] == sender_pid || PARENT_IDS[slot] == request.target_pid)
                    && matches!(
                        sched().threads[target].state,
                        ThreadState::Ready
                            | ThreadState::Running
                            | ThreadState::Sleeping(_)
                            | ThreadState::Blocked
                    )
            })
        });
        if !permitted_target {
            fr.set_ret(ERR);
            return f;
        }
        let transferred = locked(|| {
            handle_table().transfer(
                sender_pid,
                request.target_pid,
                a0,
                request.rights as nebula_core::handles::Rights,
            )
        });
        fr.set_ret(transferred.unwrap_or(ERR));
        return f;
    }

    if n == SYS_SEND {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let allowed = readable_user_ranges(slot);
        let size = core::mem::size_of::<UserIpcMessage>();
        let mut message = UserIpcMessage {
            len: 0,
            bytes: [0; nebula_core::ipc::MESSAGE_CAPACITY],
        };
        // SAFETY: message is a valid, writable kernel object for the duration of the copy.
        let message_bytes = unsafe {
            core::slice::from_raw_parts_mut(
                (&mut message as *mut UserIpcMessage).cast::<u8>(),
                size,
            )
        };
        if !copy_from_user(slot, a1, message_bytes, &allowed) {
            fr.set_ret(ERR);
            return f;
        }
        if message.len == 0 || message.len as usize > message.bytes.len() {
            fr.set_ret(ERR);
        } else if send_message(slot, a0, &message.bytes[..message.len as usize]) {
            fr.set_ret(message.len as u64);
        } else {
            fr.set_ret(ERR);
        }
        return f;
    }
    if n == SYS_RECV {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let writable = writable_user_ranges(slot);
        let size = core::mem::size_of::<UserIpcMessage>();
        if !user_buffer_valid(slot, a0, size as u64, true, &writable) {
            fr.set_ret(ERR);
            return f;
        }
        let block_if_empty = true;
        match receive_message_or_block(slot, f, block_if_empty) {
            Ok(Some(message)) => {
                let mut user_message = UserIpcMessage {
                    len: message.len as u32,
                    bytes: [0; nebula_core::ipc::MESSAGE_CAPACITY],
                };
                user_message.bytes[..message.len as usize].copy_from_slice(message.payload());
                // SAFETY: user_message is a valid kernel object for the duration of the copy.
                let message_bytes = unsafe {
                    core::slice::from_raw_parts(
                        (&user_message as *const UserIpcMessage).cast::<u8>(),
                        size,
                    )
                };
                fr.set_ret(if copy_to_user(slot, a0, message_bytes, &writable) {
                    message.len as u64
                } else {
                    ERR
                });
            }
            Ok(None) if block_if_empty => return reschedule(f),
            Ok(None) => fr.set_ret(0),
            Err(()) => fr.set_ret(ERR),
        }
        return f;
    }

    if n == SYS_RECV_NONBLOCK {
        if !from_user {
            fr.set_ret(ERR);
            return f;
        }
        let slot = sched().current;
        let writable = writable_user_ranges(slot);
        let size = core::mem::size_of::<UserIpcMessage>();
        if !user_buffer_valid(slot, a0, size as u64, true, &writable) {
            fr.set_ret(ERR);
            return f;
        }
        let block_if_empty = false;
        match receive_message_or_block(slot, f, block_if_empty) {
            Ok(Some(message)) => {
                let mut user_message = UserIpcMessage {
                    len: message.len as u32,
                    bytes: [0; nebula_core::ipc::MESSAGE_CAPACITY],
                };
                user_message.bytes[..message.len as usize].copy_from_slice(message.payload());
                // SAFETY: user_message is a valid kernel object for the duration of the copy.
                let message_bytes = unsafe {
                    core::slice::from_raw_parts(
                        (&user_message as *const UserIpcMessage).cast::<u8>(),
                        size,
                    )
                };
                fr.set_ret(if copy_to_user(slot, a0, message_bytes, &writable) {
                    message.len as u64
                } else {
                    ERR
                });
            }
            Ok(None) if block_if_empty => return reschedule(f),
            Ok(None) => fr.set_ret(0),
            Err(()) => fr.set_ret(ERR),
        }
        return f;
    }

    let s = sched();
    match n {
        SYS_YIELD => reschedule(f),
        SYS_SLEEP => {
            s.sleep_current(a0);
            reschedule(f)
        }
        SYS_SLEEP_REPORT => {
            let slot = s.current;
            // Capture the deadline origin and arm sleep under the same IRQ-masked trap.
            unsafe {
                SLEEP_REPORT_START[slot] = s.now;
                SLEEP_REPORT_PENDING[slot] = true;
            }
            s.sleep_current(a0);
            reschedule(f)
        }
        SYS_EXIT => {
            if from_user {
                USER_DATA_MAPPED[s.current].store(false, SeqCst);
                locked(|| defer_release_user_image_locked(s.current));
                let process_id = unsafe { PROCESS_IDS[s.current] };
                kprintln!(
                    "process: user pid {:#x} exit({})",
                    process_id,
                    a0 & 0xffff_ffff
                );
                OUTCOME[s.current].store(EXITED | (a0 & 0xffff_ffff), SeqCst);
                close_vfs_owner(s.current);
                locked(|| unsafe {
                    revoke_ipc_channel_locked(s.current);
                    handle_table().revoke_all(PROCESS_IDS[s.current]);
                    IPC_WAITERS[s.current].clear();
                    CHILD_WAITERS[s.current].clear();
                    WAIT_CHILD_PID[s.current] = 0;
                    WAIT_SYSCALL_FRAMES[s.current] = core::ptr::null_mut();
                });
                s.exit_current_zombie();
            } else {
                s.exit_current();
            }
            reschedule(f)
        }
        SYS_TICKS => {
            fr.set_ret(s.now);
            f
        }
        SYS_WRITE => {
            let allowed = readable_user_ranges(s.current);
            let mut buffer = [0u8; uaccess::MAX_WRITE as usize];
            let length = usize::try_from(a1).unwrap_or(usize::MAX);
            if from_user
                && length <= buffer.len()
                && copy_from_user(s.current, a0, &mut buffer[..length], &allowed)
            {
                for b in &buffer[..length] {
                    if *b == b'\n' {
                        virt::uart_put(b'\r');
                    }
                    virt::uart_put(if *b == b'\n' || (0x20..0x7f).contains(b) {
                        *b
                    } else {
                        b'?'
                    });
                }
                fr.set_ret(a1);
            } else {
                fr.set_ret(ERR);
            }
            f
        }
        _ => {
            fr.set_ret(ERR);
            f
        }
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    kprintln!("NEBULA PANIC: {info}");
    poweroff()
}
