/* PL0 test programs (r7 = syscall number, r0/r1 = args, svc #0). */
.syntax unified
.arch armv7-a
.arm
.section .user.text, "ax"
.macro SYS n
    mov     r7, #\n
    svc     #0
.endm
msg:
    .ascii  "  hello from user mode\n"
.equ MSG_LEN, . - msg
.balign 4
.global u_hello
u_hello:
    sub     sp, sp, #16
    movw    r4, #0x1234
    str     r4, [sp]
    adr     r0, msg
    ldr     r1, =MSG_LEN
    SYS     5
    ldr     r5, [sp]
    mov     r0, #42
    cmp     r5, r4
    movne   r0, #1
    SYS     3
    b       .
.global u_spawn_wait
u_spawn_wait:
    adr     r0, u_child
    mov     r1, #41
    SYS     6
    cmp     r0, #0
    beq     2f
    mov     r4, r0
1:  mov     r0, r4
    SYS     7
    cmp     r0, #0
    bne     3f
    b       1b
3:  cmp     r1, #1
    bne     2f
    cmp     r0, #42
    bne     2f
    mov     r0, #0
    SYS     3
    b       .
2:  mov     r0, #1
    SYS     3
    b       .
u_child:
    add     r0, r0, #1
    SYS     3
    b       .

.global u_ipc_parent
u_ipc_parent:
    sub     sp, sp, #80
    SYS     10
    mov     r4, r0
    adr     r0, u_ipc_child
    mov     r1, r4
    SYS     6
    cmp     r0, #0
    beq     8f
    mov     r5, r0
    mov     r6, #0
1:  mov     r9, #2
    str     r9, [sp]
    strb    r6, [sp, #4]
    mov     r9, #0x5a
    strb    r9, [sp, #5]
    mov     r0, r5
    mov     r1, sp
    SYS     8
    cmp     r0, #2
    bne     8f
2:  mov     r0, sp
    SYS     9
    cmp     r0, #0
    beq     2b
    cmp     r0, #2
    bne     8f
    ldrb    r9, [sp, #4]
    add     r10, r6, #1
    cmp     r9, r10
    bne     8f
    ldrb    r9, [sp, #5]
    cmp     r9, #0xa5
    bne     8f
    add     r6, r6, #1
    cmp     r6, #16
    blo     1b
3:  mov     r0, r5
    SYS     7
    cmp     r0, #0
    bne     4f
    cmp     r1, #0
    beq     3b
4:  cmp     r1, #1
    bne     8f
    cmp     r0, #0
    bne     8f
    mov     r0, #0
    SYS     3
    b       .
u_ipc_child:
    mov     r4, r0
    sub     sp, sp, #80
    mov     r5, #0
5:  mov     r0, sp
    SYS     9
    cmp     r0, #0
    beq     5b
    cmp     r0, #2
    bne     8f
    ldrb    r9, [sp, #4]
    cmp     r9, r5
    bne     8f
    ldrb    r9, [sp, #5]
    cmp     r9, #0x5a
    bne     8f
    mov     r9, #2
    str     r9, [sp]
    add     r9, r5, #1
    strb    r9, [sp, #4]
    mov     r9, #0xa5
    strb    r9, [sp, #5]
    mov     r0, r4
    mov     r1, sp
    SYS     8
    cmp     r0, #2
    bne     8f
    add     r5, r5, #1
    cmp     r5, #16
    blo     5b
    mov     r0, #0
    SYS     3
    b       .
8:  mov     r0, #1
    SYS     3
    b       .
.global u_mmap_parent
u_mmap_parent:
    SYS     11
    mov     r5, r0
    mvn     r6, #0
    cmp     r5, r6
    beq     8f
    mov     r6, #90
    strb    r6, [r5]
    SYS     10
    mov     r4, r0
    adr     r0, u_mmap_child
    mov     r1, r4
    SYS     6
    cmp     r0, #0
    beq     8f
    mov     r8, r0
1:  mov     r0, r8
    SYS     7
    cmp     r0, #0
    bne     2f
    cmp     r1, #0
    beq     1b
2:  cmp     r1, #2
    bne     8f
    cmp     r0, #3
    bne     8f
    ldrb    r6, [r5]
    cmp     r6, #90
    bne     8f
    SYS     12
    cmp     r0, #0
    bne     8f
    mov     r0, #0
    SYS     3
    b       .
u_mmap_child:
    SYS     11
    mov     r5, r0
    mvn     r6, #0
    cmp     r5, r6
    beq     8f
    ldrb    r6, [r5]
    cmp     r6, #0
    bne     8f
    mov     r6, #51
    strb    r6, [r5]
    SYS     12
    cmp     r0, #0
    bne     8f
    ldrb    r6, [r5]
    mov     r0, #1
    SYS     3
    b       .
8:  mov     r0, #1
    SYS     3
    b       .

.global u_read_kernel
u_read_kernel:
    ldr     r1, [r0]
    mov     r0, #99
    SYS     3
    b       .
.global u_write_text
u_write_text:
    adr     r0, u_write_text
    mov     r1, #0
    str     r1, [r0]
    mov     r0, #99
    SYS     3
    b       .
.global u_peek_peer
u_peek_peer:
    ldr     r1, [r0]
    mov     r0, #99
    SYS     3
    b       .
.global u_exec_stack
u_exec_stack:
    sub     sp, sp, #16
    movw    r4, #0xff1e
    movt    r4, #0xe12f                 // bx lr
    str     r4, [sp]
    mov     r5, sp
    bx      r5
.global u_privileged
u_privileged:
    mrc     p15, 0, r0, c1, c0, 0
    mov     r0, #99
    SYS     3
    b       .
.global u_bad_ptr
u_bad_ptr:
    mov     r1, #16
    SYS     5
    cmn     r0, #1
    moveq   r0, #1
    movne   r0, #2
    SYS     3
    b       .
.global u_spin
u_spin:
    SYS     4
    mov     r4, r0
1:  mov     r5, #0x10000
2:  subs    r5, r5, #1
    bne     2b
    SYS     4
    sub     r0, r0, r4
    cmp     r0, #5
    blo     1b
    mov     r0, #7
    SYS     3
    b       .
.ltorg
