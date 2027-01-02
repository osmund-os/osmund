//! `obuntu-mac-aot` — Unified CLI for Obuntu's next-generation install-time Mach-O AOT pipeline:
//! - `inspect <path>`              Inspect `.app`, `.dmg`, `.pkg`, `.zip`, `.tar.*`, or Mach-O
//! - `install <src> [opts]`        Extract + AOT-compile + build zero-copy `bundle.omc` + `.desktop`
//! - `brew <token> [opts]`         Resolve Homebrew Cask/Formula + SHA-256 verify + install + AOT
//! - `compile <macho> -o <elf>`    Standalone Mach-O -> native Linux ELF64 AOT compiler
//! - `run --elf <elf>`             Load strict W^X `.aot.elf` + direct GOT bind + execute
//! - `bench <paths...> [opts]`     Measure AOT throughput, ELF size, mmap load latency, RSS/PSS & ABI coverage
//! - `probe`                       Verify host Vulkan 1.3, NVDEC/VA-API, Wayland, PipeWire, OpenSSL 3

mod audit;
mod messages;
mod identity;
mod store_cmd;

use obuntu_aot_arm64::compile_macho_to_elf;
use obuntu_macho::assets::inspect_app_bundle;
use obuntu_macho::cache::{BundleCacheReader, BundleCacheWriter};
use obuntu_macho::fat::{parse_slices, select_slice, ArchPreference};
use obuntu_macho::fixups::analyze_fixups;
use obuntu_macho::MachOImage;
use obuntu_mac_pkg::brew::{
    download_brew_artifact, extract_bundle_icon_png, fetch_brew_spec,
    write_app_desktop_entry_with_category, xdg_categories_from_apple,
};
use obuntu_mac_pkg::store::default_mac_apps_dir;
use obuntu_mac_pkg::{detect_format, extract_package, PackageFormat};
use obuntu_mac_runtime::abi_host;
use obuntu_mac_runtime::{load_macho_program, LoadedAotImage};
use obuntu_telemetry::{sample_process_memory, TelemetrySink};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn parse_arch(s: &str) -> ArchPreference {
    match s {
        "arm64" | "aarch64" => ArchPreference::Arm64,
        "x86_64" | "x64" => ArchPreference::X86_64,
        _ => ArchPreference::Auto,
    }
}

fn default_cache_dir() -> PathBuf {
    let base = env::var("XDG_CACHE_HOME")
        .or_else(|_| env::var("LOCALAPPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(
                env::var("HOME")
                    .or_else(|_| env::var("USERPROFILE"))
                    .unwrap_or_else(|_| env::temp_dir().to_string_lossy().into_owned()),
            )
            .join(".cache")
        });
    let primary = base.join("osmund/mac-aot");
    let legacy = base.join("obuntu-mac-aot");
    if !primary.exists() && legacy.exists() {
        return legacy;
    }
    primary
}

fn usage() {
    eprintln!(
        "obuntu-mac-aot — OSmund Install-Time Mach-O AOT Compiler, Apple-Free Cross-Builder & Native Apple ABI Engine (https://osmund.uk)\n\n\
         Usage:\n  \
           obuntu-mac-aot probe\n  \
           obuntu-mac-aot inspect <path> [--arch auto|arm64|x86_64]\n  \
           obuntu-mac-aot audit <path...> [--arch auto|arm64|x86_64] [--top N] [--messages]\n  \
           obuntu-mac-aot compile <macho> -o <out.aot.elf> [--arch auto|arm64|x86_64]\n  \
           obuntu-mac-aot install <app|dmg|pkg|zip|tar|macho> [--arch auto|arm64|x86_64] [--cache-dir <dir>] [--desktop-dir <dir>] [--no-desktop] [--open]\n  \
           obuntu-mac-aot open <app|dmg|pkg|zip|macho> [--arch auto|arm64|x86_64] [-- <args...>]\n  \
           obuntu-mac-aot setup-swift [--from <dir-or-pkg>] [--dest <dir>]\n  \
           obuntu-mac-aot brew <cask-or-formula> [--arch auto|arm64|x86_64] [--cache-dir <dir>] [--desktop-dir <dir>] [--dry-run]\n  \
           obuntu-mac-aot store <featured|categories|search|info|install|installed|update|remove> [opts]\n  \
           obuntu-mac-aot run --elf <path.aot.elf> [--cache <bundle.omc>] [--telemetry-json <path>]\n  \
           obuntu-mac-aot exec <macho-or-app> [--arch auto|arm64|x86_64] [--lib-dir <dir>] [--verbose] [-- <args...>]\n  \
           obuntu-mac-aot bench <path...> [--arch auto|arm64|x86_64] [--cache-dir <dir>] [--json <path>]\n  \
           obuntu-mac-aot sdk <generate|probe> [opts]\n  \
           obuntu-mac-aot build --name <App> --sdk <dir> --out <dir> [opts] <sources...>\n  \
           obuntu-mac-aot lipo -o <universal> <slice1> <slice2> [...]\n  \
           obuntu-mac-aot codesign [--verify] [--identifier <id>] [opts] <macho-or-app>\n  \
           obuntu-mac-aot dmg --app <App.app> -o <Out.dmg> [--volume-name <Name>]\n  \
           obuntu-mac-aot pkg --app <App.app> -o <Out.pkg> [--bundle-id <id>] [--version <ver>]\n  \
           obuntu-mac-aot validate [--store|--notarize] <App.app|App.dmg|App.pkg>\n  \
           obuntu-mac-aot notarize <submit|status> --issuer-id <UUID> --key-id <KID> --key-p8 <file> <arg>\n  \
           obuntu-mac-aot staple --ticket <ticket.der> <App.app|App.dmg|App.pkg>"
    );
}

fn main() {
    obuntu_mac_builder::driver::check_darwin_ld_trampoline();
    #[cfg(target_os = "windows")]
    {
        obuntu_abi_darwin::win_posix_compat::init_win_posix_stdio();
        let _ = obuntu_platform_windows::register();
    }

    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        usage();
        std::process::exit(1);
    }
    if args[1] == "__mach-broker" {
        run_mach_broker_daemon();
    }
    if let Ok(exe) = env::current_exe() {
        obuntu_abi_darwin::mach_ipc_broker::enable_broker_daemon(exe);
    }

    let res = match args[1].as_str() {
        "probe" => cmd_probe(),
        "inspect" => cmd_inspect(&args[2..]),
        "audit" => audit::cmd_audit(&args[2..]),
        "compile" => cmd_compile(&args[2..]),
        "install" => cmd_install(&args[2..]),
        "open" => cmd_open(&args[2..]),
        "setup-swift" => cmd_setup_swift(&args[2..]),
        "brew" => cmd_brew(&args[2..]),
        "store" => store_cmd::cmd_store(&args[2..], &default_cache_dir(), parse_arch),
        "run" => cmd_run(&args[2..]),
        "exec" => cmd_exec(&args[2..]),
        "bench" => cmd_bench(&args[2..]),
        "sdk" => cmd_sdk(&args[2..]),
        "build" => obuntu_mac_builder::cli_build(&args[2..]),
        "lipo" => obuntu_mac_builder::cli_lipo(&args[2..]),
        "codesign" => obuntu_mac_builder::cli_codesign(&args[2..]),
        "dmg" => obuntu_mac_builder::cli_dmg(&args[2..]),
        "pkg" => obuntu_mac_builder::cli_pkg(&args[2..]),
        "validate" => obuntu_mac_builder::cli_validate(&args[2..]),
        "notarize" => obuntu_mac_builder::cli_notarize(&args[2..]),
        "staple" => obuntu_mac_builder::cli_staple(&args[2..]),
        "-h" | "--help" | "help" => {
            usage();
            Ok(())
        }
        other => Err(format!("unknown subcommand: {other}")),
    };

    if let Err(e) = res {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

/// `__mach-broker`: serves the per-user Mach IPC namespace on the listening socket the
/// starting app passed as fd 3, until no app has been connected for a few seconds.
fn run_mach_broker_daemon() -> ! {
    #[cfg(target_os = "linux")]
    {
        extern "C" {
            fn prctl(option: i32, arg2: usize, arg3: usize, arg4: usize, arg5: usize) -> i32;
        }
        unsafe { prctl(15, c"mach-broker".as_ptr() as usize, 0, 0, 0) };
    }
    obuntu_abi_darwin::mach_ipc_broker::run_broker_daemon(3, std::time::Duration::from_secs(5));
    std::process::exit(0);
}

fn cmd_sdk(args: &[String]) -> Result<(), String> {
    let table = abi_host::symbol_table();
    let _ = obuntu_bridge_appkit::init_appkit_classes();
    let classes: Vec<String> = obuntu_abi_objc::runtime::all_registered_classes()
        .into_iter()
        .filter(|p| !p.is_null())
        .map(|p| unsafe { (&*p).name.clone() })
        .collect();
    let inv = obuntu_mac_builder::sdk::SymbolInventory::from_live(
        table.keys().copied(),
        classes,
    );
    obuntu_mac_builder::cli_sdk(args, Some(&inv))
}

fn cmd_probe() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let p = obuntu_platform::platform();
        let sys = p.os.system_info();
        let mem = p.os.process_memory_stats();
        let gpus = p.gpu.probe_gpu_adapters();
        let media = p.media.probe_capabilities();
        let web = p.web.probe_capabilities();
        let displays = p.window.enumerate_displays();

        println!("=== OSmund Mac AOT Host Capability Probe (Windows Native) ===");
        println!(
            "Host:      {} {} ({}) | {} CPUs | RAM {:.1} GiB | ABI {:?}",
            sys.os_name,
            sys.os_version,
            sys.arch,
            sys.logical_cpus,
            sys.total_memory_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
            p.exec.native_abi()
        );
        println!(
            "Window:    Win32 + DWM + DirectComposition ({} display(s))",
            displays.len()
        );
        for d in &displays {
            println!(
                "           - {} {}x{} @{:.0}Hz scale={:.2} primary={}",
                d.name, d.width, d.height, d.refresh_hz, d.scale_factor, d.is_primary
            );
        }
        println!(
            "GPU:       {} Vulkan/DXGI device(s) | Media: {} (NVDEC={} D3D11VA={} MF={})",
            gpus.len(),
            media.backend_name,
            media.has_nvdec,
            media.has_d3d11va,
            media.has_media_foundation
        );
        for d in &gpus {
            println!(
                "           - {} [{}] {} (vendor={:#06x} dev={:#06x} vram={:.1} GiB)",
                d.name,
                if d.is_discrete { "Discrete" } else { "Integrated" },
                d.api_version,
                d.vendor_id,
                d.device_id,
                d.dedicated_vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
            );
        }
        println!("Audio:     {}", p.audio.backend_name());
        println!("Security:  {}", p.security.backend_name());
        println!(
            "WebView:   {} (available={} version='{}')",
            web.engine_name, web.available, web.version
        );
        println!(
            "ABI Table: {} registered Darwin/ObjC/Swift/Bridge symbols",
            abi_host::symbol_table().len()
        );
        println!("Memory:    RSS={} KiB (Working Set)", mem.rss_bytes / 1024);
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    {
        let wl = obuntu_bridge_wayland::WaylandSession::probe_capabilities();
        let gpu = obuntu_bridge_gpu::probe_gpu_capabilities();
        let pw = obuntu_bridge_audio::probe_pipewire();
        let txt = obuntu_bridge_wayland::TextEngine::global();
        let mem = sample_process_memory();

        println!("=== OSmund Mac AOT Host Capability Probe ===");
        println!(
            "Wayland:   libwayland-client={} libxkbcommon={} WAYLAND_DISPLAY={:?} Hyprland={:?}",
            wl.has_libwayland_client, wl.has_libxkbcommon, wl.wayland_display_env, wl.hyprland_signature
        );
        println!(
            "Text:      FreeType+HarfBuzz+Fontconfig={} sans-serif={:?}",
            txt.is_available(),
            txt.resolve_font_path("sans-serif")
        );
        println!(
            "GPU:       {} Vulkan device(s), NVDEC={}, VA-API={}",
            gpu.vulkan_devices.len(),
            gpu.has_nvdec,
            gpu.has_vaapi
        );
        for d in &gpu.vulkan_devices {
            println!(
                "           - {} [{}] Vulkan {}.{} (vendor={:#06x} dev={:#06x})",
                d.name, d.device_type, d.api_major, d.api_minor, d.vendor_id, d.device_id
            );
        }
        println!("Audio:     PipeWire={} version={:?}", pw.available, pw.library_version);
        println!(
            "Security:  OpenSSL 3 (libcrypto.so.3)=true libsecret={}",
            obuntu_bridge_security::has_secret_service()
        );
        println!(
            "ABI Table: {} registered Darwin/ObjC/Swift/Bridge symbols",
            abi_host::symbol_table().len()
        );
        println!(
            "Memory:    RSS={} KiB, PSS={} KiB, PrivateDirty={} KiB",
            mem.rss_kib, mem.pss_kib, mem.private_dirty_kib
        );
        Ok(())
    }
}

fn cmd_inspect(args: &[String]) -> Result<(), String> {
    let path = Path::new(args.first().ok_or("inspect requires <path>")?);
    let mut pref = ArchPreference::Auto;
    let mut show_unknowns = false;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--arch" && i + 1 < args.len() {
            pref = parse_arch(&args[i + 1]);
            i += 2;
        } else if args[i] == "--unknown-opcodes" {
            show_unknowns = true;
            i += 1;
        } else {
            i += 1;
        }
    }

    if path.is_file() {
        if let Ok(mut f) = fs::File::open(path) {
            use std::io::Read;
            let mut magic = [0u8; 8];
            if f.read_exact(&mut magic).is_ok() && &magic == b"dyld_v1 " {
                let dsc = obuntu_macho::dsc::DyldSharedCache::open(path).map_err(|e| e.to_string())?;
                println!("Path:   {}", path.display());
                println!("Format: dyld_shared_cache ({})", dsc.magic);
                println!(
                    "Arch:   {}{} | images={} | mappings={}",
                    dsc.arch.as_str(),
                    if dsc.is_arm64e { "e" } else { "" },
                    dsc.images.len(),
                    dsc.mappings.len(),
                );
                for img in dsc.images.iter().take(25) {
                    println!("  {:#018x}  {}", img.address, img.path);
                }
                if dsc.images.len() > 25 {
                    println!("  ... ({} more images)", dsc.images.len() - 25);
                }
                return Ok(());
            }
        }
    }

    let fmt = detect_format(path);
    println!("Path:   {}", path.display());
    println!("Format: {}", fmt.as_str());

    let macho_path = match fmt {
        PackageFormat::AppBundle => {
            let insp = inspect_app_bundle(path).map_err(|e| e.to_string())?;
            println!("Bundle: {} ({}) v{} [min macOS {}]", insp.bundle_name, insp.bundle_id, insp.short_version, insp.min_macos);
            println!("Exec:   {}", insp.main_executable.display());
            println!(
                "Assets: {} embedded frameworks/dylibs, {} nibs, {} Assets.car catalogs",
                insp.frameworks_and_dylibs.len(),
                insp.nibs.len(),
                insp.asset_catalogs.len()
            );
            insp.main_executable
        }
        PackageFormat::MachO => path.to_path_buf(),
        _ => {
            println!("Archive package detected; use `obuntu-mac-aot install {}` to extract & AOT-compile.", path.display());
            return Ok(());
        }
    };

    let bytes = fs::read(&macho_path).map_err(|e| e.to_string())?;
    let slices = parse_slices(&bytes).map_err(|e| e.to_string())?;
    print!("Slices: ");
    for (idx, s) in slices.iter().enumerate() {
        if idx > 0 { print!(", "); }
        print!("{} ({:.2} MiB)", s.arch.as_str(), s.size as f64 / (1024.0 * 1024.0));
    }
    println!();

    let sel = select_slice(&bytes, pref).map_err(|e| e.to_string())?;
    let slice = &bytes[sel.offset..sel.offset + sel.size];
    let img = MachOImage::parse(slice).map_err(|e| e.to_string())?;
    let fixups = analyze_fixups(&img, slice).map_err(|e| e.to_string())?;
    let resolved = fixups.binds.iter().filter(|b| abi_host::resolve_symbol(&b.symbol).is_some()).count();

    println!(
        "Selected: {} | segments={} dylibs={} binds={} (resolved={}) rebases={} stubs={}",
        img.arch.as_str(),
        img.segments.len(),
        img.dylibs.len(),
        fixups.binds.len(),
        resolved,
        fixups.rebases.len(),
        fixups.stubs.len()
    );
    if show_unknowns && img.arch == obuntu_macho::Arch::Arm64 {
        if let Some(sec) = img.section("__TEXT", "__text") {
            let start = sec.offset as usize;
            let end = start.saturating_add(sec.size as usize).min(slice.len());
            let unk = obuntu_aot_arm64::a64_decode::summarize_unknown_opcodes(&slice[start..end]);
            let total_unk: usize = unk.iter().map(|&(_, c)| c).sum();
            println!("Unknown ARM64 opcodes: {} total ({} distinct groups):", total_unk, unk.len());
            for (word, count) in unk.into_iter().take(40) {
                println!("  {count:>7}x  {word:#010x}");
            }
        }
    }
    Ok(())
}

fn cmd_compile(args: &[String]) -> Result<(), String> {
    let input = Path::new(args.first().ok_or("compile requires <macho>")?);
    let mut output: Option<PathBuf> = None;
    let mut pref = ArchPreference::Auto;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" if i + 1 < args.len() => {
                output = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--arch" if i + 1 < args.len() => {
                pref = parse_arch(&args[i + 1]);
                i += 2;
            }
            other if other.starts_with("--arch=") => {
                pref = parse_arch(&other["--arch=".len()..]);
                i += 1;
            }
            _ => i += 1,
        }
    }
    let out_path = output.ok_or("compile requires -o <out.aot.elf>")?;
    let bytes = fs::read(input).map_err(|e| e.to_string())?;
    let tel = TelemetrySink::new();
    let (elf, summary) = compile_macho_to_elf(&bytes, pref, &tel)?;
    if let Some(p) = out_path.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    fs::write(&out_path, &elf).map_err(|e| e.to_string())?;
    println!(
        "Compiled {} ({}) -> {} ({:.2} MiB) in {:.2} ms | insns={} decoded={} unknown={} branches={} stubs={} imports={} rebases={}",
        input.display(),
        summary.source_arch.as_str(),
        out_path.display(),
        summary.output_elf_bytes as f64 / (1024.0 * 1024.0),
        summary.compile_ms,
        summary.insns_total,
        summary.insns_decoded,
        summary.insns_unknown,
        summary.direct_branches_patched,
        summary.stub_calls_bound,
        summary.imports_prebound,
        summary.rebases_flattened
    );
    Ok(())
}

fn default_desktop_dir() -> PathBuf {
    let base = env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".local/share")
        });
    base.join("applications")
}

fn default_icons_dir() -> PathBuf {
    let base = env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".local/share")
        });
    base.join("osmund/mac-icons")
}

fn legacy_icons_dir() -> PathBuf {
    let base = env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".local/share")
        });
    base.join("obuntu/mac-icons")
}

fn default_swift_runtime_dir() -> PathBuf {
    let base = env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".local/share")
        });
    base.join("osmund/mac-aot/swift")
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if meta.is_symlink() {
        let target = fs::read_link(src).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, dst).map_err(|e| e.to_string());
        #[cfg(windows)]
        {
            if target.is_dir() {
                return std::os::windows::fs::symlink_dir(&target, dst)
                    .or_else(|_| copy_dir_recursive(src, dst).map_err(std::io::Error::other))
                    .map_err(|e| e.to_string());
            }
            return std::os::windows::fs::symlink_file(&target, dst)
                .or_else(|_| fs::copy(src, dst).map(|_| ()))
                .map_err(|e| e.to_string());
        }
    }
    if meta.is_dir() {
        fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        for entry in fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
            copy_dir_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
    } else {
        fs::copy(src, dst).map_err(|e| format!("{} -> {}: {e}", src.display(), dst.display()))?;
    }
    Ok(())
}

fn move_bundle_to_apps(src: &Path, apps_root: &Path) -> Result<PathBuf, String> {
    let file_name = src.file_name().ok_or_else(|| format!("invalid app path: {}", src.display()))?;
    let dst = apps_root.join(file_name);
    if fs::canonicalize(src).ok() == fs::canonicalize(&dst).ok() {
        return Ok(dst);
    }
    fs::create_dir_all(apps_root).map_err(|e| e.to_string())?;
    let backup = dst.with_extension("app.old");
    let _ = fs::remove_dir_all(&backup);
    let had_existing = dst.exists();
    if had_existing {
        fs::rename(&dst, &backup).map_err(|e| format!("backup existing {}: {e}", dst.display()))?;
    }
    let moved = fs::rename(src, &dst).or_else(|_| copy_dir_recursive(src, &dst));
    if let Err(e) = moved {
        if had_existing {
            let _ = fs::rename(&backup, &dst);
        }
        return Err(e);
    }
    let _ = fs::remove_dir_all(&backup);
    Ok(dst)
}

fn find_matching_mac_icon(bundle_name: &str) -> Option<PathBuf> {
    let lower = bundle_name.to_ascii_lowercase();
    let slug = lower.split_whitespace().last().unwrap_or(&lower);
    let cands = [lower.replace(' ', "-"), lower.replace(' ', ""), slug.to_owned()];
    for icons_dir in [default_icons_dir(), legacy_icons_dir()] {
        for cand in &cands {
            let p = icons_dir.join(format!("{cand}.png"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub(crate) fn sanitize_path_component(raw: &str, fallback: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    while s.starts_with('.') {
        s.remove(0);
    }
    if s.is_empty() || s == "." || s == ".." {
        fallback.to_owned()
    } else {
        s
    }
}

pub(crate) fn safe_cache_child(base: &Path, raw: &str, fallback: &str) -> Result<PathBuf, String> {
    let clean = sanitize_path_component(raw, fallback);
    let mut comps = Path::new(&clean).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => {
            let joined = base.join(&clean);
            if !joined.starts_with(base) {
                return Err(format!("refusing path outside cache directory: {raw}"));
            }
            Ok(joined)
        }
        _ => Err(format!("refusing unsafe cache path component: {raw}")),
    }
}

fn move_dir_replace(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let backup = dst.with_file_name(format!(
        "{}.old",
        dst.file_name().and_then(|s| s.to_str()).unwrap_or("pkg")
    ));
    let _ = fs::remove_dir_all(&backup);
    let had_existing = dst.exists();
    if had_existing {
        fs::rename(dst, &backup).map_err(|e| format!("backup existing {}: {e}", dst.display()))?;
    }
    let moved = fs::rename(src, dst).or_else(|_| copy_dir_recursive(src, dst));
    if let Err(e) = moved {
        if had_existing {
            let _ = fs::rename(&backup, dst);
        }
        return Err(e);
    }
    let _ = fs::remove_dir_all(&backup);
    Ok(())
}

fn strip_archive_suffixes(file_name: &str) -> &str {
    for suffix in [
        ".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst", ".tgz", ".txz", ".tbz2", ".zip", ".pkg",
        ".dmg", ".tar",
    ] {
        if let Some(stem) = file_name.strip_suffix(suffix) {
            if !stem.is_empty() {
                return stem;
            }
        }
    }
    file_name
}

fn is_homebrew_bottle_dir(dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if matches!(
        name,
        "bin" | "sbin" | "lib" | "lib64" | "libexec" | "include" | "share" | "etc" | "usr" | "opt"
            | "var" | "Applications" | "Library" | "System"
    ) {
        return false;
    }
    let Ok(children) = fs::read_dir(dir) else {
        return false;
    };
    for child in children.filter_map(Result::ok) {
        let p = child.path();
        if !fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        if p.join("INSTALL_RECEIPT.json").is_file()
            || p.join("bin").is_dir()
            || p.join("lib").is_dir()
            || p.join("libexec").is_dir()
            || p.join("include").is_dir()
            || p.join("share").is_dir()
        {
            return true;
        }
    }
    false
}

/// Move an extracted CLI tool / Homebrew bottle tree from a temporary staging folder into a
/// permanent per-package directory under `cellar_dir` (`<cache>/Cellar/<pkg>`), replacing any
/// previous version of that package as a whole while keeping sibling dependencies intact.
fn persist_bottle_to_cellar(
    staging_dir: &Path,
    source: &Path,
    cellar_dir: &Path,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let entries: Vec<_> = fs::read_dir(staging_dir)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .filter(|e| e.file_name() != ".DS_Store")
        .collect();
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    fs::create_dir_all(cellar_dir).map_err(|e| e.to_string())?;
    let mut remaps = Vec::new();
    if entries.len() == 1
        && fs::symlink_metadata(entries[0].path()).is_ok_and(|m| m.is_dir())
        && is_homebrew_bottle_dir(&entries[0].path())
    {
        let src_path = entries[0].path();
        let raw_name = entries[0].file_name();
        let name = raw_name.to_string_lossy();
        let dst_path = safe_cache_child(cellar_dir, &name, "pkg")?;
        move_dir_replace(&src_path, &dst_path)?;
        remaps.push((src_path, dst_path));
    } else {
        let file_name = source
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("pkg");
        let raw_stem = strip_archive_suffixes(file_name);
        let dst_path = safe_cache_child(cellar_dir, raw_stem, "pkg")?;
        move_dir_replace(staging_dir, &dst_path)?;
        remaps.push((staging_dir.to_path_buf(), dst_path));
    }
    Ok(remaps)
}

fn remap_staged_path(path: &Path, remaps: &[(PathBuf, PathBuf)]) -> PathBuf {
    for (old_prefix, new_prefix) in remaps {
        if let Ok(rel) = path.strip_prefix(old_prefix) {
            return new_prefix.join(rel);
        }
    }
    path.to_path_buf()
}

pub(crate) struct StagingGuard(pub(crate) PathBuf);
impl Drop for StagingGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn install_source(
    source: &Path,
    pref: ArchPreference,
    cache_dir: &Path,
    desktop_dir: Option<&Path>,
) -> Result<Vec<PathBuf>, String> {
    static STAGING_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tel = TelemetrySink::new();
    let seq = STAGING_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let staging_guard = StagingGuard(cache_dir.join(format!(
        "staging-{}-{stamp}-{seq}",
        std::process::id()
    )));
    let _ = fs::remove_dir_all(&staging_guard.0);
    let extracted = extract_package(source, &staging_guard.0)?;
    println!(
        "Package {} ({}) -> {} .app bundle(s), {} standalone Mach-O(s)",
        source.display(),
        extracted.format.as_str(),
        extracted.discovered_apps.len(),
        extracted.discovered_machos.len()
    );

    let self_exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("obuntu-mac-aot"));
    let apps_root = default_mac_apps_dir();
    let mut installed_apps = Vec::new();

    for app in &extracted.discovered_apps {
        let final_app = if extracted.format == PackageFormat::AppBundle {
            app.clone()
        } else {
            move_bundle_to_apps(app, &apps_root)?
        };
        let insp = inspect_app_bundle(&final_app).map_err(|e| e.to_string())?;
        let safe_id = sanitize_path_component(&insp.bundle_id, "unknown.app");
        let app_cache_dir = safe_cache_child(cache_dir, &safe_id, "unknown.app")?;
        fs::create_dir_all(&app_cache_dir).map_err(|e| e.to_string())?;

        // 1. Pre-index Info.plist + nibs + Assets.car + frameworks into zero-copy bundle.omc
        let cache_bytes = BundleCacheWriter::from_inspection(&insp).finish();
        let omc_path = app_cache_dir.join("bundle.omc");
        fs::write(&omc_path, &cache_bytes).map_err(|e| e.to_string())?;

        // 2. AOT-compile main Mach-O executable into native Linux ELF64
        let macho_bytes = fs::read(&insp.main_executable).map_err(|e| e.to_string())?;
        let (elf_bytes, summary) = compile_macho_to_elf(&macho_bytes, pref, &tel)?;
        let safe_exec = sanitize_path_component(&insp.executable_name, "app");
        let elf_path = app_cache_dir.join(format!("{safe_exec}.{}.aot.elf", summary.source_arch.as_str()));
        fs::write(&elf_path, &elf_bytes).map_err(|e| e.to_string())?;

        let ls_cat = insp.plist_strings.get("LSApplicationCategoryType").map(String::as_str);
        let categories = xdg_categories_from_apple(ls_cat, &insp.bundle_id);

        println!(
            "Installed {} ({}) [{}] -> {} | ELF {:.2} MiB ({:.2} ms), category {}",
            insp.bundle_name,
            insp.bundle_id,
            summary.source_arch.as_str(),
            final_app.display(),
            summary.output_elf_bytes as f64 / (1024.0 * 1024.0),
            summary.compile_ms,
            categories
        );

        if let Some(ddir) = desktop_dir {
            let icon_out = default_icons_dir().join(format!("{safe_id}.png"));
            let icon_file = insp.plist_strings.get("CFBundleIconFile").map(String::as_str);
            let icon = extract_bundle_icon_png(&final_app, icon_file, &icon_out)
                .or_else(|| find_matching_mac_icon(&insp.bundle_name));
            let desktop = write_app_desktop_entry_with_category(
                ddir,
                &insp.bundle_id,
                &insp.bundle_name,
                &self_exe,
                &final_app,
                summary.source_arch.as_str(),
                icon.as_deref(),
                categories,
            )?;
            let _ = std::process::Command::new("update-desktop-database")
                .arg(ddir)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            println!("  Launcher: {}", desktop.display());
        }
        installed_apps.push(final_app);
    }

    let bottle_remaps = if extracted.format != PackageFormat::AppBundle
        && extracted.format != PackageFormat::MachO
        && (extracted.discovered_apps.is_empty() || !extracted.discovered_machos.is_empty())
    {
        let cellar = cache_dir.join("Cellar");
        let remaps = persist_bottle_to_cellar(&staging_guard.0, source, &cellar)?;
        for (_, dst) in &remaps {
            println!("Installed package tree -> {}", dst.display());
        }
        remaps
    } else {
        Vec::new()
    };

    for macho in &extracted.discovered_machos {
        let macho = remap_staged_path(macho, &bottle_remaps);
        let raw_stem = macho.file_name().and_then(|s| s.to_str()).unwrap_or("binary");
        let stem = sanitize_path_component(raw_stem, "binary");
        let bytes = fs::read(&macho).map_err(|e| e.to_string())?;
        let (elf_bytes, summary) = compile_macho_to_elf(&bytes, pref, &tel)?;
        let out_dir = cache_dir.join("bin");
        fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
        let elf_path = out_dir.join(format!("{stem}.{}.aot.elf", summary.source_arch.as_str()));
        fs::write(&elf_path, &elf_bytes).map_err(|e| e.to_string())?;
        println!(
            "Installed Mach-O {} [{}] -> {} ({:.2} ms)",
            stem,
            summary.source_arch.as_str(),
            elf_path.display(),
            summary.compile_ms
        );
    }

    Ok(installed_apps)
}

fn cmd_install(args: &[String]) -> Result<(), String> {
    let src = Path::new(args.first().ok_or("install requires <source>")?);
    let mut pref = ArchPreference::Auto;
    let mut cache_dir = default_cache_dir();
    let mut desktop_dir: Option<PathBuf> = Some(default_desktop_dir());
    let mut open_after = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--arch" if i + 1 < args.len() => { pref = parse_arch(&args[i + 1]); i += 2; }
            other if other.starts_with("--arch=") => { pref = parse_arch(&other["--arch=".len()..]); i += 1; }
            "--cache-dir" if i + 1 < args.len() => { cache_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--desktop-dir" | "--apps-dir" if i + 1 < args.len() => { desktop_dir = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--no-desktop" => { desktop_dir = None; i += 1; }
            "--open" => { open_after = true; i += 1; }
            _ => i += 1,
        }
    }
    let apps = install_source(src, pref, &cache_dir, desktop_dir.as_deref())?;
    if open_after {
        if let Some(first_app) = apps.first() {
            let mut exec_args = vec![first_app.to_string_lossy().into_owned()];
            if pref != ArchPreference::Auto {
                exec_args.push("--arch".into());
                exec_args.push(match pref {
                    ArchPreference::Arm64 => "arm64".into(),
                    ArchPreference::X86_64 => "x86_64".into(),
                    ArchPreference::Auto => "auto".into(),
                });
            }
            return cmd_exec(&exec_args);
        }
    }
    Ok(())
}

fn cmd_open(args: &[String]) -> Result<(), String> {
    let target = Path::new(args.first().ok_or("open requires <app|dmg|pkg|zip|macho>")?);
    match detect_format(target) {
        PackageFormat::Dmg | PackageFormat::Pkg | PackageFormat::Zip | PackageFormat::Tar => {
            let mut install_args = vec![target.to_string_lossy().into_owned(), "--open".into()];
            install_args.extend_from_slice(&args[1..]);
            cmd_install(&install_args)
        }
        _ => cmd_exec(args),
    }
}

const SWIFT_RUNTIME_DYLIBS: &[&str] = &[
    "libswiftCore.dylib",
    "libswift_Concurrency.dylib",
    "libswift_StringProcessing.dylib",
    "libswift_RegexParser.dylib",
    "libswift_Differentiation.dylib",
    "libswiftDistributed.dylib",
    "libswiftObservation.dylib",
    "libswiftRegexBuilder.dylib",
    "libswiftSynchronization.dylib",
    "libswift_Builtin_float.dylib",
    "libswift_Volatile.dylib",
];

const SWIFT_6_2_PKG_URL: &str =
    "https://download.swift.org/swift-6.2-release/xcode/swift-6.2-RELEASE/swift-6.2-RELEASE-osx.pkg";

fn find_files_recursive(root: &Path, names: &[&str], out: &mut std::collections::HashMap<String, PathBuf>) {
    let Ok(rd) = fs::read_dir(root) else { return };
    for ent in rd.flatten() {
        let p = ent.path();
        if let Ok(meta) = fs::symlink_metadata(&p) {
            if meta.is_dir() {
                find_files_recursive(&p, names, out);
            } else if meta.is_file() {
                if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                    if names.contains(&fname) {
                        // Prefer macosx/usr/lib/swift dylibs over ios/tvos/watchos slices.
                        let is_macos = p.to_string_lossy().contains("macosx");
                        if !out.contains_key(fname) || is_macos {
                            out.insert(fname.to_owned(), p);
                        }
                    }
                }
            }
        }
    }
}

fn cmd_setup_swift(args: &[String]) -> Result<(), String> {
    let mut from: Option<PathBuf> = None;
    let mut dest = default_swift_runtime_dir();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--from" if i + 1 < args.len() => { from = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--dest" if i + 1 < args.len() => { dest = PathBuf::from(&args[i + 1]); i += 2; }
            _ => i += 1,
        }
    }
    fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;

    let src_dir = match from {
        Some(ref p) if p.is_dir() => {
            if p.join("lib").is_dir() { p.join("lib") } else { p.clone() }
        }
        Some(ref pkg_path) => {
            let work = default_cache_dir().join("swift-pkg-extract");
            let _ = fs::remove_dir_all(&work);
            extract_package(pkg_path, &work)?;
            work
        }
        None => {
            let work = default_cache_dir().join("swift-pkg-download");
            fs::create_dir_all(&work).map_err(|e| e.to_string())?;
            let pkg_path = work.join("swift-6.2-RELEASE-osx.pkg");
            if !pkg_path.is_file() {
                println!("Downloading official open-source Swift 6.2 runtime (Apache-2.0 WITH Swift-exception)...");
                println!("  URL: {SWIFT_6_2_PKG_URL}");
                let status = std::process::Command::new("curl")
                    .args(["-fL", "--proto", "=https", "--proto-redir", "=https", "--tlsv1.2", "--retry", "3", "-o"])
                    .arg(&pkg_path)
                    .arg(SWIFT_6_2_PKG_URL)
                    .status()
                    .map_err(|e| format!("failed to run curl: {e}"))?;
                if !status.success() {
                    let _ = fs::remove_file(&pkg_path);
                    return Err(format!("Swift 6.2 download failed (exit {:?})", status.code()));
                }
            }
            let unpacked = work.join("unpacked");
            let _ = fs::remove_dir_all(&unpacked);
            extract_package(&pkg_path, &unpacked)?;
            unpacked
        }
    };

    let mut found = std::collections::HashMap::new();
    find_files_recursive(&src_dir, SWIFT_RUNTIME_DYLIBS, &mut found);
    if !found.contains_key("libswiftCore.dylib") {
        return Err(format!("libswiftCore.dylib not found under {}", src_dir.display()));
    }

    let mut installed = 0usize;
    for &name in SWIFT_RUNTIME_DYLIBS {
        if let Some(src_file) = found.get(name) {
            let dst_file = dest.join(name);
            fs::copy(src_file, &dst_file)
                .map_err(|e| format!("copy {} -> {}: {e}", src_file.display(), dst_file.display()))?;
            installed += 1;
        }
    }
    let span_link = dest.join("libswiftCompatibilitySpan.dylib");
    let _ = fs::remove_file(&span_link);
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink("libswiftCore.dylib", &span_link);

    // Copy Apache-2.0 LICENSE-SWIFT.txt alongside when present in source root.
    if let Some(parent) = src_dir.parent() {
        let lic = parent.join("LICENSE-SWIFT.txt");
        if lic.is_file() {
            let _ = fs::copy(&lic, dest.join("LICENSE-SWIFT.txt"));
        }
    }

    println!(
        "Installed {installed} Swift 6.2 runtime dylibs (Apache-2.0 WITH Swift-exception) to {}",
        dest.display()
    );
    Ok(())
}

fn cmd_brew(args: &[String]) -> Result<(), String> {
    let args = if args.first().map(|s| s.as_str()) == Some("install") { &args[1..] } else { args };
    let token = args.first().ok_or("brew requires <cask-or-formula>")?;
    let mut pref = ArchPreference::Auto;
    let mut cache_dir = default_cache_dir();
    let mut desktop_dir: Option<PathBuf> = None;
    let mut dry_run = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--arch" if i + 1 < args.len() => { pref = parse_arch(&args[i + 1]); i += 2; }
            other if other.starts_with("--arch=") => { pref = parse_arch(&other["--arch=".len()..]); i += 1; }
            "--cache-dir" if i + 1 < args.len() => { cache_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--desktop-dir" | "--apps-dir" if i + 1 < args.len() => { desktop_dir = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--dry-run" => { dry_run = true; i += 1; }
            _ => i += 1,
        }
    }

    let prefer_arm64 = pref == ArchPreference::Arm64;
    let spec = fetch_brew_spec(token, prefer_arm64)?;
    println!(
        "Homebrew {:?}: {} ({}) v{}\n  URL: {}\n  SHA256: {:?}\n  Artifacts: {:?}\n  Dependencies: {:?}",
        spec.kind, spec.name, spec.token, spec.version, spec.download_url, spec.sha256, spec.artifacts, spec.dependencies
    );
    if dry_run {
        return Ok(());
    }
    let dl_dir = cache_dir.join("downloads");
    // Recursively download & extract formula bottle dependencies first (e.g., oniguruma for jq)
    for dep in &spec.dependencies {
        if let Ok(dep_spec) = fetch_brew_spec(dep, prefer_arm64) {
            println!("  Installing Homebrew dependency: {} v{}", dep_spec.token, dep_spec.version);
            if let Ok(dep_art) = download_brew_artifact(&dep_spec, &dl_dir) {
                let _ = install_source(&dep_art, pref, &cache_dir, None);
            }
        }
    }
    let artifact = download_brew_artifact(&spec, &dl_dir)?;
    let _ = install_source(&artifact, pref, &cache_dir, desktop_dir.as_deref())?;
    Ok(())
}

/// Whether an argument is a link: a scheme, then a colon.
fn is_link(a: &str) -> bool {
    a.split_once(':').is_some_and(|(s, _)| s.len() > 1 && s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
}
fn to_open(a: &str) -> bool {
    !a.starts_with('-') && (is_link(a) || Path::new(a).exists())
}

fn cmd_exec(args: &[String]) -> Result<(), String> {
    let target = Path::new(args.first().ok_or("exec requires <macho-or-app>")?);
    let mut pref = ArchPreference::Auto;
    let mut lib_dirs = Vec::<PathBuf>::new();
    let mut verbose = false;
    let mut link_only = false;
    let mut prog_args = Vec::<String>::new();
    // What comes after `--` is for the program as it is.
    let mut plain = usize::MAX;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--" => {
                plain = prog_args.len();
                prog_args.extend_from_slice(&args[i + 1..]);
                break;
            }
            "--arch" if i + 1 < args.len() => { pref = parse_arch(&args[i + 1]); i += 2; }
            other if other.starts_with("--arch=") => { pref = parse_arch(&other["--arch=".len()..]); i += 1; }
            "--lib-dir" if i + 1 < args.len() => { lib_dirs.push(PathBuf::from(&args[i + 1])); i += 2; }
            "--verbose" | "-v" => { verbose = true; i += 1; }
            "--link-only" => { link_only = true; verbose = true; i += 1; }
            other => { prog_args.push(other.to_owned()); i += 1; }
        }
    }

    let fmt = detect_format(target);
    let is_app = fmt == PackageFormat::AppBundle || fmt == PackageFormat::Ipa;
    let macho_path = if fmt == PackageFormat::AppBundle {
        let insp = inspect_app_bundle(target).map_err(|e| e.to_string())?;
        insp.main_executable
    } else if fmt == PackageFormat::Ipa {
        let stem = target
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("ios-app");
        let stage = default_cache_dir().join("ipa-stage").join(stem);
        let _ = fs::remove_dir_all(&stage);
        let extracted = extract_package(target, &stage)?;
        let app_bundle = extracted
            .discovered_apps
            .first()
            .ok_or_else(|| format!("no .app bundle found inside {}", target.display()))?;
        let insp = inspect_app_bundle(app_bundle).map_err(|e| e.to_string())?;
        insp.main_executable
    } else {
        target.to_path_buf()
    };
    if !link_only {
        obuntu_abi_darwin::tidy::begin();
        identity::adopt(&macho_path);
    }
    // On a Mac an app is told of the files and links it is to open; they are not arguments.
    if is_app {
        let (open, rest) = prog_args.into_iter().enumerate().partition::<Vec<_>, _>(|(i, a)| *i < plain && to_open(a));
        prog_args = rest.into_iter().map(|a| a.1).collect();
        let whole = |a: String| if is_link(&a) { a } else { std::path::absolute(&a).map_or(a, |p| p.to_string_lossy().into_owned()) };
        obuntu_bridge_appkit::documents::open_at_start(open.into_iter().map(|a| whole(a.1)).collect());
    }
    // Apps start in `/`, as launchd starts them on macOS: an app that treats "the current
    // directory" as its own scratch space must never be pointed at the user's files.
    // Command-line Mach-O tools keep the caller's directory.
    let macho_path = if is_app && !link_only {
        let abs = std::fs::canonicalize(&macho_path).map_err(|e| format!("{}: {e}", macho_path.display()))?;
        for dir in lib_dirs.iter_mut() {
            if let Ok(d) = std::fs::canonicalize(&*dir) {
                *dir = d;
            }
        }
        #[cfg(unix)]
        std::env::set_current_dir("/").map_err(|e| format!("chdir /: {e}"))?;
        abs
    } else {
        macho_path
    };

    #[cfg(target_os = "windows")]
    if !link_only {
        use obuntu_platform_windows::macho_exec::{HostAbiHooks, HostSymbolKind};

        fn classify_win_host_symbol(raw: &str) -> HostSymbolKind {
            if raw.starts_with("_OBJC_CLASS_$_")
                || raw.starts_with("_OBJC_METACLASS_$_")
                || raw.starts_with("_OBJC_EHTYPE_$_")
                || raw.starts_with("_OBJC_IVAR_$_")
                || raw.starts_with("_kCF")
                || raw.starts_with("_kCG")
                || raw.starts_with("_kCT")
                || raw.starts_with("_kUT")
                || raw.starts_with("_kSec")
                || raw.starts_with("_kCV")
                || raw.starts_with("_kCM")
                || raw.starts_with("_kCI")
                || raw.starts_with("_kCA")
                || raw.starts_with("_kMTL")
                || raw.starts_with("_kIO")
                || raw.starts_with("_kAudio")
                || raw.starts_with("_kAX")
                || raw.starts_with("__dispatch_source_type_")
                || matches!(
                    raw,
                    "__NSConcreteGlobalBlock"
                        | "__NSConcreteStackBlock"
                        | "__NSConcreteMallocBlock"
                        | "___CFConstantStringClassReference"
                        | "_NSApp"
                        | "_NSAppKitVersionNumber"
                        | "_NSFoundationVersionNumber"
                        | "__dispatch_main_q"
                        | "__dispatch_queue_attr_concurrent"
                        | "___os_log_default"
                        | "_optarg"
                        | "_optind"
                        | "_opterr"
                        | "_optopt"
                )
            {
                return HostSymbolKind::Data;
            }
            if (raw.starts_with("_NS") || raw.starts_with("_UI"))
                && (raw.ends_with("AttributeName")
                    || raw.ends_with("Notification")
                    || raw.ends_with("RunLoopMode")
                    || raw.ends_with("PasteboardType")
                    || raw.ends_with("ErrorDomain")
                    || raw.ends_with("Exception")
                    || raw.ends_with("ColorSpace")
                    || raw.ends_with("Key"))
            {
                return HostSymbolKind::Data;
            }
            if raw.starts_with("_$s") || raw.starts_with("$s") {
                return HostSymbolKind::SysV64Fn;
            }
            HostSymbolKind::Win64Fn
        }

        fn ensure_win_abi_init() {
            static ONCE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            ONCE.get_or_init(|| {
                let _ = abi_host::symbol_table();
                let _ = obuntu_bridge_appkit::init_appkit_classes();
            });
        }

        fn win_resolve_host_symbol(sym: &str) -> Option<(usize, HostSymbolKind)> {
            ensure_win_abi_init();
            abi_host::resolve_symbol(sym).map(|addr| (addr, classify_win_host_symbol(sym)))
        }

        fn win_init_runtime() {
            // Lazy: initialized on first host ABI symbol lookup or ObjC image registration
            // so pure-POSIX macOS CLI binaries pay 0 ms for AppKit/Metal/Foundation init.
        }

        fn win_register_objc_image(
            lo: usize,
            hi: usize,
            secs: &[(String, String, u64, u64)],
            img_path: &Path,
        ) {
            ensure_win_abi_init();
            let path_str = img_path.display().to_string();
            obuntu_abi_objc::introspection::register_image_path(lo, hi, &path_str);
            let mapped: Vec<obuntu_abi_objc::macho_init::MachoSection> = secs
                .iter()
                .map(|(seg, sec, addr, size)| obuntu_abi_objc::macho_init::MachoSection {
                    segname: seg.clone(),
                    sectname: sec.clone(),
                    addr: *addr as usize,
                    size: *size as usize,
                })
                .collect();
            let _ = obuntu_abi_objc::macho_init::register_macho_objc_sections(lo, hi, &mapped);
        }

        extern "C-unwind" fn win_objc_msg_send_stret(
            sret: *mut std::ffi::c_void,
            target: *mut std::ffi::c_void,
            sel: *const std::ffi::c_char,
            a0: usize,
            a1: usize,
            a2: usize,
        ) -> *mut std::ffi::c_void {
            let f: extern "C-unwind" fn(
                *mut std::ffi::c_void,
                *mut std::ffi::c_void,
                *const std::ffi::c_char,
                usize,
                usize,
                usize,
            ) -> *mut std::ffi::c_void = unsafe {
                std::mem::transmute(obuntu_abi_objc::dispatch::objc_msgSend_stret_x64_trampoline as *const ())
            };
            f(sret, target, sel, a0, a1, a2)
        }

        extern "C-unwind" fn win_objc_msg_send_fpret(
            target: *mut std::ffi::c_void,
            sel: *const std::ffi::c_char,
            a0: usize,
            a1: usize,
            a2: usize,
            a3: usize,
        ) -> f64 {
            let f: extern "C-unwind" fn(
                *mut std::ffi::c_void,
                *const std::ffi::c_char,
                usize,
                usize,
                usize,
                usize,
            ) -> f64 = unsafe {
                std::mem::transmute(obuntu_abi_objc::dispatch::objc_msgSend_fpret_x64_trampoline as *const ())
            };
            f(target, sel, a0, a1, a2, a3)
        }

        extern "C-unwind" fn win_objc_msg_send_super(
            sup: *const std::ffi::c_void,
            sel: *const std::ffi::c_char,
            a0: usize,
            a1: usize,
            a2: usize,
            a3: usize,
        ) -> *mut std::ffi::c_void {
            obuntu_abi_objc::dispatch::objc_msgSendSuper(
                sup as *const obuntu_abi_objc::runtime::ObjcSuper,
                sel,
                a0,
                a1,
                a2,
                a3,
            )
        }

        extern "C-unwind" fn win_objc_msg_send_super2(
            sup: *const std::ffi::c_void,
            sel: *const std::ffi::c_char,
            a0: usize,
            a1: usize,
            a2: usize,
            a3: usize,
        ) -> *mut std::ffi::c_void {
            obuntu_abi_objc::dispatch::objc_msgSendSuper2(
                sup as *const obuntu_abi_objc::runtime::ObjcSuper,
                sel,
                a0,
                a1,
                a2,
                a3,
            )
        }

        extern "C-unwind" fn win_objc_msg_send_super_stret(
            sret: *mut std::ffi::c_void,
            sup: *const std::ffi::c_void,
            sel: *const std::ffi::c_char,
            a0: usize,
            a1: usize,
            a2: usize,
        ) -> *mut std::ffi::c_void {
            obuntu_abi_objc::dispatch::objc_msgSendSuper_stret(
                sret,
                sup as *const obuntu_abi_objc::runtime::ObjcSuper,
                sel,
                a0,
                a1,
                a2,
            )
        }

        extern "C-unwind" fn win_objc_msg_send_super2_stret(
            sret: *mut std::ffi::c_void,
            sup: *const std::ffi::c_void,
            sel: *const std::ffi::c_char,
            a0: usize,
            a1: usize,
            a2: usize,
        ) -> *mut std::ffi::c_void {
            obuntu_abi_objc::dispatch::objc_msgSendSuper2_stret(
                sret,
                sup as *const obuntu_abi_objc::runtime::ObjcSuper,
                sel,
                a0,
                a1,
                a2,
            )
        }

        let hooks = HostAbiHooks {
            resolve_symbol: win_resolve_host_symbol,
            init_runtime: win_init_runtime,
            register_objc_image: win_register_objc_image,
            register_guest_imp_hook: obuntu_abi_objc::dispatch::register_guest_imp_hook,
            set_objc_fp_args: obuntu_abi_objc::dispatch::set_app_msg_fp_and_rect_with_stack,
            objc_msg_send: obuntu_abi_objc::dispatch::objc_msgSend,
            objc_msg_send_stret: win_objc_msg_send_stret,
            objc_msg_send_fpret: win_objc_msg_send_fpret,
            objc_msg_send_super: win_objc_msg_send_super,
            objc_msg_send_super2: win_objc_msg_send_super2,
            objc_msg_send_super_stret: win_objc_msg_send_super_stret,
            objc_msg_send_super2_stret: win_objc_msg_send_super2_stret,
            sel_register_name: obuntu_abi_objc::selector::intern_sel,
            set_guest_c_invoker: obuntu_abi_darwin::guest_call::set_guest_c_invoker,
            set_guest_c_fp_invoker: obuntu_abi_darwin::guest_call::set_guest_c_fp_invoker,
        };
        let code = obuntu_platform_windows::macho_exec::run_macho_binary_with_hooks(
            &macho_path,
            &prog_args,
            pref,
            Some(hooks),
        )?;
        std::process::exit(code);
    }

    let tel = TelemetrySink::counting();
    let prog = load_macho_program(&macho_path, pref, &lib_dirs, &tel)?;
    if verbose {
        eprintln!(
            "[obuntu-mac-aot] Linked {} ({}) | images={} binds={}/{} rebases={} ({:.2} ms)",
            macho_path.display(),
            prog.arch.as_str(),
            prog.loaded_images,
            prog.total_binds_resolved,
            prog.total_binds_resolved + prog.total_binds_unresolved,
            prog.rebases_applied,
            prog.load_ms
        );
        if !prog.unresolved_symbols.is_empty() {
            let limit = if link_only { prog.unresolved_symbols.len() } else { 20 };
            eprintln!("[obuntu-mac-aot] Unresolved ({}):", prog.unresolved_symbols.len());
            for s in &prog.unresolved_symbols[..prog.unresolved_symbols.len().min(limit)] {
                eprintln!("  - {s}");
            }
        }
    }
    if link_only {
        return Ok(());
    }
    let code = prog.run_main(&prog_args)?;
    // Keep guest Mach-O images mapped while process exit runs guest `__cxa_atexit` destructors!
    std::mem::forget(prog);
    obuntu_abi_darwin::signals::end(code);
}

fn cmd_run(args: &[String]) -> Result<(), String> {
    let mut elf_path: Option<PathBuf> = None;
    let mut cache_path: Option<PathBuf> = None;
    let mut telemetry_out: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--elf" if i + 1 < args.len() => { elf_path = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--cache" if i + 1 < args.len() => { cache_path = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--telemetry-json" if i + 1 < args.len() => { telemetry_out = Some(PathBuf::from(&args[i + 1])); i += 2; }
            _ => i += 1,
        }
    }
    let elf_p = elf_path.ok_or("run requires --elf <path.aot.elf>")?;
    let tel = if telemetry_out.is_some() {
        TelemetrySink::new()
    } else {
        TelemetrySink::counting()
    };

    if let Some(cp) = cache_path {
        let _t = tel.start_phase("runtime", "load_bundle_cache");
        let raw = fs::read(&cp).map_err(|e| e.to_string())?;
        let reader = BundleCacheReader::from_bytes(&raw).map_err(|e| e.to_string())?;
        println!(
            "Loaded bundle cache: {} ({} entries)",
            reader.get("bundle.name").unwrap_or("unknown"),
            reader.entry_count()
        );
    }

    let loaded = LoadedAotImage::load_from_file(&elf_p, &tel)?;
    println!(
        "Loaded {} ELF ({:.2} us): text={} bytes, GOT={}/{} resolved, rebases={}",
        loaded.report.arch.as_str(),
        loaded.report.load_us,
        loaded.report.text_bytes,
        loaded.report.imports_resolved,
        loaded.report.imports_resolved + loaded.report.imports_unresolved,
        loaded.report.rebases_applied
    );

    let exit_val = match loaded.meta.arch() {
        obuntu_macho::Arch::Arm64 => loaded.execute_arm64(&[])?,
        obuntu_macho::Arch::X86_64 => loaded.execute_x64(0, 0)?,
    };
    println!("Exit value: {exit_val}");

    if let Some(out) = telemetry_out {
        fs::write(&out, tel.snapshot().to_json()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn cmd_bench(args: &[String]) -> Result<(), String> {
    let mut targets = Vec::new();
    let mut pref = ArchPreference::Auto;
    let mut cache_dir = default_cache_dir().join("bench");
    let mut json_out: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--arch" if i + 1 < args.len() => { pref = parse_arch(&args[i + 1]); i += 2; }
            other if other.starts_with("--arch=") => { pref = parse_arch(&other["--arch=".len()..]); i += 1; }
            "--cache-dir" if i + 1 < args.len() => { cache_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--json" if i + 1 < args.len() => { json_out = Some(PathBuf::from(&args[i + 1])); i += 2; }
            other => { targets.push(PathBuf::from(other)); i += 1; }
        }
    }
    if targets.is_empty() {
        return Err("bench requires one or more .app or Mach-O paths".into());
    }
    fs::create_dir_all(&cache_dir).map_err(|e| e.to_string())?;
    let tel = if json_out.is_some() {
        TelemetrySink::new()
    } else {
        TelemetrySink::counting()
    };

    println!(
        "{:<22} {:<7} {:>9} {:>9} {:>10} {:>8} {:>9} {:>10} {:>9}",
        "App / Binary", "Arch", "In(MiB)", "ELF(MiB)", "AOT(ms)", "Decode%", "Cache(us)", "Load(us)", "RSS(MiB)"
    );
    println!("{}", "-".repeat(102));

    for target in &targets {
        let fmt = detect_format(target);
        let (label, macho_path, omc_bytes) = if fmt == PackageFormat::AppBundle {
            let insp = inspect_app_bundle(target).map_err(|e| e.to_string())?;
            let omc = BundleCacheWriter::from_inspection(&insp).finish();
            (insp.bundle_name, insp.main_executable, Some(omc))
        } else {
            let lbl = target.file_name().and_then(|s| s.to_str()).unwrap_or("bin").to_owned();
            (lbl, target.clone(), None)
        };

        let bytes = fs::read(&macho_path).map_err(|e| e.to_string())?;
        let (elf, sum) = match compile_macho_to_elf(&bytes, pref, &tel) {
            Ok(v) => v,
            Err(e) => {
                println!("{:<22} SKIPPED ({e})", label);
                continue;
            }
        };

        let cache_us = if let Some(ref omc) = omc_bytes {
            let t0 = Instant::now();
            let r = BundleCacheReader::from_bytes(omc).map_err(|e| e.to_string())?;
            std::hint::black_box(r.get("bundle.id"));
            std::hint::black_box(r.get("bundle.executable"));
            t0.elapsed().as_nanos() as f64 / 1_000.0
        } else {
            0.0
        };

        let elf_file = cache_dir.join(format!("{}.{}.aot.elf", label.replace(' ', "_"), sum.source_arch.as_str()));
        fs::write(&elf_file, &elf).map_err(|e| e.to_string())?;
        drop(elf);
        drop(bytes);

        let loaded = LoadedAotImage::load_from_file(&elf_file, &tel)?;
        let mem = sample_process_memory();
        let decode_pct = if sum.insns_total > 0 {
            (sum.insns_decoded as f64 / sum.insns_total as f64) * 100.0
        } else {
            100.0
        };

        println!(
            "{:<22} {:<7} {:>9.2} {:>9.2} {:>10.2} {:>7.2}% {:>9.2} {:>10.1} {:>9.1}",
            &label[..label.len().min(22)],
            sum.source_arch.as_str(),
            sum.input_bytes as f64 / (1024.0 * 1024.0),
            sum.output_elf_bytes as f64 / (1024.0 * 1024.0),
            sum.compile_ms,
            decode_pct,
            cache_us,
            loaded.report.load_us,
            mem.rss_kib as f64 / 1024.0,
        );
    }

    if let Some(out) = json_out {
        fs::write(&out, tel.snapshot().to_json()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_cache_child_blocks_traversal_and_absolute_bundle_ids() {
        let base = Path::new("/tmp/obuntu-cache-root");
        for bad in ["../../etc/cron.d", "/tmp/outside", "..", ".", ".../escape", ""] {
            let p = safe_cache_child(base, bad, "unknown.app").expect("sanitized");
            assert!(p.starts_with(base), "escaped base for {bad}: {}", p.display());
            assert_eq!(p.parent(), Some(base), "nested path for {bad}: {}", p.display());
        }
        let ok = safe_cache_child(base, "com.example.MyApp-1", "unknown.app").unwrap();
        assert_eq!(ok, base.join("com.example.MyApp-1"));
    }

    #[test]
    fn staging_guard_cleans_up_temp_directory() {
        let tmp = env::temp_dir().join(format!("obuntu-staging-guard-{}", std::process::id()));
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("stale"), b"old").unwrap();
        {
            let _g = StagingGuard(tmp.clone());
            assert!(tmp.is_dir());
        }
        assert!(!tmp.exists());
    }

    #[test]
    fn persist_bottle_to_cellar_replaces_versions_and_keeps_siblings() {
        let tmp = env::temp_dir().join(format!("obuntu-cellar-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let cellar = tmp.join("Cellar");
        let s1 = tmp.join("stage1");
        let s_dep = tmp.join("stage_dep");
        let s2 = tmp.join("stage2");

        // Install dependency bottle (library-only) + tool v1.0
        fs::create_dir_all(s_dep.join("oniguruma/6.9/lib")).unwrap();
        fs::write(s_dep.join("oniguruma/6.9/lib/libonig.dylib"), b"dep").unwrap();
        persist_bottle_to_cellar(&s_dep, Path::new("oniguruma.tar.gz"), &cellar).unwrap();

        fs::create_dir_all(s1.join("jq/1.0/bin")).unwrap();
        fs::write(s1.join("jq/1.0/bin/jq"), b"v1").unwrap();
        fs::write(s1.join("jq/1.0/old.txt"), b"stale").unwrap();
        let r1 = persist_bottle_to_cellar(&s1, Path::new("jq.tar.gz"), &cellar).unwrap();
        assert_eq!(remap_staged_path(&s1.join("jq/1.0/bin/jq"), &r1), cellar.join("jq/1.0/bin/jq"));
        assert!(cellar.join("jq/1.0/old.txt").is_file());

        // Re-install tool v2.0 -> replaces jq as a whole while keeping oniguruma intact
        fs::create_dir_all(s2.join("jq/2.0/bin")).unwrap();
        fs::write(s2.join("jq/2.0/bin/jq"), b"v2").unwrap();
        persist_bottle_to_cellar(&s2, Path::new("jq.tar.gz"), &cellar).unwrap();
        assert!(!cellar.join("jq/1.0").exists());
        assert_eq!(fs::read(cellar.join("jq/2.0/bin/jq")).unwrap(), b"v2");
        assert_eq!(fs::read(cellar.join("oniguruma/6.9/lib/libonig.dylib")).unwrap(), b"dep");

        // Two generic archives with top-level bin/ and lib/ stay isolated under their own package dirs
        let sa = tmp.join("stage_a");
        let sb = tmp.join("stage_b");
        fs::create_dir_all(sa.join("bin")).unwrap();
        fs::create_dir_all(sa.join("lib")).unwrap();
        fs::write(sa.join("bin/tool_a"), b"a").unwrap();
        fs::create_dir_all(sb.join("bin")).unwrap();
        fs::create_dir_all(sb.join("lib")).unwrap();
        fs::write(sb.join("bin/tool_b"), b"b").unwrap();
        persist_bottle_to_cellar(&sa, Path::new("tool-a-1.0.tar.gz"), &cellar).unwrap();
        persist_bottle_to_cellar(&sb, Path::new("tool-b-1.0.tar.gz"), &cellar).unwrap();
        assert_eq!(fs::read(cellar.join("tool-a-1.0/bin/tool_a")).unwrap(), b"a");
        assert_eq!(fs::read(cellar.join("tool-b-1.0/bin/tool_b")).unwrap(), b"b");
        assert!(!cellar.join("bin").exists());
        let _ = fs::remove_dir_all(&tmp);
    }
}
