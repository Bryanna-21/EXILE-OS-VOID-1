# U9 — System Application Foundations and K9 Integration

| Application | Implemented foundation | K9 integration required |
|---|---|---|
| Launcher | Catalog/list/find over registered app manifests; K8 runtime service owns the built-in registry | Manifest-to-process launch backend, icons, persistent home/launcher surface and app crash recovery |
| Settings | Bounded key/value settings store and persistence callback contract | Attach durable storage backend and live hardware/service controls |
| File manager | Path canonicalization and list/read backend contract | Wire file operations to kernel syscalls; complete write/move/delete behavior and UI |
| Terminal | Bounded parser for help/apps/settings/files/network/system commands | Shell process, command execution, pipelines, terminal UI and permissions |
| System monitor | Snapshot fields are optional and provider-driven | Kernel process/memory/service metrics provider and live display |
| Network manager | Facade over the Zig interface registry/configuration; K8 network worker owns a network capability | User-facing sockets, DHCP renewal, DNS retry/cache policy and supported interface backends |

These modules are application-facing logic, not six independently executable GUI applications. K8 adds a resident system-UI scanout service and an input broker that routes validated keyboard events. It does not yet provide a complete window manager, focus model, app process launcher or package installer.

K9 connects each application to the kernel's process lifecycle, file/network services and capability policy. Userspace manifest permissions remain metadata/policy inputs; only kernel-owned capabilities enforce access to privileged operations. No application sandbox or package authenticity claim is valid until its enforcement and signature path are implemented and tested.
