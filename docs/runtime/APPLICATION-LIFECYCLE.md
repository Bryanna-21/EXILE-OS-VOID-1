# U8 — Application Lifecycle

The Zig lifecycle manager provides fixed-capacity metadata states: registered, launch_requested, running, stopping, stopped and crashed. A launch backend must return a real process handle; a stop backend must act on that handle. Backend failures move the entry to crashed.

The repository has a kernel-backed supervisor adapter for a bounded boot qualification: it launches child copies of the validated embedded init ELF, performs parent/child IPC handshakes and waits/reaps the workers. That path does not attach a generic launch/stop backend to the application lifecycle manager and does not launch arbitrary packaged applications.

Therefore the only verified behavior of this app-lifecycle module remains registration, state validation and explicit refusal to launch when execution support is absent. There is no generic application process enumeration, signal/kill API, crash dump or production restart supervision.
