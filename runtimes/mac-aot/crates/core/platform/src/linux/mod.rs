//! Native Linux platform backend assembling all 8 host delegates.

pub mod audio;
pub mod desktop;
pub mod exec;
pub mod gpu;
pub mod media;
pub mod os;
pub mod security;
pub mod window;

use crate::registry::{
    Platform, StaticAudio, StaticDesktop, StaticExec, StaticGpu, StaticMedia, StaticOs,
    StaticSecurity, StaticSurface, StaticWeb, StaticWindow,
};

/// Build the complete native Linux `Platform` static backend bundle (zero `dyn`).
pub fn native_platform() -> Platform {
    Platform {
        name: "linux-obuntu",
        exec: StaticExec(exec::LinuxExec::new()),
        os: StaticOs(os::LinuxOs::new()),
        window: StaticWindow(window::LinuxWindow::new()),
        gpu: StaticGpu(gpu::LinuxGpu::new()),
        surface: StaticSurface(gpu::LinuxSurface::new()),
        audio: StaticAudio(audio::LinuxAudio::new()),
        media: StaticMedia(media::LinuxMedia::new()),
        security: StaticSecurity(security::LinuxSecurity::new()),
        desktop: StaticDesktop(desktop::LinuxDesktop::new()),
        web: StaticWeb(desktop::LinuxWeb::new()),
    }
}

#[cfg(test)]
mod tests {
    use crate::exec::{HostAbi, MemProt};
    use crate::os::{FsEventKind, PollEvent};
    use crate::registry::platform;
    use crate::security::{HashAlg, KeychainItem, KeychainQuery};
    use std::io::Write;
    use std::time::Duration;

    #[test]
    fn host_exec_wx_pages_and_file_mapping_work() {
        let p = platform();
        assert_eq!(p.exec.native_abi(), HostAbi::SysV64);
        assert!(p.exec.page_size() >= 4096);

        // Allocate RW page, write `mov eax, 42; ret`, flip to RX (W^X), execute!
        let code = p.exec.alloc_pages(4096, MemProt::ReadWrite).unwrap();
        let insns: [u8; 6] = [0xb8, 42, 0, 0, 0, 0xc3];
        unsafe {
            std::ptr::copy_nonoverlapping(insns.as_ptr(), code, insns.len());
            p.exec.protect_pages(code, 4096, MemProt::ReadExec).unwrap();
            let f: extern "C" fn() -> u32 = std::mem::transmute(code);
            assert_eq!(f(), 42);
            p.exec.free_pages(code, 4096).unwrap();
        }

        // Zero-copy file mapping test
        let tmp = std::env::temp_dir().join(format!("obuntu-plat-map-{}.bin", std::process::id()));
        {
            let mut f = std::fs::File::create(&tmp).unwrap();
            let mut data = vec![0u8; 4096];
            data[..6].copy_from_slice(&insns);
            f.write_all(&data).unwrap();
        }
        let file = std::fs::File::open(&tmp).unwrap();
        let mapping = p.exec.map_file_view(&file, 0, 4096, MemProt::ReadExec).unwrap();
        assert_eq!(&mapping.as_slice()[..6], &insns);
        let f: extern "C" fn() -> u32 = unsafe { std::mem::transmute(mapping.as_ptr()) };
        assert_eq!(f(), 42);
        drop(mapping);
        let _ = std::fs::remove_file(&tmp);

        // Dynamic library loading
        let libm = p.exec.open_library("libm.so.6", false).unwrap();
        assert!(p.exec.get_symbol(libm, "cos").is_some());
        p.exec.close_library(libm);
    }

    #[test]
    fn host_os_watcher_poller_signal_and_probes_work() {
        let p = platform();
        let info = p.os.system_info();
        assert_eq!(info.os_name, "Linux");
        assert!(info.logical_cpus >= 1);
        assert!(info.total_memory_bytes > 0);

        let mem = p.os.process_memory_stats();
        assert!(mem.rss_bytes > 0);
        let _pwr = p.os.power_status();

        // SignalEvent
        let sig = p.os.create_signal_event().unwrap();
        assert!(!sig.wait(Some(Duration::from_millis(1))).unwrap());
        sig.signal().unwrap();
        assert!(sig.wait(Some(Duration::from_millis(50))).unwrap());

        // EventPoller wake + timer
        let poller = p.os.create_poller().unwrap();
        poller.wake(0x1234).unwrap();
        let mut events: Vec<PollEvent> = Vec::new();
        let n = poller.wait(&mut events, Some(Duration::from_millis(100))).unwrap();
        assert!(n >= 1);
        assert!(events.iter().any(|e| e.is_user && e.token == 0x1234));

        events.clear();
        poller.set_timer(0x5678, Duration::from_millis(5), None).unwrap();
        let n = poller.wait(&mut events, Some(Duration::from_millis(200))).unwrap();
        assert!(n >= 1);
        assert!(events.iter().any(|e| e.is_timer && e.token == 0x5678));
        poller.cancel_timer(0x5678).unwrap();

        // inotify FsWatcher
        let dir = std::env::temp_dir().join(format!("obuntu-plat-watch-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let watcher = p.os.watch_directory(&dir, false).unwrap();
        let fpath = dir.join("hello.txt");
        std::fs::write(&fpath, b"hi").unwrap();
        let fs_events = watcher.poll_events(Duration::from_millis(200)).unwrap();
        assert!(
            fs_events.iter().any(|e| e.path == fpath && matches!(e.kind, FsEventKind::Created | FsEventKind::Modified)),
            "expected Created/Modified event for {}, got {fs_events:?}",
            fpath.display()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_surface_shared_memory_and_gpu_probe_work() {
        let p = platform();
        assert_eq!(p.gpu.vulkan_library_name(), "libvulkan.so.1");
        assert!(p.gpu.required_instance_extensions().contains(&"VK_KHR_wayland_surface"));

        let buf = p.surface.create_shared_buffer("test-iosurf", 8192).unwrap();
        assert_eq!(buf.len(), 8192);
        unsafe {
            std::ptr::write_bytes(buf.as_ptr(), 0x5A, 64);
        }
        let dup = p.surface.duplicate_handle(buf.handle()).unwrap();
        let imported = p.surface.import_shared_buffer(dup, 8192).unwrap();
        unsafe {
            assert_eq!(*imported.as_ptr(), 0x5A);
            assert_eq!(*imported.as_ptr().add(63), 0x5A);
        }
    }

    #[test]
    fn host_security_openssl_crypto_and_keychain_work() {
        let p = platform();
        let mut rnd = [0u8; 32];
        p.security.random_bytes(&mut rnd).unwrap();
        assert!(rnd.iter().any(|&b| b != 0));

        // Known SHA-256 test vector: SHA256("abc")
        let digest = p.security.hash(HashAlg::Sha256, b"abc").unwrap();
        assert_eq!(
            digest,
            [
                0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d,
                0xae, 0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10,
                0xff, 0x61, 0xf2, 0x00, 0x15, 0xad
            ]
        );

        let key = [0x11u8; 32];
        let nonce = [0x22u8; 12];
        let (ct, tag) = p.security.aes_gcm_seal(&key, &nonce, b"aad", b"hello native crypto").unwrap();
        let pt = p.security.aes_gcm_open(&key, &nonce, b"aad", &ct, &tag).unwrap();
        assert_eq!(pt, b"hello native crypto");

        let sealed = p.security.protect_data(b"secret-token", b"ctx").unwrap();
        let opened = p.security.unprotect_data(&sealed, b"ctx").unwrap();
        assert_eq!(opened, b"secret-token");

        p.security
            .keychain_add(&KeychainItem {
                service: "com.obuntu.test".into(),
                account: "alice".into(),
                label: "Test".into(),
                secret: b"pw1".to_vec(),
                attributes: vec![],
            })
            .unwrap();
        let found = p
            .security
            .keychain_find(&KeychainQuery { service: Some("com.obuntu.test".into()), ..Default::default() })
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].secret, b"pw1");
        p.security
            .keychain_update(&KeychainQuery { service: Some("com.obuntu.test".into()), ..Default::default() }, b"pw2")
            .unwrap();
        let found2 = p
            .security
            .keychain_find(&KeychainQuery { service: Some("com.obuntu.test".into()), ..Default::default() })
            .unwrap();
        assert_eq!(found2[0].secret, b"pw2");
        assert_eq!(
            p.security
                .keychain_delete(&KeychainQuery { service: Some("com.obuntu.test".into()), ..Default::default() })
                .unwrap(),
            1
        );
    }
}
