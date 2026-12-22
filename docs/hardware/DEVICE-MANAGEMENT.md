# U4 — Device management

Device descriptors carry stable IDs, names, compatible strings, type, optional MMIO range and IRQ. The registry enforces unique IDs, valid non-empty identity, non-empty MMIO ranges and non-conflicting MMIO/IRQ claims. Enumeration copies the registered view into caller-provided storage.

Lifecycle transitions are checked: registered → initializing → ready → stopping → offline, with failure/offline recovery paths. Hardware service startup honors dependencies and waits for an associated device to be ready.

The registry is currently an in-process Zig service primitive. No actual FDT node discovery, interrupt binding, driver loading, process isolation or physical device initialization is implemented because the kernel does not expose those facilities.
