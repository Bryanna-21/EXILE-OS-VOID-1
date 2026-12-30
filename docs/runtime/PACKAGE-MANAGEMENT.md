# K11 — Persistent Packages and DHCP Lease Resilience

## Signed package format

The installer accepts **NBLPKG2** only. Its 16-byte header contains the magic, format version, manifest length and executable length. The package then contains the parsed manifest, an ELF executable, a CRC32 trailer and a 64-byte Ed25519 signature. The signature covers the NEBULA-PACKAGE-V2 domain separator, complete header, manifest, executable and CRC trailer. CRC32 detects accidental corruption; it is not publisher authentication.

The bounded package parser validates lengths, manifest fields, executable class/machine and signature before the installer opens a storage transaction. The full signed envelope is persisted, not only the executable, so the publisher signature remains available for verification after reboot.

## Publisher trust provisioning

trust_store.zig stores a bounded publisher keyring in two alternating files. A trust bundle uses the NBLKEY1 version-1 format, a monotonically increasing bundle generation, up to 16 publisher public keys and an Ed25519 signature over the NEBULA-TRUST-BUNDLE-V1 domain separator and bundle body.

The bundle signature is checked against an immutable root public key supplied to PackageManager.init. The operating system contains no publisher or root private signing key. The release owner must provision the root public key in the release configuration and create publisher bundles offline. A bundle with an invalid root signature, duplicate publisher keys or a non-increasing generation is rejected before the inactive trust slot is modified. The dual-slot store chooses the newest valid signed generation on recovery.

The software volume does not provide a hardware monotonic counter. An attacker able to roll the volume back to an older still-valid signed trust bundle may therefore cause trust-policy rollback; anti-rollback hardware and independent release review remain release gates.

## Persistent package catalog

persistent_store.zig provides a fixed-capacity catalog of **six installed applications**. The cap is chosen to fit the current NebulaFS v1 limit of 32 file slots: each package uses two payload slots and two activation-index slots, while the catalog and optional trust store each use two alternating records. The design leaves a small number of volume slots for other system files.

Each application has two payload files and two CRC-protected activation-index files. An install or upgrade writes the inactive payload slot, closes it, then writes the alternate activation record. A new application is added to the separately dual-slotted catalog only after its per-application activation record is complete. On recovery, the catalog and package indexes select the newest generation whose payload length and CRC validate. An interrupted stage or torn newer record leaves the previous committed generation available.

PackageManager.install verifies the signed envelope before opening the catalog transaction. PackageManager.loadVerified checks the stored payload CRC, revalidates the Ed25519 signature and expected ELF machine, then compares the signed manifest's ID/version/executable with the recovered catalog metadata before returning the package to a launcher.

The QEMU service-test path creates or recovers a small package fixture on mounted filesystems. The NebulaFS and FAT32 persistence profiles require the package-store marker across reboot and architecture handoff.

### Storage limits and non-goals

- NebulaFS v1 currently caps an individual file at 2 KiB. NBLPKG2 envelopes larger than that cannot be stored on NebulaFS; larger application packages require the FAT32 backend. Failed writes do not replace the previous active package.
- The package catalog is bounded to six apps; uninstall, package garbage collection, user-facing store UI, background updates and multi-user ownership are not implemented.
- CRC-protected metadata is not cryptographic authentication. Launchers must use PackageManager.loadVerified; raw catalog reads are not authorization to execute a file.
- The root public key must be supplied by the release owner. The default QEMU image does not embed a production publisher trust root.

## DHCP lease lifecycle

The Rust kernel's initial DHCP configuration now retains the lease duration and DHCP server identifier in addition to address, prefix, gateway, DNS and NIC MAC. The network service runs a bounded lease state machine using the kernel's 100-Hz tick rate:

- T1 at one-half of the lease: unicast DHCPREQUEST renewal through the configured gateway.
- T2 at seven-eighths of the lease: broadcast DHCPREQUEST rebinding.
- Retries are rate-limited to one per ten seconds.
- DHCPACK is accepted only for the outstanding transaction and client MAC, with valid Ethernet/IPv4/UDP/BOOTP framing, IPv4 header checksum, lease duration and server identifier.
- A valid ACK updates the kernel's active network configuration through ABI syscall 38. The syscall requires the network WRITE capability and preserves the existing NIC MAC identity.
- DHCPNAK or lease expiry marks the lease unusable and pauses TCP processing/transmission rather than continuing with a stale address.

Host tests cover T1/T2/expiry transitions, retry bounds, renewal/rebinding packet construction, DHCPACK parsing and NAK rejection. QEMU boot tests require the resident lease manager to initialize on AArch64 and ARMv7-A. The default QEMU lease is long, so the current QEMU run does not wait for a real server T1/T2 exchange.

A full DHCPDISCOVER/OFFER/REQUEST/ACK reacquisition path after lease expiry, DHCP option-policy expansion, conflict detection and a deterministic QEMU lease-expiry fault profile remain open.

## Verification boundary

The K11 branch keeps the Rust kernel authoritative and performs package policy and DHCP lease management in Zig userspace. The kernel retains VFS, network-device and capability authority. These tests establish bounded software behavior and the documented QEMU profiles; they do not establish physical NIC/Wi-Fi support, a production-configured release root key, crash-journal semantics, or physical-media durability.
