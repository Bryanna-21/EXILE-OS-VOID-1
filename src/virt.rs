//! QEMU `virt` platform devices shared by both architectures: PL011 UART and GICv2.
use core::fmt;
use core::sync::atomic::{AtomicUsize, Ordering};

pub const UART: usize = 0x0900_0000;
pub const RAM_BASE: u64 = 0x4000_0000;
pub const MMIO_APERTURE_END: u64 = RAM_BASE;

/// The current early identity map marks [0, RAM_BASE) as Device memory.
/// Reject a DTB resource unless its complete range is inside that mapped aperture.
pub fn mmio_range_is_mapped(base: u64, size: u64) -> bool {
    size != 0
        && base < MMIO_APERTURE_END
        && base
            .checked_add(size)
            .is_some_and(|end| end <= MMIO_APERTURE_END)
}
pub const TIMER_PPI: u32 = 30;
static UART_BASE: AtomicUsize = AtomicUsize::new(UART);

fn mmio_r(a: usize) -> u32 {
    // SAFETY: callers pass registers inside the Device-mapped MMIO window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}
fn mmio_w(a: usize, v: u32) {
    // SAFETY: callers pass registers inside the Device-mapped MMIO window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

pub fn uart_configure(base: u64) -> Result<(), &'static str> {
    if base > usize::MAX as u64 || !base.is_multiple_of(4) {
        return Err("PL011 address is not representable or aligned");
    }
    UART_BASE.store(base as usize, Ordering::Relaxed);
    uart_init();
    Ok(())
}

pub fn uart_base() -> u64 {
    UART_BASE.load(Ordering::Relaxed) as u64
}

pub fn uart_init() {
    let base = UART_BASE.load(Ordering::Relaxed);
    mmio_w(base + 0x30, 0);
    mmio_w(base + 0x44, 0x7ff);
    mmio_w(base + 0x24, 13);
    mmio_w(base + 0x28, 1);
    mmio_w(base + 0x2c, 0x70);
    mmio_w(base + 0x30, 0x301);
}

pub fn uart_put(b: u8) {
    let base = UART_BASE.load(Ordering::Relaxed);
    for _ in 0..200_000 {
        if mmio_r(base + 0x18) & (1 << 5) == 0 {
            mmio_w(base, b as u32);
            return;
        }
    }
}

pub struct Uart;
impl fmt::Write for Uart {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if b == b'\n' {
                uart_put(b'\r');
            }
            uart_put(b);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct Gic {
    dist: usize,
    cpu: usize,
}

impl Gic {
    pub fn init(dist: u64, cpu: u64) -> Result<Gic, &'static str> {
        if dist > usize::MAX as u64
            || cpu > usize::MAX as u64
            || !dist.is_multiple_of(4)
            || !cpu.is_multiple_of(4)
        {
            return Err("GIC address is not representable or aligned");
        }
        let g = Gic {
            dist: dist as usize,
            cpu: cpu as usize,
        };
        mmio_w(g.dist, 0);
        mmio_w(g.dist + 0x100, 1 << TIMER_PPI); // ISENABLER0
        let w = g.dist + 0x400 + (TIMER_PPI as usize / 4) * 4;
        let sh = (TIMER_PPI % 4) * 8;
        mmio_w(w, (mmio_r(w) & !(0xff << sh)) | (0x80 << sh));
        mmio_w(g.dist, 1);
        mmio_w(g.cpu + 0x04, 0xff);
        mmio_w(g.cpu, 1);
        Ok(g)
    }
    pub fn ack(&self) -> u32 {
        mmio_r(self.cpu + 0x0c) & 0x3ff
    }
    pub fn eoi(&self, id: u32) {
        mmio_w(self.cpu + 0x10, id);
    }

    fn interrupt_limit(&self) -> u32 {
        ((mmio_r(self.dist + 0x004) & 0x1f) + 1) * 32
    }

    /// Enable a shared peripheral interrupt routed to boot CPU 0.
    pub fn enable_irq(&self, id: u32) -> Result<(), &'static str> {
        if id < 32 || id >= 1020 || id >= self.interrupt_limit() {
            return Err("GICv2 shared interrupt ID is outside the implemented range");
        }
        // SAFETY: distributor register addresses are within the FDT-discovered GIC window.
        unsafe {
            core::ptr::write_volatile((self.dist + 0x400 + id as usize) as *mut u8, 0x80);
            core::ptr::write_volatile((self.dist + 0x800 + id as usize) as *mut u8, 1);
        }
        mmio_w(
            self.dist + 0x100 + ((id as usize / 32) * 4),
            1u32 << (id % 32),
        );
        Ok(())
    }

    /// Disable a shared peripheral interrupt.
    pub fn disable_irq(&self, id: u32) -> Result<(), &'static str> {
        if id < 32 || id >= 1020 || id >= self.interrupt_limit() {
            return Err("GICv2 shared interrupt ID is outside the implemented range");
        }
        mmio_w(
            self.dist + 0x180 + ((id as usize / 32) * 4),
            1u32 << (id % 32),
        );
        Ok(())
    }
}
