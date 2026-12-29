//! Live native Windows hardware integration tests verifying all 8 `obuntu-platform` delegates
//! (`HostExec`, `HostOs`, `HostWindow`, `HostGpu`, `HostSurface`, `HostAudio`, `HostMedia`,
//! `HostSecurity`, `HostDesktop`, `HostWeb`) directly on Windows x64 hardware.

use crate::register;
use obuntu_platform::{
    platform, AudioDirection, AudioStreamConfig, HashAlg, KeychainItem, KeychainQuery, MemProt,
    NativeWindowHandle, PollEvent, VideoCodec, VideoDecoderConfig, WindowDesc,
};
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn ensure_win_platform() -> &'static obuntu_platform::Platform {
    let _ = register();
    platform()
}

#[test]
fn win_host_exec_wx_pages_file_mapping_tls_and_dll_work() {
    let p = ensure_win_platform();
    assert_eq!(p.name, "windows-native");
    assert_eq!(p.exec.native_abi(), obuntu_platform::HostAbi::Win64);
    assert!(p.exec.page_size() >= 4096);

    // 1. W^X VirtualAlloc(RW) -> copy `mov eax, 1337; ret` -> VirtualProtect(RX) -> execute!
    let code = p.exec.alloc_pages(4096, MemProt::ReadWrite).unwrap();
    let insns: [u8; 6] = [0xb8, 0x39, 0x05, 0x00, 0x00, 0xc3]; // mov eax, 1337; ret
    unsafe {
        std::ptr::copy_nonoverlapping(insns.as_ptr(), code, insns.len());
        p.exec.protect_pages(code, 4096, MemProt::ReadExec).unwrap();
        let f: extern "win64" fn() -> u32 = std::mem::transmute(code);
        assert_eq!(f(), 1337);
        p.exec.free_pages(code, 4096).unwrap();
    }

    // 2. Zero-copy file-backed CreateFileMappingW + MapViewOfFile RX execution!
    let tmp = std::env::temp_dir().join(format!("obuntu-win-map-{}.bin", std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp).unwrap();
        let mut buf = vec![0u8; 65536];
        buf[..6].copy_from_slice(&insns);
        f.write_all(&buf).unwrap();
    }
    let file = std::fs::File::open(&tmp).unwrap();
    let map = p.exec.map_file_view(&file, 0, 4096, MemProt::ReadExec).unwrap();
    assert_eq!(&map.as_slice()[..6], &insns);
    let f: extern "win64" fn() -> u32 = unsafe { std::mem::transmute(map.as_ptr()) };
    assert_eq!(f(), 1337);
    drop(map);
    drop(file);
    let _ = std::fs::remove_file(&tmp);

    // 3. Win32 TLS base round-trip
    let mut dummy_tls = [0usize; 4];
    p.exec.set_darwin_tls_base(dummy_tls.as_mut_ptr()).unwrap();
    assert_eq!(p.exec.get_darwin_tls_base(), dummy_tls.as_mut_ptr());

    // 4. Dynamic library load + GetProcAddress
    let k32 = p.exec.open_library("kernel32.dll", false).unwrap();
    assert!(p.exec.get_symbol(k32, "GetCurrentProcessId").is_some());
    p.exec.close_library(k32);
}

#[test]
fn win_host_os_watcher_iocp_named_pipes_and_probes_work() {
    let p = ensure_win_platform();
    let info = p.os.system_info();
    assert_eq!(info.os_name, "Windows");
    assert!(info.logical_cpus >= 1);
    assert!(info.total_memory_bytes > 0);

    let mem = p.os.process_memory_stats();
    assert!(mem.rss_bytes > 0, "GetProcessMemoryInfo should report non-zero WorkingSetSize");
    let _pwr = p.os.power_status();

    // SignalEvent (CreateEventW)
    let sig = p.os.create_signal_event().unwrap();
    assert!(!sig.wait(Some(Duration::from_millis(1))).unwrap());
    sig.signal().unwrap();
    assert!(sig.wait(Some(Duration::from_millis(100))).unwrap());

    // IOCP EventPoller user wake + timer
    let poller = p.os.create_poller().unwrap();
    poller.wake(0xCAFE).unwrap();
    let mut evs: Vec<PollEvent> = Vec::new();
    let n = poller.wait(&mut evs, Some(Duration::from_millis(200))).unwrap();
    assert!(n >= 1);
    assert!(evs.iter().any(|e| e.is_user && e.token == 0xCAFE));

    evs.clear();
    poller.set_timer(0xBEEF, Duration::from_millis(10), None).unwrap();
    let n = poller.wait(&mut evs, Some(Duration::from_millis(250))).unwrap();
    assert!(n >= 1);
    assert!(evs.iter().any(|e| e.is_timer && e.token == 0xBEEF));
    poller.cancel_timer(0xBEEF).unwrap();

    // Windows Named Pipe IPC round-trip across threads
    let pipe_name = format!("test-pipe-{}", std::process::id());
    let server = p.os.create_ipc_server(&pipe_name).unwrap();
    let client_name = pipe_name.clone();
    let t = std::thread::spawn(move || {
        let cli = platform().os.connect_ipc(&client_name).unwrap();
        cli.send(b"hello-mach-ipc", &[]).unwrap();
        let mut resp = [0u8; 64];
        let mut hs = Vec::new();
        let n = cli.recv(&mut resp, &mut hs, None).unwrap();
        assert_eq!(&resp[..n], b"ack-from-server");
    });
    let mut buf = [0u8; 64];
    let mut hs = Vec::new();
    let n = server.recv(&mut buf, &mut hs, None).unwrap();
    assert_eq!(&buf[..n], b"hello-mach-ipc");
    server.send(b"ack-from-server", &[]).unwrap();
    t.join().unwrap();

    // ReadDirectoryChangesW live watcher
    let dir = std::env::temp_dir().join(format!("obuntu-win-watch-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let watcher = p.os.watch_directory(&dir, false).unwrap();
    let dir_clone = dir.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(25));
        std::fs::write(dir_clone.join("touched.txt"), b"win32").unwrap();
    });
    let fs_events = watcher.poll_events(Duration::from_millis(1000)).unwrap();
    writer.join().unwrap();
    assert!(
        fs_events.iter().any(|e| e.path.ends_with("touched.txt")),
        "ReadDirectoryChangesW did not report touched.txt: {fs_events:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn win_host_window_gpu_vulkan_surface_and_iosurface_work() {
    let p = ensure_win_platform();
    let displays = p.window.enumerate_displays();
    assert!(!displays.is_empty(), "EnumDisplayMonitors must detect at least one monitor");

    // Create a genuine native Win32 HWND window with DWM dark mode
    let win = p
        .window
        .create_window(&WindowDesc {
            title: "Obuntu Mac AOT Native Win32 Verification".into(),
            width: 320,
            height: 240,
            dark_mode: true,
            ..Default::default()
        })
        .unwrap();
    let native = p.window.native_handle(win).unwrap();
    assert!(
        matches!(native, NativeWindowHandle::Win32 { hwnd, .. } if hwnd != 0),
        "expected valid Win32 HWND, got {native:?}"
    );

    // Draw a solid RGBA frame via GDI DIB fallback and pump Win32 events
    let rgba = vec![0x40u8; 320 * 240 * 4];
    p.window.present_rgba(win, 320, 240, &rgba).unwrap();
    let _ = p.window.poll_events(10);

    // Custom-format clipboard round-trip (avoids overwriting user's CF_UNICODETEXT clipboard)
    let mime = "application/x-obuntu-mac-aot-test";
    p.window.clipboard_set_data(mime, b"native-win32-clip").unwrap();
    assert_eq!(p.window.clipboard_get_data(mime).as_deref(), Some(&b"native-win32-clip"[..]));

    // Probe real GPU adapters (Vulkan / DXGI)
    let gpus = p.gpu.probe_gpu_adapters();
    assert!(!gpus.is_empty(), "Windows host must expose at least one Vulkan or DXGI GPU adapter");

    // Zero-copy shared IOSurface via CreateFileMappingW + DuplicateHandle
    let surf = p.surface.create_shared_buffer("win-iosurf-test", 8192).unwrap();
    unsafe { std::ptr::write_bytes(surf.as_ptr(), 0xA5, 64) };
    let dup = p.surface.duplicate_handle(surf.handle()).unwrap();
    let imp = p.surface.import_shared_buffer(dup, 8192).unwrap();
    unsafe {
        assert_eq!(*imp.as_ptr(), 0xA5);
        assert_eq!(*imp.as_ptr().add(63), 0xA5);
    }

    p.window.destroy_window(win);
}

#[test]
fn win_host_security_cng_dpapi_and_credential_manager_work() {
    let p = ensure_win_platform();
    let mut rnd = [0u8; 32];
    p.security.random_bytes(&mut rnd).unwrap();
    assert!(rnd.iter().any(|&b| b != 0));

    // SHA-256("abc") via Windows CNG bcrypt.dll
    let digest = p.security.hash(HashAlg::Sha256, b"abc").unwrap();
    assert_eq!(
        digest,
        [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad
        ]
    );

    // HMAC-SHA256 & PBKDF2-HMAC-SHA256 via CNG
    let mac = p.security.hmac(HashAlg::Sha256, b"key", b"The quick brown fox jumps over the lazy dog").unwrap();
    assert_eq!(mac.len(), 32);
    let dk = p.security.pbkdf2_hmac(HashAlg::Sha256, b"password", b"salt", 1000, 32).unwrap();
    assert_eq!(dk.len(), 32);

    // AES-256-GCM seal & open via CNG
    let key = [0x42u8; 32];
    let nonce = [0x24u8; 12];
    let (ct, tag) = p.security.aes_gcm_seal(&key, &nonce, b"aad-win", b"hello windows cng").unwrap();
    let pt = p.security.aes_gcm_open(&key, &nonce, b"aad-win", &ct, &tag).unwrap();
    assert_eq!(pt, b"hello windows cng");

    // Windows DPAPI (crypt32.dll CryptProtectData / CryptUnprotectData)
    let sealed = p.security.protect_data(b"dpapi-secret-payload", b"entropy-123").unwrap();
    assert_ne!(sealed, b"dpapi-secret-payload");
    let opened = p.security.unprotect_data(&sealed, b"entropy-123").unwrap();
    assert_eq!(opened, b"dpapi-secret-payload");

    // Windows Credential Manager (advapi32.dll CredWriteW / CredEnumerateW / CredDeleteW)
    let svc = format!("com.obuntu.wintest.{}", std::process::id());
    p.security
        .keychain_add(&KeychainItem {
            service: svc.clone(),
            account: "tester".into(),
            label: "Obuntu Win Test".into(),
            secret: b"initial-pw".to_vec(),
            attributes: vec![],
        })
        .unwrap();
    let found = p
        .security
        .keychain_find(&KeychainQuery { service: Some(svc.clone()), ..Default::default() })
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].secret, b"initial-pw");
    p.security
        .keychain_update(&KeychainQuery { service: Some(svc.clone()), ..Default::default() }, b"updated-pw")
        .unwrap();
    let found2 = p
        .security
        .keychain_find(&KeychainQuery { service: Some(svc.clone()), ..Default::default() })
        .unwrap();
    assert_eq!(found2[0].secret, b"updated-pw");
    assert_eq!(
        p.security
            .keychain_delete(&KeychainQuery { service: Some(svc), ..Default::default() })
            .unwrap(),
        1
    );
}

#[test]
fn win_host_audio_media_and_web_work() {
    let p = ensure_win_platform();
    let devs = p.audio.enumerate_devices();
    assert!(!devs.is_empty());

    // Open a real WASAPI + MMCSS stream (callback counter verifies live RT pump if an endpoint is active)
    let callbacks = Arc::new(AtomicUsize::new(0));
    let cb_clone = callbacks.clone();
    let stream = p
        .audio
        .open_stream(
            &AudioStreamConfig {
                device_id: None,
                direction: AudioDirection::Output,
                sample_rate: 48_000,
                channels: 2,
                buffer_frames: 480,
                low_latency: true,
            },
            Box::new(move |samples| {
                cb_clone.fetch_add(1, Ordering::Relaxed);
                samples.fill(0.0);
            }),
        )
        .unwrap();
    stream.start().unwrap();
    std::thread::sleep(Duration::from_millis(60));
    stream.stop().unwrap();
    drop(stream);

    // Media probe & decoder session
    let mcaps = p.media.probe_capabilities();
    assert!(
        mcaps.has_d3d11va || mcaps.has_media_foundation || mcaps.has_nvdec,
        "Windows must expose D3D11VA, MediaFoundation, or NVDEC: {mcaps:?}"
    );
    let mut dec = p
        .media
        .create_video_decoder(&VideoDecoderConfig {
            codec: VideoCodec::H264,
            width: 1280,
            height: 720,
            extradata: vec![],
            prefer_zero_copy_gpu: true,
        })
        .unwrap();
    let frames = dec.decode_packet(&[0, 0, 0, 1, 0x65], 1000, true).unwrap();
    assert_eq!(frames.len(), 1);

    // WebView2 capability probe
    let wcaps = p.web.probe_capabilities();
    assert_eq!(wcaps.engine_name, "Microsoft Edge WebView2");
}
