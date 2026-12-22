# U9 — System Application Service Foundations

| Application | Implemented foundation | Not yet available |
|---|---|---|
| Launcher | Catalog/list/find over registered app manifests | No process launch backend, icons or graphical home screen |
| Settings | Bounded key/value settings store and persistence callback contract | No attached durable storage backend or live hardware controls |
| File manager | Path canonicalization and list/read backend contract | No kernel file syscalls, real block device, mounted user VFS or write/move/delete |
| Terminal | Bounded parser for help/apps/settings/files/network/system commands | No shell process, command execution, pipelines or terminal UI |
| System monitor | Snapshot fields are optional and provider-driven | No kernel process/memory/service metrics provider |
| Network manager | Facade over the Zig interface registry/configuration | No socket, physical interface, DHCP or Wi-Fi driver |

These modules are application-facing service logic and host-test fixtures, not independently executable GUI applications. They do not claim to use a live compositor/input device or a process supervisor. U5/U6 have software composition/input foundations, but the kernel still lacks the display handoff, device events, IPC and shared surfaces needed for live system UI.
