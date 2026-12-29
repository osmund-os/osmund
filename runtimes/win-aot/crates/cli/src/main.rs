//! `osmund-win-aot` CLI (with `obuntu-win-aot` legacy compat alias):
//!   probe   [--json]
//!   inspect <file>
//!   install <package> [--prefix <dir>] [--desktop]
//!   exec    <exe> [--prefix <dir>] [-- args...]
//!   run     <app-id-or-exe> [-- args...]
//!   bench   <exe>
//!   audit   <exe...>

use obuntu_win_pe::PeFile;
use obuntu_win_pkg::{cab::CabArchive, cfb::MsiPackage, detect_package_kind, install_package, zip_msix, PackageKind};
use obuntu_win_platform::probe_host;
use obuntu_win_runtime::{default_prefix_dir, WinRuntime};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn register_all_win_subsystems(rt: &WinRuntime) {
    // Core OS ABI (needed by almost every PE32+ executable)
    obuntu_win_ntdll::register_symbols(&rt.symbols);
    obuntu_win_kernel32::register_symbols(&rt.symbols);
    // Defer GUI / DirectX / Audio / Media symbol tables until a PE actually imports one of their DLLs!
    rt.symbols.register_lazy_group(
        &[
            "user32", "gdi32", "comctl32", "comdlg32", "shell32", "shlwapi", "ole32", "oleaut32",
            "dwmapi", "uxtheme", "imm32", "gdiplus", "msimg32", "winspool", "version", "dbghelp",
            "imagehlp", "psapi", "shcore", "propsys", "urlmon", "wininet", "winhttp", "oleacc",
            "uiautomationcore", "riched20", "msftedit", "sensapi", "combase", "roapi",
        ],
        obuntu_win_gui::register_symbols,
    );
    rt.symbols.register_lazy_group(
        &["dxgi", "d3d11", "d3d12", "d2d1", "dwrite", "opengl32", "vulkan-1", "d3dcompiler"],
        obuntu_win_directx::register_symbols,
    );
    rt.symbols.register_lazy_group(
        &["winmm", "dsound", "xaudio2", "avrt", "mmdevapi"],
        obuntu_win_audio::register_symbols,
    );
    rt.symbols.register_lazy_group(
        &["mfplat", "mf", "mfreadwrite", "evr", "quartz", "strmiids"],
        obuntu_win_media::register_symbols,
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        print_usage();
        std::process::exit(1);
    }
    let res = match args[1].as_str() {
        "probe" => cmd_probe(&args[2..]),
        "inspect" => cmd_inspect(&args[2..]),
        "install" => cmd_install(&args[2..]),
        "exec" => cmd_exec(&args[2..]),
        "run" => cmd_run(&args[2..]),
        "bench" => cmd_bench(&args[2..]),
        "audit" => cmd_audit(&args[2..]),
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown subcommand '{other}'")),
    };
    if let Err(e) = res {
        eprintln!("osmund-win-aot error: {e}");
        std::process::exit(1);
    }
}

fn print_usage() {
    println!(
        "osmund-win-aot — 100% Native Windows Execution Engine for OSmund Linux (Zero Wine / Zero VM)\n\
         https://osmund.uk | https://github.com/osmund-os/osmund\n\n\
         USAGE:\n\
           osmund-win-aot probe [--json]\n\
           osmund-win-aot inspect <exe|dll|msi|msix|cab|zip>\n\
           osmund-win-aot install <package> [--prefix <dir>] [--desktop]\n\
           osmund-win-aot exec <exe> [--prefix <dir>] [-- <args...>]\n\
           osmund-win-aot run <app-id|exe> [-- <args...>]\n\
           osmund-win-aot bench <exe>\n\
           osmund-win-aot audit <exe...>"
    );
}

fn cmd_probe(args: &[String]) -> Result<(), String> {
    let json = args.iter().any(|a| a == "--json");
    let caps = probe_host();
    let rt = WinRuntime::new(default_prefix_dir(), "probe".into(), vec!["probe".into()]);
    register_all_win_subsystems(&rt);
    let total_syms = rt.symbols.total_symbol_count();
    let dlls = rt.symbols.registered_dlls();

    if json {
        let gpus: Vec<String> = caps.vulkan_devices.iter().map(|g| format!("\"{}\"", g.replace('"', "\\\""))).collect();
        println!(
            "{{\"os\":\"{}\",\"arch\":\"{}\",\"cpus\":{},\"gs_teb\":{},\"wayland_socket\":{},\"freetype\":{},\"fontconfig\":{},\"vulkan\":{},\"vulkan_devices\":[{}],\"pipewire\":{},\"nvdec\":{},\"vaapi\":{},\"openssl3\":{},\"libsecret\":{},\"dbus\":{},\"abi_symbols\":{},\"abi_dlls\":{}}}",
            caps.os_name,
            caps.arch,
            caps.cpu_count,
            caps.gs_teb_supported,
            caps.has_wayland_socket,
            caps.has_freetype,
            caps.has_fontconfig,
            caps.has_vulkan,
            gpus.join(","),
            caps.has_pipewire,
            caps.has_nvdec,
            caps.has_vaapi,
            caps.has_openssl3,
            caps.has_libsecret,
            caps.has_dbus,
            total_syms,
            dlls.len()
        );
    } else {
        println!("OSmund Native Windows AOT Engine — Host Probe (https://osmund.uk)");
        println!("  OS / Arch       : {} ({}, {} CPUs)", caps.os_name, caps.arch, caps.cpu_count);
        println!("  Hardware gs:TEB : {}", if caps.gs_teb_supported { "READY (arch_prctl ARCH_SET_GS)" } else { "UNAVAILABLE" });
        println!("  Wayland Display : {:?} (socket reachable: {})", caps.wayland_display, caps.has_wayland_socket);
        println!("  Text Rasterizer : FreeType={} Fontconfig={}", caps.has_freetype, caps.has_fontconfig);
        println!("  Vulkan 1.3 GPU  : {} ({:?})", caps.has_vulkan, caps.vulkan_devices);
        println!("  PipeWire Audio  : {}", caps.has_pipewire);
        println!("  Hardware Video  : NVDEC={} VA-API={}", caps.has_nvdec, caps.has_vaapi);
        println!("  Security / IPC  : OpenSSL3={} libsecret={} D-Bus={}", caps.has_openssl3, caps.has_libsecret, caps.has_dbus);
        println!("  Native Win64 ABI: {total_syms} exports across {} Windows DLLs:", dlls.len());
        for (dll, cnt) in dlls {
            println!("    - {dll:<18} ({cnt} exports)");
        }
    }
    Ok(())
}

fn cmd_inspect(args: &[String]) -> Result<(), String> {
    let path = Path::new(args.first().ok_or("usage: inspect <file>")?);
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let kind = detect_package_kind(&bytes);
    println!("File: {} ({} bytes)", path.display(), bytes.len());
    println!("Detected Kind: {kind:?}");

    match kind {
        PackageKind::PeExecutable { sfx_overlay } => {
            let pe = PeFile::parse(&bytes).map_err(|e| e.to_string())?;
            println!("  Arch            : {}", pe.arch().as_str());
            println!("  Format          : {}", if pe.optional.is_pe32_plus { "PE32+ (64-bit)" } else { "PE32 (32-bit)" });
            println!("  ImageBase       : 0x{:016x}", pe.optional.image_base);
            println!("  EntryPoint RVA  : 0x{:08x}", pe.optional.entry_point_rva);
            println!("  SizeOfImage     : {} bytes", pe.optional.size_of_image);
            println!("  Subsystem       : {}", pe.optional.subsystem);
            if let Some(sfx) = sfx_overlay {
                println!("  SFX Overlay     : {sfx} ({} bytes)", pe.overlay().len());
            }
            println!("  Sections ({}):", pe.sections.len());
            for s in &pe.sections {
                println!(
                    "    {:8} VA=0x{:08x} VSize=0x{:06x} Raw=0x{:06x} {}{}{}",
                    s.name,
                    s.virtual_address,
                    s.virtual_size,
                    s.size_of_raw_data,
                    if s.is_readable() { "R" } else { "-" },
                    if s.is_writable() { "W" } else { "-" },
                    if s.is_executable() { "X" } else { "-" },
                );
            }
            let imps = pe.imports().unwrap_or_default();
            let total_imp: usize = imps.iter().map(|m| m.entries.len()).sum();
            println!("  Imports         : {} DLLs, {} symbols", imps.len(), total_imp);
            for m in &imps {
                println!("    - {} ({} imports)", m.dll_name, m.entries.len());
            }
            if let Ok(Some(exp)) = pe.exports() {
                println!("  Exports         : {} ({} symbols)", exp.dll_name, exp.entries.len());
            }
            if let Ok(pdata) = pe.runtime_functions() {
                println!("  .pdata Entries  : {}", pdata.len());
            }
            if let Ok(rels) = pe.relocations() {
                println!("  Relocations     : {}", rels.len());
            }
            if let Some(ver) = pe.version_info() {
                println!("  Version Info    : {:?}", ver);
            }
            if let Some(ico) = pe.extract_best_icon_png() {
                println!("  Icon            : {}x{} ({} PNG bytes)", ico.width, ico.height, ico.png_bytes.len());
            }
        }
        PackageKind::Msi => {
            let msi = MsiPackage::parse(&bytes)?;
            println!("  MSI Tables ({}) : {:?}", msi.table_names.len(), msi.table_names);
            println!("  Properties      :");
            for (k, v) in &msi.properties {
                println!("    {k} = {v}");
            }
            println!("  Embedded CABs   : {}", msi.embedded_cabs.len());
            for (name, cab_b) in &msi.embedded_cabs {
                if let Ok(c) = CabArchive::parse(cab_b) {
                    println!("    - {name}: {} files ({} bytes)", c.files.len(), cab_b.len());
                }
            }
        }
        PackageKind::Cab => {
            let cab = CabArchive::parse(&bytes)?;
            println!("  CAB Folders     : {}", cab.folders.len());
            println!("  CAB Files ({}):", cab.files.len());
            for f in &cab.files {
                println!("    - {} ({} bytes)", f.name, f.uncompressed_size);
            }
        }
        PackageKind::Msix | PackageKind::Zip => {
            let entries = zip_msix::extract_zip_bytes(&bytes)?;
            println!("  ZIP/MSIX Entries: {}", entries.len());
            for e in &entries {
                println!("    - {} ({} bytes)", e.name, e.data.len());
                if e.name.eq_ignore_ascii_case("AppxManifest.xml") {
                    if let Ok(xml) = std::str::from_utf8(&e.data) {
                        println!("  AppxManifest    : {:?}", zip_msix::parse_appx_manifest(xml));
                    }
                }
            }
        }
        PackageKind::Unknown => println!("  Unknown binary format"),
    }
    Ok(())
}

fn cmd_install(args: &[String]) -> Result<(), String> {
    let mut pkg_path: Option<PathBuf> = None;
    let mut prefix: Option<PathBuf> = None;
    let mut desktop = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--prefix" => {
                i += 1;
                prefix = Some(PathBuf::from(args.get(i).ok_or("--prefix requires a path")?));
            }
            "--desktop" => desktop = true,
            "--no-desktop" => desktop = false,
            other => {
                if pkg_path.is_none() {
                    pkg_path = Some(PathBuf::from(other));
                }
            }
        }
        i += 1;
    }
    let pkg = pkg_path.ok_or("usage: install <package> [--prefix <dir>] [--desktop]")?;
    let exe_self = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "osmund-win-aot".to_string());
    let report = install_package(&pkg, prefix.as_deref(), desktop, &exe_self)?;
    println!("Installed '{}' (id: {})", report.app_name, report.app_id);
    println!("  Package Kind : {:?}", report.kind);
    println!("  Prefix       : {}", report.prefix_dir.display());
    println!("  Install Dir  : {}", report.install_dir.display());
    println!("  Files        : {}", report.extracted_files.len());
    if let Some(exe) = report.main_executable {
        println!("  Main EXE     : {}", exe.display());
    }
    if let Some(ico) = report.icon_png {
        println!("  Icon PNG     : {}", ico.display());
    }
    if let Some(desk) = report.desktop_entry {
        println!("  Desktop File : {}", desk.display());
    }
    Ok(())
}

fn cmd_exec(args: &[String]) -> Result<(), String> {
    let mut exe_path: Option<PathBuf> = None;
    let mut prefix: Option<PathBuf> = None;
    let mut guest_args: Vec<String> = Vec::new();
    let mut i = 0;
    let mut after_sep = false;
    while i < args.len() {
        if !after_sep && args[i] == "--" {
            after_sep = true;
            i += 1;
            continue;
        }
        if !after_sep && args[i] == "--prefix" {
            i += 1;
            prefix = Some(PathBuf::from(args.get(i).ok_or("--prefix requires a path")?));
            i += 1;
            continue;
        }
        if exe_path.is_none() && !after_sep {
            exe_path = Some(PathBuf::from(&args[i]));
        } else {
            guest_args.push(args[i].clone());
        }
        i += 1;
    }
    let exe = exe_path.ok_or("usage: exec <exe> [--prefix <dir>] [-- args...]")?;
    let prefix_dir = prefix.unwrap_or_else(default_prefix_dir);
    let mut argv = vec![exe.display().to_string()];
    argv.extend(guest_args);
    let cmdline = argv.iter().map(|a| quote_win_arg(a)).collect::<Vec<_>>().join(" ");

    let rt = WinRuntime::init_global(prefix_dir, cmdline, argv);
    register_all_win_subsystems(rt);
    let code = rt.run_executable(&exe)?;
    std::process::exit(code);
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.bytes().any(|b| b == b' ' || b == b'\t' || b == b'"') {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..backslashes * 2 + 1 {
                out.push('\\');
            }
            out.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
            backslashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..backslashes * 2 {
        out.push('\\');
    }
    out.push('"');
    out
}

fn cmd_run(args: &[String]) -> Result<(), String> {
    let target = args.first().ok_or("usage: run <app-id|exe> [-- args...]")?;
    let p = PathBuf::from(target);
    if p.exists() {
        return cmd_exec(args);
    }
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
            PathBuf::from(home).join(".local/share")
        });
    let osmund_prefix = data_home.join("osmund/win-aot/prefixes").join(target);
    let legacy_prefix = data_home.join("obuntu-win-aot/prefixes").join(target);
    let prefix = if osmund_prefix.exists() || !legacy_prefix.exists() {
        osmund_prefix
    } else {
        legacy_prefix
    };
    let install_dir = prefix.join("drive_c/Program Files").join(target);
    let mut found_exe = None;
    if let Ok(rd) = std::fs::read_dir(&install_dir) {
        for ent in rd.flatten() {
            if ent.path().extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("exe")).unwrap_or(false) {
                found_exe = Some(ent.path());
                break;
            }
        }
    }
    let exe = found_exe.ok_or_else(|| format!("no installed app or executable found for '{target}'"))?;
    let mut forwarded = vec![
        "--prefix".to_string(),
        prefix.display().to_string(),
        exe.display().to_string(),
    ];
    forwarded.extend_from_slice(&args[1..]);
    cmd_exec(&forwarded)
}

fn cmd_bench(args: &[String]) -> Result<(), String> {
    let exe = Path::new(args.first().ok_or("usage: bench <exe>")?);
    let t0 = Instant::now();
    let bytes = std::fs::read(exe).map_err(|e| format!("read {}: {e}", exe.display()))?;
    let t_read = t0.elapsed();

    let t1 = Instant::now();
    let pe = PeFile::parse(&bytes).map_err(|e| e.to_string())?;
    let t_parse = t1.elapsed();

    let t2 = Instant::now();
    let art = obuntu_win_aot_compiler::compile_pe(&pe).map_err(|e| e.to_string())?;
    let elf = art.to_aot_elf_bytes();
    let t_aot = t2.elapsed();

    let t3 = Instant::now();
    let rt = WinRuntime::init_global(default_prefix_dir(), exe.display().to_string(), vec![exe.display().to_string()]);
    register_all_win_subsystems(rt);
    rt.activate_thread_environment()?;
    let loaded = rt.load_executable(exe)?;
    let t_load = t3.elapsed();

    println!("Benchmark: {} ({}, {} bytes)", exe.display(), pe.arch().as_str(), bytes.len());
    println!("  File Read       : {:>8.3} ms", t_read.as_secs_f64() * 1000.0);
    println!("  Zero-Copy Parse : {:>8.3} ms", t_parse.as_secs_f64() * 1000.0);
    println!("  AOT / .aot.elf  : {:>8.3} ms ({} KiB 64K-aligned cache)", t_aot.as_secs_f64() * 1000.0, elf.len() / 1024);
    println!("  VA Load + Link  : {:>8.3} ms ({} resolved, {} unresolved imports)", t_load.as_secs_f64() * 1000.0, loaded.resolved_imports, loaded.unresolved_imports.len());
    Ok(())
}

fn cmd_audit(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: audit <exe1> [exe2 ...]".into());
    }
    let rt = WinRuntime::new(default_prefix_dir(), "audit".into(), vec!["audit".into()]);
    register_all_win_subsystems(&rt);
    let mut missing_counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for arg in args {
        let p = Path::new(arg);
        let bytes = std::fs::read(p).map_err(|e| format!("read {}: {e}", p.display()))?;
        let pe = PeFile::parse(&bytes).map_err(|e| e.to_string())?;
        let mut all_imps = pe.imports().unwrap_or_default();
        all_imps.extend(pe.delay_imports().unwrap_or_default());
        let mut resolved = 0usize;
        let mut missing = Vec::new();
        for m in all_imps {
            let dll = m.dll_name.to_ascii_lowercase();
            for e in m.entries {
                if let obuntu_win_pe::ImportSymbol::Name { name, .. } = e.symbol {
                    if rt.symbols.resolve(&dll, &name).is_some() {
                        resolved += 1;
                    } else {
                        let key = format!("{}!{}", obuntu_win_runtime::apiset::resolve_api_set(&dll), name);
                        *missing_counts.entry(key.clone()).or_insert(0) += 1;
                        missing.push(key);
                    }
                }
            }
        }
        println!("{}: {resolved} resolved, {} missing", p.file_name().unwrap_or_default().to_string_lossy(), missing.len());
    }
    println!("\n=== Missing Imports Grouped by Target DLL (sorted by frequency) ===");
    let mut pairs: Vec<_> = missing_counts.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (sym, cnt) in pairs {
        println!("  [{cnt}x] {sym}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthesizes a valid minimal PE32+ (64-bit) or PE32 (32-bit WoW64) executable importing
    /// `kernel32.dll!GetCurrentProcessId` and returning its PID.
    fn build_minimal_pe_with_import(is_64: bool) -> Vec<u8> {
        let mut buf = vec![0u8; 0x600];
        // DOS header
        buf[0..2].copy_from_slice(b"MZ");
        buf[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        // PE signature + COFF header at 0x80
        buf[0x80..0x84].copy_from_slice(b"PE\0\0");
        let machine: u16 = if is_64 { 0x8664 } else { 0x014C };
        buf[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        buf[0x86..0x88].copy_from_slice(&2u16.to_le_bytes()); // 2 sections (.text, .rdata)
        let opt_size: u16 = if is_64 { 0xF0 } else { 0xE0 };
        buf[0x94..0x96].copy_from_slice(&opt_size.to_le_bytes());
        buf[0x96..0x98].copy_from_slice(&0x0022u16.to_le_bytes()); // EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE

        // Optional header at 0x98
        let opt = 0x98usize;
        let magic: u16 = if is_64 { 0x20B } else { 0x10B };
        buf[opt..opt + 2].copy_from_slice(&magic.to_le_bytes());
        buf[opt + 16..opt + 20].copy_from_slice(&0x1000u32.to_le_bytes()); // EntryPoint RVA
        if is_64 {
            buf[opt + 24..opt + 32].copy_from_slice(&0x0000_0001_4000_0000u64.to_le_bytes());
            buf[opt + 32..opt + 36].copy_from_slice(&0x1000u32.to_le_bytes()); // SectionAlignment
            buf[opt + 36..opt + 40].copy_from_slice(&0x200u32.to_le_bytes());  // FileAlignment
            buf[opt + 56..opt + 60].copy_from_slice(&0x3000u32.to_le_bytes()); // SizeOfImage
            buf[opt + 60..opt + 64].copy_from_slice(&0x200u32.to_le_bytes());  // SizeOfHeaders
            buf[opt + 68..opt + 70].copy_from_slice(&3u16.to_le_bytes());      // CONSOLE
            buf[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());   // NumberOfRvaAndSizes
            // DataDirectory[1] = Import Table at RVA 0x2000, size 40
            buf[opt + 112 + 8..opt + 112 + 12].copy_from_slice(&0x2000u32.to_le_bytes());
            buf[opt + 112 + 12..opt + 112 + 16].copy_from_slice(&40u32.to_le_bytes());
        } else {
            buf[opt + 28..opt + 32].copy_from_slice(&0x0040_0000u32.to_le_bytes());
            buf[opt + 32..opt + 36].copy_from_slice(&0x1000u32.to_le_bytes());
            buf[opt + 36..opt + 40].copy_from_slice(&0x200u32.to_le_bytes());
            buf[opt + 56..opt + 60].copy_from_slice(&0x3000u32.to_le_bytes());
            buf[opt + 60..opt + 64].copy_from_slice(&0x200u32.to_le_bytes());
            buf[opt + 68..opt + 70].copy_from_slice(&3u16.to_le_bytes());
            buf[opt + 92..opt + 96].copy_from_slice(&16u32.to_le_bytes());
            buf[opt + 96 + 8..opt + 96 + 12].copy_from_slice(&0x2000u32.to_le_bytes());
            buf[opt + 96 + 12..opt + 96 + 16].copy_from_slice(&40u32.to_le_bytes());
        }

        // Section headers
        let sh = opt + (opt_size as usize);
        // Section 0: .text (RVA 0x1000, Raw 0x200, Size 0x200, RX)
        buf[sh..sh + 5].copy_from_slice(b".text");
        buf[sh + 8..sh + 12].copy_from_slice(&0x200u32.to_le_bytes());
        buf[sh + 12..sh + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        buf[sh + 16..sh + 20].copy_from_slice(&0x200u32.to_le_bytes());
        buf[sh + 20..sh + 24].copy_from_slice(&0x200u32.to_le_bytes());
        buf[sh + 36..sh + 40].copy_from_slice(&0x6000_0020u32.to_le_bytes());

        // Section 1: .rdata (RVA 0x2000, Raw 0x400, Size 0x200, R)
        let sh1 = sh + 40;
        buf[sh1..sh1 + 6].copy_from_slice(b".rdata");
        buf[sh1 + 8..sh1 + 12].copy_from_slice(&0x200u32.to_le_bytes());
        buf[sh1 + 12..sh1 + 16].copy_from_slice(&0x2000u32.to_le_bytes());
        buf[sh1 + 16..sh1 + 20].copy_from_slice(&0x200u32.to_le_bytes());
        buf[sh1 + 20..sh1 + 24].copy_from_slice(&0x400u32.to_le_bytes());
        buf[sh1 + 36..sh1 + 40].copy_from_slice(&0x4000_0040u32.to_le_bytes());

        // .rdata @ file 0x400 (RVA 0x2000):
        //   +0x00: IMAGE_IMPORT_DESCRIPTOR (20B) + null terminator (20B)
        //          OriginalFirstThunk=0x2030, Name=0x2050 ("kernel32.dll"), FirstThunk=0x2040
        //   +0x30: ILT -> 0x2060
        //   +0x40: IAT -> 0x2060 (patched at load time!)
        //   +0x50: "kernel32.dll\0"
        //   +0x60: Hint=0, Name="GetCurrentProcessId\0"
        let rd = 0x400usize;
        buf[rd..rd + 4].copy_from_slice(&0x2030u32.to_le_bytes());
        buf[rd + 12..rd + 16].copy_from_slice(&0x2050u32.to_le_bytes());
        buf[rd + 16..rd + 20].copy_from_slice(&0x2040u32.to_le_bytes());
        if is_64 {
            buf[rd + 0x30..rd + 0x38].copy_from_slice(&0x2060u64.to_le_bytes());
            buf[rd + 0x40..rd + 0x48].copy_from_slice(&0x2060u64.to_le_bytes());
        } else {
            buf[rd + 0x30..rd + 0x34].copy_from_slice(&0x2060u32.to_le_bytes());
            buf[rd + 0x40..rd + 0x44].copy_from_slice(&0x2060u32.to_le_bytes());
        }
        buf[rd + 0x50..rd + 0x5D].copy_from_slice(b"kernel32.dll\0");
        buf[rd + 0x62..rd + 0x76].copy_from_slice(b"GetCurrentProcessId\0");

        // .text @ file 0x200 (RVA 0x1000)
        let tx = 0x200usize;
        if is_64 {
            // sub rsp, 0x28; call qword ptr [rip + (0x2040 - 0x100A)]; add rsp, 0x28; ret
            let code: [u8; 15] = [
                0x48, 0x83, 0xEC, 0x28,
                0xFF, 0x15, 0x36, 0x10, 0x00, 0x00,
                0x48, 0x83, 0xC4, 0x28,
                0xC3,
            ];
            buf[tx..tx + code.len()].copy_from_slice(&code);
        } else {
            // call dword ptr [0x00402040]; ret
            let code: [u8; 7] = [
                0xFF, 0x15, 0x40, 0x20, 0x40, 0x00,
                0xC3,
            ];
            buf[tx..tx + code.len()].copy_from_slice(&code);
        }
        buf
    }

    #[test]
    fn executes_pe32_plus_and_wow64_pe32_and_installs_osmund_desktop_entry() {
        let tmp = std::env::temp_dir().join(format!("osmund-win-aot-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let pe64_path = tmp.join("test64.exe");
        let pe32_path = tmp.join("test32.exe");
        std::fs::write(&pe64_path, build_minimal_pe_with_import(true)).unwrap();
        std::fs::write(&pe32_path, build_minimal_pe_with_import(false)).unwrap();

        let rt = WinRuntime::init_global(tmp.join("prefix"), "test".into(), vec!["test".into()]);
        register_all_win_subsystems(rt);

        let pid64 = rt.run_executable(&pe64_path).expect("PE32+ run failed");
        let pid32 = rt.run_executable(&pe32_path).expect("WoW64 PE32 run failed");
        assert!(pid64 > 0, "expected valid host PID from PE32+ GetCurrentProcessId, got {pid64}");
        assert_eq!(pid64, pid32, "PE32+ and WoW64 PE32 must return identical GetCurrentProcessId");

        // Verify OSmund installer desktop entry & official Ring + Scarlet Arc SVG fallback icon
        std::env::set_var("XDG_DATA_HOME", tmp.join("xdg"));
        let report = install_package(&pe64_path, Some(&tmp.join("inst")), true, "osmund-win-aot").unwrap();
        let desktop_path = report.desktop_entry.expect("desktop entry created");
        assert!(desktop_path.file_name().unwrap().to_string_lossy().starts_with("osmund-win-"));
        let desktop_txt = std::fs::read_to_string(&desktop_path).unwrap();
        assert!(desktop_txt.contains("running natively on OSmund (https://osmund.uk)"));
        assert!(desktop_txt.contains("osmund-win-app.svg"));
        let svg_txt = std::fs::read_to_string(report.prefix_dir.join("osmund-win-app.svg")).unwrap();
        assert!(svg_txt.contains("#C8102E") && svg_txt.contains("<circle"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
