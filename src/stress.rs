//! Integrated deterministic stress qualification for bounded kernel resources.
//!
//! These are host-side state-machine tests. They exercise real kernel primitives without
//! claiming that hosted tests replace the separate ARM/QEMU or physical-board gates.

use crate::frame::PAGE;
use crate::frame_pool::{FrameLease, FrameLeaseStore, FramePool};
use crate::handles::{HandleTable, ObjectType, RIGHT_READ, RIGHT_TRANSFER};
use crate::ipc::{Message, QUEUE_CAPACITY, Queue};
use crate::process::{ProcessState, ProcessTable};

#[test]
fn process_memory_ipc_and_capability_churn_returns_to_baseline() {
    const CYCLES: usize = 4096;
    const BASE: u64 = 0x1000;
    const FRAME_COUNT: usize = 64;

    let mut processes = ProcessTable::new();
    let parent = processes.reserve(0, 0).unwrap();
    processes
        .transition(parent, ProcessState::Runnable)
        .unwrap();
    processes.transition(parent, ProcessState::Running).unwrap();

    let mut bitmap = [0u64; 1];
    let mut leases = FrameLeaseStore::new();
    let mut frames = FramePool::new(
        &mut bitmap,
        &mut leases,
        BASE,
        FRAME_COUNT,
        &[(BASE, FRAME_COUNT as u64 * PAGE)],
    )
    .unwrap();
    let mut queue = Queue::new();
    let mut handles = HandleTable::new();

    for cycle in 0..CYCLES {
        let child = processes.reserve(parent, (cycle % 7 + 1) as u16).unwrap();
        processes.transition(child, ProcessState::Runnable).unwrap();
        processes.transition(child, ProcessState::Running).unwrap();

        // Allocate, share, and release a real managed-frame lease. The physical page
        // must remain unavailable until both owners release their independent leases.
        let lease: FrameLease = frames.alloc_owned(child).expect("frame available");
        let peer = frames.clone_lease(child, parent, lease).unwrap();
        assert!(frames.validate_lease(child, lease));
        assert!(frames.validate_lease(parent, peer));
        assert_eq!(frames.lease_count(lease.address), 2);
        frames.release_lease(child, lease).unwrap();
        assert_eq!(frames.free_frames(), FRAME_COUNT - 1);
        assert!(frames.validate_lease(parent, peer));
        frames.release_lease(parent, peer).unwrap();
        assert_eq!(frames.free_frames(), FRAME_COUNT);

        // Exercise bounded IPC wraparound and full-queue rejection on every cycle.
        for item in 0..QUEUE_CAPACITY {
            let payload = [cycle as u8, item as u8, (cycle >> 8) as u8];
            queue
                .enqueue(Message::new(child, &payload).unwrap())
                .unwrap();
        }
        assert!(queue.is_full());
        assert!(
            queue
                .enqueue(Message::new(child, &[0xff]).unwrap())
                .is_err()
        );
        for item in 0..QUEUE_CAPACITY {
            let message = queue.dequeue().expect("queued message");
            assert_eq!(message.sender, child);
            assert_eq!(
                message.payload(),
                &[cycle as u8, item as u8, (cycle >> 8) as u8]
            );
        }
        assert!(queue.is_empty());

        // Revoke each generation-tagged capability and prove that the stale value
        // cannot authorize a later process using the same table slot.
        let handle = handles
            .insert(
                child,
                cycle as u32,
                ObjectType::Channel,
                RIGHT_READ | RIGHT_TRANSFER,
            )
            .unwrap();
        assert!(handles.authorize(child, handle, RIGHT_READ).is_ok());
        assert_eq!(handles.revoke_all(child), 1);
        assert!(handles.authorize(child, handle, RIGHT_READ).is_err());

        processes
            .transition(child, ProcessState::Exited(cycle as i32))
            .unwrap();
        assert_eq!(processes.wait_child(parent, child), Ok(Some(cycle as i32)));
        assert_eq!(processes.reap(parent, child), Ok(cycle as i32));
        assert_eq!(
            processes.get(child).unwrap_err(),
            crate::process::ProcessError::StalePid
        );
        assert_eq!(processes.active(), 1);
        assert_eq!(handles.count_owner(child), 0);
    }

    assert_eq!(frames.free_frames(), FRAME_COUNT);
    assert!(queue.is_empty());
    assert_eq!(processes.active(), 1);
    assert_eq!(handles.count_owner(parent), 0);
}
