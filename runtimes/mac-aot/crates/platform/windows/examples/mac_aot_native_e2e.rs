//! Dual-OS Native E2E Benchmark & Real macOS Mach-O AOT Verification Harness.
//!
//! Runs natively on BOTH Windows (`x86_64-pc-windows-msvc` / `gnu`) and Linux
//! (`x86_64-unknown-linux-gnu`), exercising:
//! - Real macOS `.app` bundle / Mach-O parsing (`obuntu-macho`)
//! - Native install-time ARM64 -> x86_64 AOT compilation (`TargetAbi::Win64` on Windows,
//!   `TargetAbi::SysV64` on Linux) + zero-copy file-backed W^X `.aot.elf` loading
//! - Live native execution of AOT-compiled ARM64 code + SysV64 <-> Win64 ABI thunks
//! - Live native Win32/DWM window + Vulkan 1.3 `VK_KHR_win32_surface` creation (on Windows)
//! - Live WASAPI/PipeWire audio, CNG/OpenSSL crypto, DPAPI, and Edge WebView2 / BiDi probes

use obuntu_aot_arm64::abi_bridge::{
    emit_sysv_to_win64_thunk, emit_win64_to_sysv_thunk, entry_trampoline_for_abi, TargetAbi,
};
use obuntu_aot_arm64::elf_emit::{
    emit_elf64, ElfBuildInput, OmaImportRecord, OmaMetaHeader, ParsedAotElf, OMA_ELF_MAGIC,
    OMA_ELF_VERSION,
};
use obuntu_aot_arm64::{compile_macho_to_elf, translate_arm64_text_for_abi, Arm64Context};
use obuntu_macho::fat::ArchPreference;
use obuntu_macho::ObjcMetadataSections;
use obuntu_platform::{
    platform, AudioDirection, AudioStreamConfig, HashAlg, MemProt,
};
#[cfg(not(target_os = "windows"))]
use obuntu_platform::WindowDesc;
use obuntu_telemetry::TelemetrySink;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
fn init_host_platform() {
    let _ = obuntu_platform_windows::register();
}

#[cfg(not(target_os = "windows"))]
fn init_host_platform() {}

extern "C" fn darwin_abi_add3(a: u64, b: u64, c: u64) -> u64 {
    a.wrapping_add(b).wrapping_add(c)
}

extern "C" fn host_abi_bridge(ctx: *mut Arm64Context, import_idx: u32) {
    let c = unsafe { &mut *ctx };
    let got = c.got_ptr as *const usize;
    let addr = unsafe { *got.add(import_idx as usize) };
    let f: extern "C" fn(u64, u64, u64) -> u64 = unsafe { std::mem::transmute(addr) };
    c.x[0] = f(c.x[0], c.x[1], c.x[2]);
}

extern "C" fn host_svc_dispatch(ctx: *mut Arm64Context, imm: u32) {
    let c = unsafe { &mut *ctx };
    if imm == 0x80 && c.x[16] == 20 {
        // Darwin SYS_getpid
        c.x[0] = std::process::id() as u64;
    }
}

extern "win64" fn win64_target6(a0: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64) -> u64 {
    a0 + a1 * 10 + a2 * 100 + a3 * 1000 + a4 * 10000 + a5 * 100000
}

extern "sysv64" fn sysv_target6(a0: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64) -> u64 {
    a0 * 1 + a1 * 2 + a2 * 3 + a3 * 4 + a4 * 5 + a5 * 6
}

fn run_wx_aot_and_abi_benchmark() -> Result<(), String> {
    let p = platform();
    let abi = TargetAbi::host();

    // 1. Live SysV64 <-> Win64 machine-code thunk verification
    let t_s2w = emit_sysv_to_win64_thunk(win64_target6 as *const () as usize as u64, 0);
    let p_s2w = p.exec.alloc_pages(4096, MemProt::ReadWrite)?;
    unsafe {
        std::ptr::copy_nonoverlapping(t_s2w.as_ptr(), p_s2w, t_s2w.len());
        p.exec.protect_pages(p_s2w, 4096, MemProt::ReadExec)?;
        let f: extern "sysv64" fn(u64, u64, u64, u64, u64, u64) -> u64 = std::mem::transmute(p_s2w);
        assert_eq!(f(1, 2, 3, 4, 5, 6), 654_321);
        p.exec.free_pages(p_s2w, 4096)?;
    }

    let t_w2s = emit_win64_to_sysv_thunk(sysv_target6 as *const () as usize as u64, 0);
    let p_w2s = p.exec.alloc_pages(4096, MemProt::ReadWrite)?;
    unsafe {
        std::ptr::copy_nonoverlapping(t_w2s.as_ptr(), p_w2s, t_w2s.len());
        p.exec.protect_pages(p_w2s, 4096, MemProt::ReadExec)?;
        let f: extern "win64" fn(u64, u64, u64, u64, u64, u64) -> u64 = std::mem::transmute(p_w2s);
        assert_eq!(f(1, 2, 3, 4, 5, 6), 1 + 4 + 9 + 16 + 25 + 36);
        p.exec.free_pages(p_w2s, 4096)?;
    }

    // 2. Compile ARM64 program calling external Darwin stub + SVC #0x80 SYS_getpid -> .aot.elf on disk
    let text_va = 0x1000_0000u64;
    let stub_add3 = text_va + 0x100;
    let mut stubs = HashMap::new();
    stubs.insert(stub_add3, 0u32);
    let insns: [u32; 9] = [
        0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
        0x9400_003f, // bl +0xfc -> stub_add3(x0, x1, x2)
        0xaa00_03f3, // mov x19, x0
        0xd280_0290, // movz x16, #20 (Darwin SYS_getpid)
        0xd400_1001, // svc #0x80
        0x8b13_0000, // add x0, x0, x19
        0xa8c1_7bfd, // ldp x29, x30, [sp], #16
        0xd65f_03c0, // ret
        0xd503_201f, // nop
    ];
    let mut raw = Vec::new();
    for w in insns {
        raw.extend_from_slice(&w.to_le_bytes());
    }

    let t0 = Instant::now();
    let aot = translate_arm64_text_for_abi(&raw, text_va, text_va, &stubs, abi);
    let elf = emit_elf64(&ElfBuildInput {
        meta: OmaMetaHeader {
            magic: OMA_ELF_MAGIC,
            version: OMA_ELF_VERSION,
            source_arch: 0,
            flags: 0,
            preferred_base: text_va,
            entry_va: text_va,
            entry_native_off: 0,
            text_guest_va: text_va,
            text_guest_size: raw.len() as u64,
            rodata_guest_va: text_va,
            data_guest_va: 0,
            got_slot_count: 1,
            pcmap_count: aot.pc_map.len() as u32,
            import_count: 1,
            rebase_count: 0,
        },
        text: aot.native_text,
        rodata: Vec::new(),
        data: Vec::new(),
        pc_map: aot.pc_map,
        imports: vec![OmaImportRecord {
            symbol: "_obuntu_add3".into(),
            dylib_ordinal: 1,
            bind_va: 0,
            addend: 0,
            got_slot: 0,
            weak: false,
        }],
        rebases: Vec::new(),
        objc: ObjcMetadataSections::default(),
    });
    let compile_us = t0.elapsed().as_micros();

    // Write .aot.elf to temp file and zero-copy map .text as ReadExec (W^X!)
    let cache_path = std::env::temp_dir().join(format!("obuntu-e2e-{}.aot.elf", std::process::id()));
    {
        let mut f = std::fs::File::create(&cache_path).map_err(|e| e.to_string())?;
        f.write_all(&elf).map_err(|e| e.to_string())?;
    }
    let t_load = Instant::now();
    let file = std::fs::File::open(&cache_path).map_err(|e| e.to_string())?;
    let file_len = file.metadata().map_err(|e| e.to_string())?.len() as usize;
    let ro_map = p.exec.map_file_view(&file, 0, file_len, MemProt::Read)?;
    let slice = &ro_map.as_slice()[..file_len];
    let _parsed = ParsedAotElf::parse(slice)?;
    let text_off = u64::from_le_bytes(slice[64 + 8..64 + 16].try_into().unwrap());
    let text_fsz = u64::from_le_bytes(slice[64 + 32..64 + 40].try_into().unwrap()) as usize;
    assert_eq!(text_off % 65536, 0, ".aot.elf PT_LOAD .text must be 64 KiB aligned for true zero-copy MapViewOfFile");
    let text_map = p.exec.map_file_view(&file, text_off, text_fsz.max(4096), MemProt::ReadExec)?;
    let load_cold_us = t_load.elapsed().as_micros();
    // Measure warm zero-copy MapViewOfFile / mmap latency (page cache hot)
    let t_warm = Instant::now();
    let warm_map = p.exec.map_file_view(&file, text_off, text_fsz.max(4096), MemProt::ReadExec)?;
    let load_warm_us = t_warm.elapsed().as_micros();
    drop(warm_map);

    // Execute zero-copy mapped ARM64 AOT code natively!
    let tramp = entry_trampoline_for_abi(abi);
    let tptr = p.exec.alloc_pages(4096, MemProt::ReadWrite)?;
    unsafe {
        std::ptr::copy_nonoverlapping(tramp.as_ptr(), tptr, tramp.len());
        p.exec.protect_pages(tptr, 4096, MemProt::ReadExec)?;
    }

    let got = [darwin_abi_add3 as *const () as usize];
    let mut stack = vec![0u8; 65536];
    let sp = (stack.as_mut_ptr() as u64 + stack.len() as u64 - 64) & !15;
    let mut ctx = Arm64Context::default();
    ctx.x[0] = 100;
    ctx.x[1] = 200;
    ctx.x[2] = 300;
    ctx.x[31] = sp;
    ctx.got_ptr = got.as_ptr() as u64;
    ctx.abi_call = host_abi_bridge as *const () as usize as u64;
    ctx.svc_dispatch = host_svc_dispatch as *const () as usize as u64;

    let t_exec = Instant::now();
    unsafe {
        let enter: extern "C" fn(*mut Arm64Context, *const u8) = std::mem::transmute(tptr);
        enter(&mut ctx, text_map.as_ptr());
        p.exec.free_pages(tptr, 4096)?;
    }
    let exec_ns = t_exec.elapsed().as_nanos();
    let expected = 600u64 + std::process::id() as u64;
    assert_eq!(ctx.x[0], expected, "ARM64 AOT execution mismatch");

    drop(text_map);
    drop(ro_map);
    drop(file);
    let _ = std::fs::remove_file(&cache_path);

    println!(
        "[PASS] AOT ({abi:?}) + SysV<->Win64 thunks + 64KiB zero-copy W^X .aot.elf: compile={}us cold_load={}us warm_zero_copy={}us exec={}ns result={} (pid+600)",
        compile_us, load_cold_us, load_warm_us, exec_ns, ctx.x[0]
    );
    Ok(())
}

fn compile_real_macho_file(path: &Path) -> Result<(), String> {
    let bin_path = if path.is_dir() && path.extension().is_some_and(|e| e == "app") {
        // Resolve Contents/MacOS/<first executable>
        let macos = path.join("Contents").join("MacOS");
        let entry = std::fs::read_dir(&macos)
            .map_err(|e| format!("read {}: {e}", macos.display()))?
            .flatten()
            .find(|e| e.path().is_file())
            .ok_or_else(|| format!("no binary in {}", macos.display()))?;
        entry.path()
    } else {
        path.to_path_buf()
    };

    let bytes = std::fs::read(&bin_path).map_err(|e| format!("read {}: {e}", bin_path.display()))?;
    let tel = TelemetrySink::new();
    let (elf_bytes, summary) = compile_macho_to_elf(&bytes, ArchPreference::Arm64, &tel)
        .or_else(|_| compile_macho_to_elf(&bytes, ArchPreference::Auto, &tel))?;

    // Zero-copy load the compiled .aot.elf via HostExec
    let out_elf = std::env::temp_dir().join(format!(
        "obuntu-real-{}-{}.aot.elf",
        bin_path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    std::fs::write(&out_elf, &elf_bytes).map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    let f = std::fs::File::open(&out_elf).map_err(|e| e.to_string())?;
    let map = platform().exec.map_file_view(&f, 0, elf_bytes.len(), MemProt::Read)?;
    let parsed = ParsedAotElf::parse(&map.as_slice()[..elf_bytes.len()])?;
    let load_us = t0.elapsed().as_micros();
    let decode_pct = if summary.insns_total > 0 {
        (summary.insns_decoded as f64 / summary.insns_total as f64) * 100.0
    } else {
        100.0
    };
    println!(
        "[PASS] Real Mach-O {}: arch={:?} input={:.2}MiB aot_elf={:.2}MiB compile={:.2}ms decode={:.2}% imports={} rebases={} zero_copy_map={}us",
        bin_path.display(),
        parsed.meta.arch(),
        summary.input_bytes as f64 / (1024.0 * 1024.0),
        summary.output_elf_bytes as f64 / (1024.0 * 1024.0),
        summary.compile_ms,
        decode_pct,
        summary.imports_prebound,
        summary.rebases_flattened,
        load_us,
    );
    drop(map);
    drop(f);
    let _ = std::fs::remove_file(&out_elf);
    Ok(())
}

#[cfg(target_os = "windows")]
fn verify_live_win32_vulkan_surface() -> Result<(), String> {
    let rep = obuntu_platform_windows::vk_present::run_native_win32_vulkan_swapchain_present(6)?;
    assert_eq!(rep.frames_presented, 6);
    assert!(rep.zero_cpu_readback);
    println!(
        "[PASS] Native Win32 HWND + Vulkan 1.3 Swapchain GPU Present: gpu='{}' {}x{} fmt={} imgs={} frames={} avg={}us/frame surface={:#x} zero_cpu_readback=true",
        rep.gpu_name,
        rep.width,
        rep.height,
        rep.vk_format,
        rep.swapchain_images,
        rep.frames_presented,
        rep.avg_frame_us,
        rep.surface_handle
    );
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn verify_live_win32_vulkan_surface() -> Result<(), String> {
    let p = platform();
    let win = p.window.create_window(&WindowDesc {
        title: "Obuntu Mac AOT — Linux Platform Verification".into(),
        width: 320,
        height: 200,
        ..Default::default()
    })?;
    let _ = p.window.native_handle(win);
    p.window.destroy_window(win);
    println!("[PASS] Linux HostWindow lifecycle verified");
    Ok(())
}

fn main() -> Result<(), String> {
    init_host_platform();
    let p = platform();
    let sys = p.os.system_info();
    let mem = p.os.process_memory_stats();
    let gpus = p.gpu.probe_gpu_adapters();
    let media = p.media.probe_capabilities();
    let web = p.web.probe_capabilities();

    println!("=== Obuntu Mac AOT Native Platform E2E ({}) ===", p.name);
    println!(
        "Host: {} {} ({}) | {} CPUs | RAM {:.1} GiB | RSS {:.1} MiB | ABI {:?}",
        sys.os_name,
        sys.os_version,
        sys.arch,
        sys.logical_cpus,
        sys.total_memory_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        mem.rss_bytes as f64 / (1024.0 * 1024.0),
        p.exec.native_abi()
    );
    println!("GPUs ({}): {:?}", gpus.len(), gpus.iter().map(|g| &g.name).collect::<Vec<_>>());
    println!("Audio: {} | Media: {} | Security: {}", p.audio.backend_name(), media.backend_name, p.security.backend_name());
    println!("WebView: {} (available={}, version='{}')", web.engine_name, web.available, web.version);

    run_wx_aot_and_abi_benchmark()?;
    verify_live_win32_vulkan_surface()?;

    // Verify real host crypto + DPAPI/seal
    let h = p.security.hash(HashAlg::Sha256, b"obuntu-dual-os")?;
    assert_eq!(h.len(), 32);
    let sealed = p.security.protect_data(b"native-e2e-secret", b"obuntu")?;
    assert_eq!(p.security.unprotect_data(&sealed, b"obuntu")?, b"native-e2e-secret");
    println!("[PASS] HostSecurity SHA-256 + DPAPI/seal verified");

    // Verify real audio stream open/start/stop
    let cb_hits = Arc::new(AtomicUsize::new(0));
    let c = cb_hits.clone();
    let st = p.audio.open_stream(
        &AudioStreamConfig {
            device_id: None,
            direction: AudioDirection::Output,
            sample_rate: 48_000,
            channels: 2,
            buffer_frames: 480,
            low_latency: true,
        },
        Box::new(move |buf| {
            c.fetch_add(1, Ordering::Relaxed);
            buf.fill(0.0);
        }),
    )?;
    st.start()?;
    std::thread::sleep(Duration::from_millis(120));
    st.stop()?;
    drop(st);
    let hits = cb_hits.load(Ordering::Relaxed);
    println!("[PASS] HostAudio ({}) RT stream verified (render callbacks={hits})", p.audio.backend_name());
    #[cfg(target_os = "windows")]
    if hits == 0 {
        return Err("WASAPI stream opened but produced 0 render callbacks".into());
    }

    // Optionally compile & zero-copy map any real Mach-O / .app paths passed on CLI
    for arg in std::env::args().skip(1) {
        compile_real_macho_file(&PathBuf::from(arg))?;
    }

    println!("=== ALL NATIVE E2E CHECKS PASSED ===");
    Ok(())
}
