# U6 — Input architecture

The unified event model represents touch contact down/move/up, key down/up, pointer movement and pointer buttons. Events carry a device ID and monotonic timestamp supplied by the event producer. A bounded FIFO preserves submission order and rejects zero device IDs and queue overflow.

The kernel discovers VirtIO input devices from the boot device tree and polls bounded kernel-owned event queues. The Zig input service accepts registered device IDs, rejects events from unknown devices, and routes queued events to the currently focused window. Physical-device discovery beyond the supported VirtIO-MMIO transport and interrupt-driven input delivery are not claimed.


## Runtime device recovery

Each discovered input device has an independent recovery slot. Queue completion
and DMA-authorization faults are recorded per device; polling continues for the
other device during the same input read. The kernel performs a bounded reset
and queue rebuild for the faulted device only. DMA mappings are revoked only
after the shared VirtIO transport reset routine acknowledges status zero.
A device that cannot be reset or rebuilt is left unavailable while the other
input device remains usable. Events from before a reset are discarded: input
events are neither fabricated nor replayed.

This path is currently qualified by the ARM QEMU build/boot checks; deterministic
input-transport fault injection and physical keyboard/pointer qualification
remain separate follow-up work.
