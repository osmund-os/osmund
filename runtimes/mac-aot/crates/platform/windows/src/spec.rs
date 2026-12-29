//! Portable Windows ABI constants, UTF-16 wire encoding, Credential Manager target formatting,
//! and Vulkan/DXGI/WASAPI GUID definitions testable on both Linux and Windows hosts.

/// Standard Windows COM GUID (`#[repr(C)]` 16-byte layout).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl Guid {
    pub const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self { data1, data2, data3, data4 }
    }
}

/// `CLSID_MMDeviceEnumerator` (`{BCDE0395-E52F-467C-8E3D-C4579291692E}`).
pub const CLSID_MM_DEVICE_ENUMERATOR: Guid =
    Guid::new(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
/// `IID_IMMDeviceEnumerator` (`{A95664D2-9614-4F35-A746-DE8DB63617E6}`).
pub const IID_IMM_DEVICE_ENUMERATOR: Guid =
    Guid::new(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
/// `IID_IAudioClient` (`{1CB9AD4C-DBFA-4C32-B178-C2F568A703B2}`).
pub const IID_IAUDIO_CLIENT: Guid =
    Guid::new(0x1CB9AD4C, 0xDBFA, 0x4C32, [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2]);
/// `IID_IAudioRenderClient` (`{F294ACFC-3146-4483-A7BF-ADDCA7C260E2}`).
pub const IID_IAUDIO_RENDER_CLIENT: Guid =
    Guid::new(0xF294ACFC, 0x3146, 0x4483, [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2]);
/// `IID_ISimpleAudioVolume` (`{87CE5498-68D6-44E5-9215-6DA47EF883D8}`).
pub const IID_ISIMPLE_AUDIO_VOLUME: Guid =
    Guid::new(0x87CE5498, 0x68D6, 0x44E5, [0x92, 0x15, 0x6D, 0xA4, 0x7E, 0xF8, 0x83, 0xD8]);
/// `IID_IDXGIFactory1` (`{770AAE78-F26F-4DBA-A829-253C83D1B387}`).
pub const IID_IDXGIFACTORY1: Guid =
    Guid::new(0x770AAE78, 0xF26F, 0x4DBA, [0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87]);
/// `IID_IDCompositionDevice` (`{C37EA93A-E7AA-450D-B16F-9746CB0407F3}`).
pub const IID_IDCOMPOSITION_DEVICE: Guid =
    Guid::new(0xC37EA93A, 0xE7AA, 0x450D, [0xB1, 0x6F, 0x97, 0x46, 0xCB, 0x04, 0x07, 0xF3]);

/// Encode a UTF-8 string into a NUL-terminated UTF-16LE buffer for Win32 `*W` APIs.
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Decode a UTF-16 slice (stopping at the first NUL) into a Rust `String`.
pub fn from_wide(wide: &[u16]) -> String {
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// Format a Windows Named Pipe path for Mach IPC / `bootstrapd` channels.
pub fn named_pipe_path(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    format!(r"\\.\pipe\obuntu-mac-{safe}")
}

/// Format a Windows Credential Manager target name for macOS Keychain items.
pub fn credential_target(service: &str, account: &str) -> String {
    format!("obuntu-mac:{service}:{account}")
}

/// Parse a Windows Credential Manager target name back into `(service, account)`.
pub fn parse_credential_target(target: &str) -> Option<(&str, &str)> {
    let rest = target.strip_prefix("obuntu-mac:")?;
    rest.rsplit_once(':')
}

/// Required Windows Vulkan 1.3 instance extensions for zero-copy Win32/DWM presentation.
pub const WINDOWS_VULKAN_EXTENSIONS: &[&str] = &["VK_KHR_surface", "VK_KHR_win32_surface"];

/// Native calling convention used by the Windows host backend.
pub const WINDOWS_HOST_ABI: obuntu_platform::HostAbi = obuntu_platform::HostAbi::Win64;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_string_roundtrip_handles_ascii_and_unicode() {
        let s = "Obuntu Mac AOT — 日本語 🍎";
        let w = to_wide(s);
        assert_eq!(*w.last().unwrap(), 0);
        assert_eq!(from_wide(&w), s);
    }

    #[test]
    fn named_pipe_and_credential_target_format_cleanly() {
        assert_eq!(named_pipe_path("com.apple.windowserver/0"), r"\\.\pipe\obuntu-mac-com.apple.windowserver_0");
        let t = credential_target("com.example.app", "jordan@obuntu");
        assert_eq!(t, "obuntu-mac:com.example.app:jordan@obuntu");
        assert_eq!(parse_credential_target(&t), Some(("com.example.app", "jordan@obuntu")));
    }

    #[test]
    fn com_guids_have_exact_16_byte_abi_layout() {
        assert_eq!(std::mem::size_of::<Guid>(), 16);
        assert_eq!(CLSID_MM_DEVICE_ENUMERATOR.data1, 0xBCDE0395);
        assert_eq!(IID_IAUDIO_CLIENT.data1, 0x1CB9AD4C);
    }
}
