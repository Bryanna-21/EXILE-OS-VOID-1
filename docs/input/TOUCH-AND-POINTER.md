# U6 — Touch, keyboard and pointer

The Zig input model represents touch contact down/move/up, key down/up, pointer movement and pointer buttons. Touch coordinates support rational scale and integer offset transforms with denominator/sign checks and screen-bound validation. Keyboard state tracks 256 key codes; pointer and key events share the bounded event queue.

## Kernel input path

The Rust kernel discovers supported VirtIO-MMIO input devices from the validated boot device tree and provisions separate bounded keyboard/pointer event queues in kernel-owned DMA memory. It validates used-ring completions and exposes events through capability-checked ABI v1 syscall 27. QEMU injects a KEY_A event through a private monitor socket; the Zig init and input service must report the explicit input PASS marker on AArch64 and ARMv7-A.

The K8 input-recovery continuation records queue faults per device, continues polling the other device, resets the affected transport before DMA revocation, and rebuilds only that device's queue with bounded retries. A failed device is quarantined independently. Deterministic input fault injection remains open.

## Remaining limitations

This is a bounded polling VirtIO input path, not a complete handset input stack. Interrupt-driven input, hotplug, multitouch calibration/gesture recognition, keyboard layout processing, pointer acceleration, physical touchscreen/keyboard/button drivers and broad input fuzzing remain unqualified. The software DMA domain is not an IOMMU.
