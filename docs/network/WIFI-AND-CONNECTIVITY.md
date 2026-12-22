# U7 — Wi-Fi and Connectivity

The Wi-Fi manager defines a driver-neutral callback contract for scanning, connecting and disconnecting. It validates SSID/passphrase lengths, bounds scan output to caller-provided storage and tracks unavailable/idle/scanning/associating/connected/disconnecting/failed states.

No wireless driver is included. No radio is enumerated, no credentials are persisted, and no authentication protocol is implemented by this module. A successful backend callback would only represent that backend's report; this repository currently provides no production backend.

The wired interface registry is similarly an abstraction. A real QEMU network driver requires kernel-side device discovery, MMIO/DMA ownership, interrupt delivery and safe packet-buffer transfer. See issue #9. No Wi-Fi or Internet-connectivity claim is made.
