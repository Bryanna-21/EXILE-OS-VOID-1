# U9 — System Application Service Foundations

| Application | Implemented foundation | Remaining integration |
|---|---|---|
| Launcher | Catalog/list/find over registered app manifests | Generic manifest-to-process launch backend, icons and graphical home screen |
| Settings | Bounded key/value settings store and persistence callback contract | Attached durable storage backend and live hardware controls |
| File manager | Path canonicalization and list/read backend contract | Wire the app backend to kernel file syscalls; complete write/move/delete UI |
| Terminal | Bounded parser for help/apps/settings/files/network/system commands | Shell process, command execution, pipelines and terminal UI |
| System monitor | Snapshot fields are optional and provider-driven | Kernel process/memory/service metrics provider |
| Network manager | Facade over the Zig interface registry/configuration | User-facing socket and physical-interface backend, DHCP renewal and Wi-Fi driver |

These modules are application-facing service logic and host-test fixtures, not independently executable GUI applications. The kernel now provides file syscalls, network packet I/O, GPU compositor presentation and input event delivery to the designated init process. The application modules are not yet wired into a persistent process-isolated desktop or complete window/input service.
