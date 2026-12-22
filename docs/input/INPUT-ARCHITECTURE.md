# U6 — Input architecture

The unified event model represents touch contact down/move/up, key down/up, pointer movement and pointer buttons. Events carry a device ID and monotonic timestamp supplied by the event producer. A bounded FIFO preserves submission order and rejects zero device IDs and queue overflow.

The input service accepts registered device IDs, rejects events from unknown devices, and routes queued events to the currently focused window. This is a software event substrate; no physical input discovery, interrupt delivery or device polling is present.
