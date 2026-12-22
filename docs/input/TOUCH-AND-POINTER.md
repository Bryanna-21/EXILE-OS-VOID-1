# U6 — Touch, keyboard and pointer

Touch coordinates support rational scale and integer offset transforms, with denominator/sign checks and screen-bound validation. Events retain contact IDs for multi-touch representation. Keyboard state tracks 256 key codes. Pointer movement and button events share the same tagged event queue.

The event producer must provide coordinates and timestamps; no touchscreen, keyboard or pointer driver is included. The kernel currently has no input-device handles or event-delivery syscall. Tests use explicit synthetic event fixtures and do not represent hardware validation.
