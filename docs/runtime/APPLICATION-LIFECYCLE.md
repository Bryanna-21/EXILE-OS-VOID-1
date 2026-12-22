# U8 — Application Lifecycle

The Zig lifecycle manager provides fixed-capacity metadata states: registered, launch_requested, running, stopping, stopped and crashed. A launch backend must return a real process handle; a stop backend must act on that handle. Backend failures move the entry to crashed.

The repository does not currently attach a production backend. Therefore the only verified behavior is registration, state validation and explicit refusal to launch when execution support is absent. There is no process enumeration, parent/child tracking, wait, signal, kill, crash dump or restart supervision over kernel processes yet.

The existing service manager remains an in-process service dependency state machine. Its `running` state means that its caller marked a service ready; it does not prove a separate process was launched.
