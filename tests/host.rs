use nebula_core::fdt::{self, FdtError, GicKind, PsciConduit};
use nebula_core::frame::{FrameAlloc, FrameError, PAGE};
use nebula_core::pt::{self, Kind};
use nebula_core::sched::{IDLE, Scheduler, State};

const A: &[u8] = include_bytes!("virt-gicv2.dtb");
const B: &[u8] = include_bytes!("virt-gicv2-1g-4cpu.dtb");
const C: &[u8] = include_bytes!("virt-gicv3.dtb");

#[test]
fn fdt_real_qemu_gicv2_128m() {
    let i = fdt::parse(A).unwrap();
    assert_eq!(
        (i.mem_base, i.mem_size, i.cpus),
        (0x4000_0000, 128 << 20, 1)
    );
    assert_eq!(
        i.gic,
        GicKind::V2 {
            dist: 0x0800_0000,
            cpu: 0x0801_0000
        }
    );
    assert_ne!(i.psci, PsciConduit::Absent);
    assert_eq!(i.uart_base, Some(0x0900_0000));
    assert!(
        i.mmio_regions
            .iter()
            .flatten()
            .any(|r| r.base == 0x0800_0000)
    );
    assert!(
        i.mmio_regions
            .iter()
            .flatten()
            .any(|r| r.base == 0x0801_0000)
    );
    assert!(
        i.mmio_regions
            .iter()
            .flatten()
            .any(|r| r.base == 0x0900_0000)
    );
}

#[test]
fn fdt_real_qemu_1g_4cpu() {
    let i = fdt::parse(B).unwrap();
    assert_eq!((i.mem_size, i.cpus), (1 << 30, 4));
    assert_eq!(i.cpu_id_count, 4);
    assert_eq!(
        i.cpu_hardware_ids[..4],
        [Some(0), Some(1), Some(2), Some(3)]
    );
    assert_eq!(i.uart_base, Some(0x0900_0000));
}

#[test]
fn fdt_gicv3_is_detected_not_misused() {
    assert_eq!(fdt::parse(C).unwrap().gic, GicKind::V3Unsupported);
}

#[test]
fn fdt_rejects_garbage_and_every_truncation() {
    assert_eq!(fdt::parse(&[]), Err(FdtError::TooSmall));
    let mut bad = A.to_vec();
    bad[0] ^= 1;
    assert_eq!(fdt::parse(&bad), Err(FdtError::BadMagic));
    for n in 0..A.len() {
        // Must never panic; anything shorter than totalsize must be an error.
        assert!(fdt::parse(&A[..n]).is_err(), "truncation at {n} accepted");
    }
}

#[test]
fn fdt_fuzz_bitflips_never_panic() {
    let mut x = 0x1234_5678_9abc_def0u64;
    for _ in 0..20000 {
        let mut d = A.to_vec();
        for _ in 0..4 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let i = (x as usize) % d.len();
            d[i] ^= 1 << ((x >> 40) & 7);
        }
        let _ = fdt::parse(&d);
    }
}

#[test]
fn frames_alloc_free_reuse_and_double_free() {
    let mut bits = [0u64; 4];
    let mut f = FrameAlloc::new(&mut bits, 0x4000_0000, 100).unwrap();
    assert_eq!(f.free_frames(), 100);
    let a = f.alloc().unwrap();
    let b = f.alloc_contig(4).unwrap();
    assert_eq!(a, 0x4000_0000);
    assert_eq!(b, 0x4000_0000 + PAGE);
    assert_eq!(f.free_frames(), 95);
    f.free_contig(b, 4).unwrap();
    assert_eq!(f.free_contig(b, 4), Err(FrameError::DoubleFree));
    assert_eq!(f.free_contig(a + 1, 1), Err(FrameError::Unaligned));
    assert_eq!(f.free_contig(0x3000_0000, 1), Err(FrameError::OutOfRange));
    assert_eq!(f.free_frames(), 99);
}

#[test]
fn frames_exhaustion_and_padding_bits_never_handed_out() {
    let mut bits = [0u64; 2];
    let mut f = FrameAlloc::new(&mut bits, 0x8000_0000, 70).unwrap();
    let mut got = vec![];
    while let Some(p) = f.alloc() {
        got.push(p);
    }
    assert_eq!(got.len(), 70);
    assert!(got.iter().all(|&p| p < 0x8000_0000 + 70 * PAGE));
    assert_eq!(f.alloc_contig(1), None);
    assert!(FrameAlloc::new(&mut bits[..1], 0, 70).is_err());
}

#[test]
fn frames_contiguous_respects_fragmentation() {
    let mut bits = [0u64; 1];
    let mut f = FrameAlloc::new(&mut bits, 0, 8).unwrap();
    let p: Vec<_> = (0..8).map(|_| f.alloc().unwrap()).collect();
    for i in [1usize, 3, 5] {
        f.free_contig(p[i], 1).unwrap();
    }
    assert_eq!(f.alloc_contig(2), None); // 3 free frames, none adjacent
    f.free_contig(p[2], 1).unwrap();
    assert_eq!(f.alloc_contig(3), Some(p[1]));
}

#[test]
fn frames_reserve_marks_range() {
    let mut bits = [0u64; 1];
    let mut f = FrameAlloc::new(&mut bits, 0x1000, 16).unwrap();
    f.reserve(0x2000, 0x2000);
    assert_eq!(f.free_frames(), 14);
    f.reserve(0x2000, 0x2000); // idempotent
    assert_eq!(f.free_frames(), 14);
    assert_eq!(f.alloc(), Some(0x1000));
    assert_eq!(f.alloc(), Some(0x4000));
}

#[test]
fn frames_reserve_clips_ranges_and_rejects_overflow() {
    let mut bits = [0u64; 1];
    let mut f = FrameAlloc::new(&mut bits, 0x1000, 16).unwrap();
    f.reserve(0, 0x3000); // clips to the allocator's first two pages
    assert_eq!(f.free_frames(), 14);
    f.reserve(u64::MAX - 2, 8); // overflowing range is ignored
    f.reserve(0x1000, u64::MAX); // overflowing length is ignored
    assert_eq!(f.free_frames(), 14);
}

#[test]
fn pt_never_write_and_execute() {
    for k in [Kind::Text, Kind::Rodata, Kind::Data, Kind::Device] {
        assert!(!pt::is_wx(pt::page_desc(0x4008_0000, k)), "{k:?}");
        assert!(!pt::is_wx(pt::block_desc(0x4000_0000, k)), "{k:?}");
        assert_ne!(pt::attrs(k) & pt::UXN, 0);
    }
    assert_eq!(pt::attrs(Kind::Text) & pt::PXN, 0); // text executes
    assert_ne!(pt::attrs(Kind::Data) & pt::PXN, 0);
    assert_eq!(
        pt::page_desc(0x4008_1234, Kind::Data) & pt::ADDR_MASK,
        0x4008_1000
    );
    assert_eq!(pt::table_desc(0x4010_0000) & 3, 3);
}

fn mk(s: &mut Scheduler, sp: usize, p: u8) -> usize {
    s.spawn(sp, p).unwrap()
}

#[test]
fn sched_round_robin_same_priority() {
    let mut s = Scheduler::new();
    let (a, b, c) = (mk(&mut s, 0xa, 5), mk(&mut s, 0xb, 5), mk(&mut s, 0xc, 5));
    let mut order = vec![];
    let mut sp = 0usize;
    for _ in 0..6 {
        sp = s.switch(sp);
        order.push(s.current);
    }
    assert_eq!(order, [a, b, c, a, b, c]);
}

#[test]
fn sched_priority_wins_and_idle_fallback() {
    let mut s = Scheduler::new();
    let lo = mk(&mut s, 1, 2);
    let hi = mk(&mut s, 2, 9);
    s.switch(0);
    assert_eq!(s.current, hi);
    s.switch(0);
    assert_eq!(s.current, hi); // lower priority starves while hi runnable
    s.exit_current();
    s.switch(0);
    assert_eq!(s.current, lo);
    s.exit_current();
    s.switch(0);
    assert_eq!(s.current, IDLE);
}

#[test]
fn sched_sleep_wakes_at_deadline_not_before() {
    let mut s = Scheduler::new();
    let t = mk(&mut s, 7, 5);
    s.switch(0);
    assert_eq!(s.current, t);
    s.sleep_current(3);
    s.switch(0);
    assert_eq!(s.current, IDLE);
    for expect_idle in [true, true, false] {
        s.advance_time();
        s.switch(0);
        assert_eq!(s.current == IDLE, expect_idle, "now={}", s.now);
    }
    assert_eq!(s.threads[t].state, State::Running);
}

#[test]
fn sched_saves_and_restores_sp_and_reuses_dead_slots() {
    let mut s = Scheduler::new();
    let a = mk(&mut s, 0x100, 5);
    let b = mk(&mut s, 0x200, 5);
    assert_eq!(s.switch(0x999), 0x100); // idle's sp saved, a resumes
    assert_eq!(s.switch(0x111), 0x200); // a's new sp saved
    assert_eq!(s.threads[a].sp, 0x111);
    s.exit_current();
    assert_eq!(s.switch(0x222), 0x111);
    let c = mk(&mut s, 0x300, 5);
    assert_eq!(c, b, "dead slot reused");
    for _ in 0..16 {
        let _ = s.spawn(1, 1);
    }
    assert!(s.spawn(1, 1).is_none());
}

#[test]
fn user_pages_are_el0_only_where_intended() {
    for k in [Kind::Text, Kind::Rodata, Kind::Data, Kind::Device] {
        assert_eq!(pt::attrs(k) & pt::AP_EL0, 0, "{k:?} must be kernel-only");
        assert_eq!(
            nebula_core::pt32::policy(k).0 & 0b010,
            0,
            "{k:?} must be kernel-only (v7)"
        );
    }
    for kind in [Kind::UserText, Kind::UserRodata, Kind::UserData] {
        assert_ne!(pt::attrs(kind) & pt::AP_EL0, 0);
        assert!(!pt::is_wx(pt::page_desc(0, kind)));
    }
    assert_ne!(pt::attrs(Kind::UserText) & pt::PXN, 0);
    assert_ne!(pt::attrs(Kind::UserRodata) & pt::UXN, 0);
    assert!(nebula_core::pt32::policy(Kind::UserRodata).1);
}

#[test]
fn armv7_descriptors_match_architecture_bits() {
    use nebula_core::pt32::{section, small_page, table};
    assert_eq!(small_page(0x4000_1000, Kind::Data), 0x4000_1000 | 0x45f);
    assert_eq!(small_page(0x4000_1000, Kind::Text), 0x4000_1000 | 0x65e);
    assert_eq!(section(0x4010_0000, Kind::Data), 0x4010_0000 | 0x1_141f);
    assert_eq!(table(0x4002_0400), 0x4002_0401);
    for k in [
        Kind::Text,
        Kind::Rodata,
        Kind::Data,
        Kind::Device,
        Kind::UserText,
        Kind::UserData,
    ] {
        let (ap, xn, _) = nebula_core::pt32::policy(k);
        assert!(ap & 0b100 != 0 || xn, "{k:?} is writable and executable");
    }
}

#[test]
fn uaccess_rejects_out_of_range_overflow_and_oversize() {
    use nebula_core::uaccess::{MAX_WRITE, range_ok};
    let a = [(0x1000u64, 0x2000u64), (0x8000, 0x9000)];
    assert!(range_ok(0x1000, 16, &a));
    assert!(range_ok(0x1ff0, 16, &a));
    assert!(!range_ok(0x1ff1, 16, &a));
    assert!(!range_ok(0x0fff, 2, &a));
    assert!(!range_ok(0x3000, 1, &a));
    assert!(!range_ok(0x1000, 0, &a));
    assert!(!range_ok(0x1000, MAX_WRITE + 1, &a));
    assert!(!range_ok(u64::MAX - 3, 16, &a));
}

#[test]
fn boot_contracts_accept_only_documented_exception_levels() {
    use nebula_core::boot::{Architecture, BootHandoff, ExceptionLevel};
    let a64 = BootHandoff {
        architecture: Architecture::Aarch64,
        entry_level: ExceptionLevel::El2,
        dtb_address: 0x4000_8000,
        dtb_size: 4096,
    };
    assert_eq!(a64.validate_level(), Ok(()));
    let a32 = BootHandoff {
        architecture: Architecture::Armv7A,
        entry_level: ExceptionLevel::Hyp,
        dtb_address: 0x4000_8000,
        dtb_size: 4096,
    };
    assert_eq!(a32.validate_level(), Ok(()));
    let bad = BootHandoff {
        entry_level: ExceptionLevel::User,
        ..a64
    };
    assert!(bad.validate_level().is_err());
}

#[test]
fn boot_dtb_pointer_checks_alignment_range_size_and_image_overlap() {
    use nebula_core::boot::{AddressRange, Architecture, BootError, BootHandoff, ExceptionLevel};
    let handoff = BootHandoff {
        architecture: Architecture::Aarch64,
        entry_level: ExceptionLevel::El1,
        dtb_address: 0x4000_8000,
        dtb_size: 4096,
    };
    let ram = AddressRange::from_base_size(0x4000_0000, 0x1000_0000).unwrap();
    let image = AddressRange::from_base_size(0x4008_0000, 0x20_0000).unwrap();
    assert!(handoff.validate_dtb(ram, image).is_ok());
    assert_eq!(
        BootHandoff {
            dtb_address: 0x4000_8004,
            ..handoff
        }
        .validate_dtb(ram, image),
        Err(BootError::MisalignedDtb)
    );
    assert_eq!(
        BootHandoff {
            dtb_address: 0x4fff_f000,
            dtb_size: 8192,
            ..handoff
        }
        .validate_dtb(ram, image),
        Err(BootError::DtbOutsideRam)
    );
    assert_eq!(
        BootHandoff {
            dtb_size: 0,
            ..handoff
        }
        .validate_dtb(ram, image),
        Err(BootError::DtbTooLarge)
    );
    assert_eq!(
        BootHandoff {
            dtb_address: 0x4008_1000,
            ..handoff
        }
        .validate_dtb(ram, image),
        Err(BootError::DtbOverlapsImage)
    );
    assert_eq!(
        BootHandoff {
            dtb_address: u64::MAX - 7,
            ..handoff
        }
        .validate_dtb(ram, image),
        Err(BootError::AddressOverflow)
    );
}

#[test]
fn memory_handoff_keeps_reserved_regions_out_of_usable_ram() {
    use nebula_core::boot::{AddressRange, MemoryHandoff, RegionKind};
    let mut map = MemoryHandoff::new();
    map.push(0x4000_0000, 0x1000_0000, RegionKind::UsableRam)
        .unwrap();
    map.push(0x4100_0000, 0x1000, RegionKind::ReservedRam)
        .unwrap();
    let reserved = AddressRange::from_base_size(0x4100_0000, 0x1000).unwrap();
    let safe_ram = AddressRange::from_base_size(0x4000_0000, 0x1000).unwrap();
    let ram = AddressRange::from_base_size(0x4000_0000, 0x1000_0000).unwrap();
    assert!(!map.is_usable(reserved));
    assert!(map.is_usable(safe_ram));
    assert!(!map.is_usable(ram));
    assert!(map.push(u64::MAX - 3, 8, RegionKind::Mmio).is_err());
}

#[test]
fn percpu_topology_keeps_secondary_cpus_offline() {
    use nebula_core::boot::{PerCpu, SMP_ENABLED};
    let boot = PerCpu::boot(0);
    let secondary = PerCpu::secondary(1, 1);
    assert!(boot.online && boot.boot_cpu);
    assert!(!secondary.online && !secondary.boot_cpu);
    assert!(!SMP_ENABLED);
}

#[test]
fn fdt_rejects_overlapping_blocks_and_unsupported_versions() {
    let mut overlap = A.to_vec();
    let structure = u32::from_be_bytes(overlap[8..12].try_into().unwrap());
    overlap[12..16].copy_from_slice(&structure.to_be_bytes());
    assert_eq!(fdt::parse(&overlap), Err(FdtError::OverlappingBlocks));

    let mut version = A.to_vec();
    version[20..24].copy_from_slice(&15u32.to_be_bytes());
    assert_eq!(fdt::parse(&version), Err(FdtError::BadVersion));
}

#[test]
fn fdt_rejects_unaligned_reservation_map_and_bad_property_string_offset() {
    let mut reserve = A.to_vec();
    reserve[16..20].copy_from_slice(&41u32.to_be_bytes());
    assert_eq!(fdt::parse(&reserve), Err(FdtError::BadHeader));

    let mut property = A.to_vec();
    let struct_off = u32::from_be_bytes(property[8..12].try_into().unwrap()) as usize;
    let struct_size = u32::from_be_bytes(property[36..40].try_into().unwrap()) as usize;
    let mut pos = struct_off;
    let end = struct_off + struct_size;
    let mut changed = false;
    while pos + 4 <= end {
        let token = u32::from_be_bytes(property[pos..pos + 4].try_into().unwrap());
        pos += 4;
        match token {
            1 => {
                let tail = &property[pos..end];
                let n = tail.iter().position(|b| *b == 0).unwrap();
                pos = (pos + n + 4) & !3;
            }
            2 | 4 => {}
            3 => {
                if pos + 8 > end {
                    break;
                }
                property[pos + 4..pos + 8].copy_from_slice(&u32::MAX.to_be_bytes());
                changed = true;
                break;
            }
            9 => break,
            _ => break,
        }
    }
    assert!(changed);
    assert_eq!(fdt::parse(&property), Err(FdtError::BadPropertyName));
}

#[test]
fn cpu_topology_records_secondaries_without_online_transition() {
    use nebula_core::boot::{BootError, CpuTopology};
    let mut topology = CpuTopology::new(0);
    assert_eq!(topology.add_secondary(1), Ok(1));
    assert_eq!(topology.add_secondary(2), Ok(2));
    assert_eq!(topology.add_secondary(1), Err(BootError::InvalidCpuId));
    assert_eq!(topology.len(), 3);
    assert!(topology.iter().skip(1).all(|cpu| !cpu.online));
}

fn push_be32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn push_fdt_node(out: &mut Vec<u8>, name: &str) {
    push_be32(out, 1);
    out.extend_from_slice(name.as_bytes());
    out.push(0);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn push_fdt_prop(out: &mut Vec<u8>, nameoff: u32, value: &[u8]) {
    push_be32(out, 3);
    push_be32(out, value.len() as u32);
    push_be32(out, nameoff);
    out.extend_from_slice(value);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn push_cells(out: &mut Vec<u8>, cells: &[u32]) {
    for cell in cells {
        push_be32(out, *cell);
    }
}

fn synthetic_memory_fdt() -> Vec<u8> {
    let strings = b"#address-cells\0#size-cells\0reg\0";
    let address_off = 0u32;
    let size_off = 15u32;
    let reg_off = 27u32;
    let mut structure = Vec::new();
    push_fdt_node(&mut structure, "");
    let mut value = Vec::new();
    push_cells(&mut value, &[2]);
    push_fdt_prop(&mut structure, address_off, &value);
    value.clear();
    push_cells(&mut value, &[2]);
    push_fdt_prop(&mut structure, size_off, &value);

    push_fdt_node(&mut structure, "memory@40000000");
    value.clear();
    push_cells(
        &mut value,
        &[
            0,
            0x4000_0000,
            0,
            0x1000_0000,
            0,
            0x5000_0000,
            0,
            0x0800_0000,
        ],
    );
    push_fdt_prop(&mut structure, reg_off, &value);
    push_be32(&mut structure, 2);

    push_fdt_node(&mut structure, "reserved-memory");
    value.clear();
    push_cells(&mut value, &[2]);
    push_fdt_prop(&mut structure, address_off, &value);
    value.clear();
    push_cells(&mut value, &[2]);
    push_fdt_prop(&mut structure, size_off, &value);
    push_fdt_node(&mut structure, "reserved@40001000");
    value.clear();
    push_cells(&mut value, &[0, 0x4000_1000, 0, 0x2000]);
    push_fdt_prop(&mut structure, reg_off, &value);
    push_be32(&mut structure, 2);
    push_be32(&mut structure, 2);

    push_fdt_node(&mut structure, "cpus");
    value.clear();
    push_cells(&mut value, &[1]);
    push_fdt_prop(&mut structure, address_off, &value);
    value.clear();
    push_cells(&mut value, &[0]);
    push_fdt_prop(&mut structure, size_off, &value);
    push_fdt_node(&mut structure, "cpu@0");
    value.clear();
    push_cells(&mut value, &[0]);
    push_fdt_prop(&mut structure, reg_off, &value);
    push_be32(&mut structure, 2);
    push_fdt_node(&mut structure, "cpu@1");
    value.clear();
    push_cells(&mut value, &[1]);
    push_fdt_prop(&mut structure, reg_off, &value);
    push_be32(&mut structure, 2);
    push_be32(&mut structure, 2);
    push_be32(&mut structure, 2);
    push_be32(&mut structure, 9);

    let reserve_offset = 40u32;
    let structure_offset = 72u32;
    let strings_offset = structure_offset + structure.len() as u32;
    let total = strings_offset + strings.len() as u32;
    let mut blob = vec![0u8; 40];
    blob[0..4].copy_from_slice(&0xd00d_feed_u32.to_be_bytes());
    blob[4..8].copy_from_slice(&total.to_be_bytes());
    blob[8..12].copy_from_slice(&structure_offset.to_be_bytes());
    blob[12..16].copy_from_slice(&strings_offset.to_be_bytes());
    blob[16..20].copy_from_slice(&reserve_offset.to_be_bytes());
    blob[20..24].copy_from_slice(&17u32.to_be_bytes());
    blob[24..28].copy_from_slice(&16u32.to_be_bytes());
    blob[28..32].copy_from_slice(&0u32.to_be_bytes());
    blob[32..36].copy_from_slice(&(strings.len() as u32).to_be_bytes());
    blob[36..40].copy_from_slice(&(structure.len() as u32).to_be_bytes());
    push_cells(&mut blob, &[0, 0x4000_3000, 0, 0x1000, 0, 0, 0, 0]);
    blob.extend_from_slice(&structure);
    blob.extend_from_slice(strings);
    blob
}

#[test]
fn fdt_discovers_multiple_ram_banks_reserved_memory_and_cpu_ids() {
    let blob = synthetic_memory_fdt();
    let info = fdt::parse(&blob).unwrap();
    assert_eq!(info.memory_count, 2);
    assert_eq!(
        info.memory_banks[0],
        Some(fdt::MemoryRegion {
            base: 0x4000_0000,
            size: 0x1000_0000
        })
    );
    assert_eq!(
        info.memory_banks[1],
        Some(fdt::MemoryRegion {
            base: 0x5000_0000,
            size: 0x0800_0000
        })
    );
    assert_eq!(info.reserved_count, 2);
    assert_eq!(
        info.reserved_regions[0],
        Some(fdt::MemoryRegion {
            base: 0x4000_3000,
            size: 0x1000
        })
    );
    assert_eq!(
        info.reserved_regions[1],
        Some(fdt::MemoryRegion {
            base: 0x4000_1000,
            size: 0x2000
        })
    );
    assert_eq!(
        info.reserved_regions[0],
        Some(fdt::MemoryRegion {
            base: 0x4000_1000,
            size: 0x2000
        })
    );
    assert_eq!(info.cpu_hardware_ids[..2], [Some(0), Some(1)]);
}

#[test]
fn fdt_rejects_invalid_structure_tokens_and_unbalanced_nesting() {
    let mut token = A.to_vec();
    let structure = u32::from_be_bytes(token[8..12].try_into().unwrap()) as usize;
    token[structure..structure + 4].copy_from_slice(&0xfeed_beefu32.to_be_bytes());
    assert_eq!(fdt::parse(&token), Err(FdtError::BadToken));

    let mut nesting = A.to_vec();
    let structure = u32::from_be_bytes(nesting[8..12].try_into().unwrap()) as usize;
    nesting[structure..structure + 4].copy_from_slice(&2u32.to_be_bytes());
    assert_eq!(fdt::parse(&nesting), Err(FdtError::BadNesting));
}
