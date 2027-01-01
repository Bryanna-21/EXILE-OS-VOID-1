/* EL0 test programs. Position-independent; only touch their argument, their own stack and
 * the syscall ABI (x8 = number, x0/x1 = args, svc #0). */
.section .user.text, "ax"
.macro SYS n
    mov     x8, #\n
    svc     #0
.endm
.global u_hello
u_hello:
    sub     sp, sp, #16
    mov     x9, #0x1234
    str     x9, [sp]
    adr     x0, msg
    mov     x1, #(msg_end - msg)
    SYS     5
    ldr     x10, [sp]
    mov     x0, #42
    cmp     x10, x9
    b.eq    1f
    mov     x0, #1
1:  SYS     3
    b       .
.global u_spawn_wait
u_spawn_wait:
    adr     x0, u_child
    mov     x1, #41
    SYS     6
    cbz     x0, 2f
    mov     x19, x0
1:  mov     x0, x19
    SYS     7
    cbz     x0, 1b
    lsr     x9, x0, #32
    cmp     x9, #1
    b.ne    2f
    mov     w10, #42
    cmp     w0, w10
    b.ne    2f
    mov     x0, #0
    SYS     3
    b       .
2:  mov     x0, #1
    SYS     3
    b       .
u_child:
    add     x0, x0, #1
    SYS     3
    b       .

.global u_ipc_parent
u_ipc_parent:
    sub     sp, sp, #80
    SYS     10
    mov     x20, x0
    adr     x0, u_ipc_child
    mov     x1, x20
    SYS     6
    cbz     x0, 8f
    mov     x19, x0
    mov     x20, #0
1:  mov     w9, #2
    str     w9, [sp]
    strb    w20, [sp, #4]
    mov     w9, #0x5a
    strb    w9, [sp, #5]
    mov     x0, x19
    mov     x1, sp
    SYS     8
    cmp     x0, #2
    b.ne    8f
2:  mov     x0, sp
    SYS     9
    cbz     x0, 2b
    cmp     x0, #2
    b.ne    8f
    ldrb    w9, [sp, #4]
    add     w10, w20, #1
    cmp     w9, w10
    b.ne    8f
    ldrb    w9, [sp, #5]
    cmp     w9, #0xa5
    b.ne    8f
    add     x20, x20, #1
    cmp     x20, #16
    b.lo    1b
3:  mov     x0, x19
    SYS     7
    cbz     x0, 3b
    lsr     x9, x0, #32
    cmp     x9, #1
    b.ne    8f
    cbnz    w0, 8f
    mov     x0, #0
    SYS     3
    b       .
8:  mov     x0, #1
    SYS     3
    b       .
u_ipc_child:
    mov     x19, x0
    sub     sp, sp, #80
    mov     x20, #0
4:  mov     x0, sp
    SYS     9
    cbz     x0, 4b
    cmp     x0, #2
    b.ne    8f
    ldrb    w9, [sp, #4]
    cmp     w9, w20
    b.ne    8f
    ldrb    w9, [sp, #5]
    cmp     w9, #0x5a
    b.ne    8f
    mov     w9, #2
    str     w9, [sp]
    add     w9, w20, #1
    strb    w9, [sp, #4]
    mov     w9, #0xa5
    strb    w9, [sp, #5]
    mov     x0, x19
    mov     x1, sp
    SYS     8
    cmp     x0, #2
    b.ne    8f
    add     x20, x20, #1
    cmp     x20, #16
    b.lo    4b
    mov     x0, #0
    SYS     3
    b       .
8:  mov     x0, #1
    SYS     3
    b       .
.global u_mmap_parent
u_mmap_parent:
    SYS     11
    mov     x19, x0
    mov     x9, #-1
    cmp     x19, x9
    b.eq    8f
    mov     w9, #90
    strb    w9, [x19]
    SYS     10
    mov     x20, x0
    adr     x0, u_mmap_child
    mov     x1, x20
    SYS     6
    cbz     x0, 8f
    mov     x21, x0
1:  mov     x0, x21
    SYS     7
    cbz     x0, 1b
    lsr     x9, x0, #32
    cmp     x9, #2
    b.ne    8f
    cmp     w0, #3
    b.ne    8f
    ldrb    w9, [x19]
    cmp     w9, #90
    b.ne    8f
    SYS     12
    cbnz    x0, 8f
    mov     x0, #0
    SYS     3
    b       .
u_mmap_child:
    SYS     11
    mov     x19, x0
    mov     x9, #-1
    cmp     x19, x9
    b.eq    8f
    ldrb    w9, [x19]
    cbnz    w9, 8f
    mov     w9, #51
    strb    w9, [x19]
    SYS     12
    cbnz    x0, 8f
    ldrb    w9, [x19]
    mov     x0, #1
    SYS     3
    b       .
8:  mov     x0, #1
    SYS     3
    b       .

.global u_read_kernel
u_read_kernel:          // x0 = kernel address
    ldr     x1, [x0]
    mov     x0, #99
    SYS     3
    b       .
.global u_write_text
u_write_text:
    adr     x0, u_write_text
    str     wzr, [x0]
    mov     x0, #99
    SYS     3
    b       .
.global u_peek_peer
u_peek_peer:            // x0 = another process's stack page
    ldr     x1, [x0]
    mov     x0, #99
    SYS     3
    b       .
.global u_exec_stack
u_exec_stack:
    sub     sp, sp, #16
    ldr     w9, =0xd65f03c0
    str     w9, [sp]
    mov     x10, sp
    br      x10
.ltorg
.global u_privileged
u_privileged:
    msr     daifset, #2
    mov     x0, #99
    SYS     3
    b       .
.global u_bad_ptr
u_bad_ptr:              // x0 = kernel address
    mov     x1, #16
    SYS     5
    cmn     x0, #1
    mov     x0, #1
    b.eq    1f
    mov     x0, #2
1:  SYS     3
    b       .
.global u_spin
u_spin:                 // busy loop with no syscalls until preemption has moved time on
    SYS     4
    mov     x20, x0
1:  mov     x21, #0x10000
2:  subs    x21, x21, #1
    b.ne    2b
    SYS     4
    sub     x0, x0, x20
    cmp     x0, #5
    b.lo    1b
    mov     x0, #7
    SYS     3
    b       .
msg:
    .ascii  "  hello from user mode\n"
msg_end:
.balign 4
