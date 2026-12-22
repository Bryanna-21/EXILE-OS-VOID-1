OUTPUT_FORMAT("elf32-littlearm")
OUTPUT_ARCH(arm)
ENTRY(_start)
PHDRS
{
    text PT_LOAD FLAGS(5);
    rodata PT_LOAD FLAGS(4);
    data PT_LOAD FLAGS(6);
}
SECTIONS
{
    . = 0x60000000;
    .text : ALIGN(4096) { *(.text .text.*) } :text
    .rodata : ALIGN(4096) { *(.rodata .rodata.*) } :rodata
    .data : ALIGN(4096) { *(.data .data.*) } :data
    .bss (NOLOAD) : ALIGN(4096) { *(.bss .bss.* COMMON) } :data
    /DISCARD/ : { *(.ARM.exidx*) *(.eh_frame*) *(.comment) *(.note*) }
}
