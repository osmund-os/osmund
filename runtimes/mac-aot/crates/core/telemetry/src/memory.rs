//! Cross-platform process memory footprint sampler (`/proc/self/smaps_rollup` on Linux,
//! `HostOs::process_memory_stats()` via `obuntu-platform` on Windows and other hosts).

#[cfg(target_os = "linux")]
use std::fs;

#[derive(Debug, Clone, Copy, Default)]
pub struct MemorySnapshot {
    pub rss_kib: u64,
    pub pss_kib: u64,
    pub private_dirty_kib: u64,
    pub shared_clean_kib: u64,
    pub vm_size_kib: u64,
    pub vm_peak_kib: u64,
}

#[cfg(target_os = "linux")]
fn parse_kib_field(content: &str, key: &str) -> u64 {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            if let Some(num) = rest.split_whitespace().next() {
                if let Ok(v) = num.parse::<u64>() {
                    return v;
                }
            }
        }
    }
    0
}

/// Sample current process RSS, PSS, private dirty, shared clean, and VmSize/VmPeak (KiB).
pub fn sample_process_memory() -> MemorySnapshot {
    let mut snap = MemorySnapshot::default();
    #[cfg(target_os = "linux")]
    {
        if let Ok(status) = fs::read_to_string("/proc/self/status") {
            snap.rss_kib = parse_kib_field(&status, "VmRSS:");
            snap.vm_size_kib = parse_kib_field(&status, "VmSize:");
            snap.vm_peak_kib = parse_kib_field(&status, "VmPeak:");
        }
        if let Ok(smaps) = fs::read_to_string("/proc/self/smaps_rollup") {
            let smaps_rss = parse_kib_field(&smaps, "Rss:");
            if smaps_rss > 0 {
                snap.rss_kib = smaps_rss;
            }
            snap.pss_kib = parse_kib_field(&smaps, "Pss:");
            snap.private_dirty_kib = parse_kib_field(&smaps, "Private_Dirty:");
            snap.shared_clean_kib = parse_kib_field(&smaps, "Shared_Clean:");
        }
    }
    if snap.rss_kib == 0 {
        if let Some(p) = obuntu_platform::try_platform() {
            let m = p.os.process_memory_stats();
            snap.rss_kib = m.rss_bytes / 1024;
            snap.private_dirty_kib = m.private_bytes / 1024;
            snap.vm_size_kib = m.virtual_bytes / 1024;
        }
    }
    #[cfg(windows)]
    if snap.rss_kib == 0 {
        #[repr(C)]
        #[derive(Default)]
        struct ProcessMemoryCountersEx {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
            private_usage: usize,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn K32GetProcessMemoryInfo(
                process: *mut std::ffi::c_void,
                ppsmem_counters: *mut ProcessMemoryCountersEx,
                cb: u32,
            ) -> i32;
        }
        let mut pmc = ProcessMemoryCountersEx {
            cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
            ..Default::default()
        };
        if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) } != 0 {
            snap.rss_kib = (pmc.working_set_size as u64) / 1024;
            snap.private_dirty_kib = (pmc.private_usage as u64) / 1024;
            snap.vm_size_kib = (pmc.pagefile_usage as u64) / 1024;
            snap.vm_peak_kib = (pmc.peak_pagefile_usage as u64) / 1024;
        }
    }
    snap
}
