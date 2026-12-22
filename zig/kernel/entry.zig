const builtin = @import("builtin");

/// Temporary bring-up entry point. Platform initialization and serial output
/// are deliberately not claimed until the boot protocol and UART are wired.
export fn _start() noreturn {
    while (true) {
        if (comptime builtin.cpu.arch == .aarch64) {
            asm volatile ("wfe");
        } else if (comptime builtin.cpu.arch == .x86_64) {
            asm volatile ("hlt");
        } else {
            @trap();
        }
    }
}
