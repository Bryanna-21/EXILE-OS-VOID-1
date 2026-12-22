# U5 — Window management

Windows reference caller-owned surfaces and store position, dimensions, visibility and focus. The manager supports creation, close, move, resize within backing-surface bounds, focus selection and software composition. Newer slots are composed later and therefore appear above earlier slots. Composition clips at display edges.

There is no compositor process, event loop, damage tracking, alpha blending, surface sharing or kernel-backed buffer ownership. Those require process, IPC and memory-sharing facilities absent from the current kernel ABI.
