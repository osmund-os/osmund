//! Universal Windows Core Runtime uniting PEB/TEB (`gs:` TLS), SEH/VEH (`.pdata` +
//! `sigaction`), Virtual Filesystem (`C:\`, `Z:\`), Windows Registry (`HKLM`/`HKCU`),
//! Kernel Handle Table, API-Set Symbol Registry, and Contiguous VA W^X PE Loader.

/// Declares a function with the native Windows calling convention for the target architecture:
/// `extern "win64"` on `x86_64`, and `extern "C"` (Windows ARM64 AAPCS64) on `aarch64`.
#[macro_export]
macro_rules! win_abi_fn {
    ($(#[$meta:meta])* $vis:vis fn $name:ident ($($arg:ident : $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block) => {
        #[cfg(target_arch = "x86_64")]
        $(#[$meta])*
        $vis extern "win64" fn $name ($($arg : $ty),*) $(-> $ret)? $body

        #[cfg(not(target_arch = "x86_64"))]
        $(#[$meta])*
        $vis extern "C" fn $name ($($arg : $ty),*) $(-> $ret)? $body
    };
}

/// Declares a Windows-ABI function pointer type alias (`extern "win64"` on `x86_64`, `extern "C"` on `aarch64`).
#[macro_export]
macro_rules! win_fn_alias {
    ($vis:vis type $name:ident = fn($($ty:ty),* $(,)?) $(-> $ret:ty)?;) => {
        #[cfg(target_arch = "x86_64")]
        $vis type $name = extern "win64" fn($($ty),*) $(-> $ret)?;
        #[cfg(not(target_arch = "x86_64"))]
        $vis type $name = extern "C" fn($($ty),*) $(-> $ret)?;
    };
}

pub mod apiset;
pub mod cxx_eh;
pub mod handles;
pub mod loader;
pub mod peb_teb;
pub mod registry;
pub mod seh;
pub mod vfs;

use apiset::SymbolRegistry;
use handles::HandleTable;
use loader::{LoadedModule, ModuleLoader};
use peb_teb::{Peb64, PebLdrData, RtlUserProcessParameters};
use registry::RegistryStore;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use vfs::VirtualFs;

pub struct WinRuntime {
    pub pid: u32,
    pub vfs: VirtualFs,
    pub registry: RegistryStore,
    pub handles: HandleTable,
    pub symbols: SymbolRegistry,
    pub loader: Mutex<ModuleLoader>,
    pub command_line_utf8: Mutex<String>,
    pub argv_utf8: Mutex<Vec<String>>,
    pub env_vars: Mutex<Vec<(String, String)>>,
    peb_ptr: usize,
    ldr_ptr: usize,
    _peb_owner: Mutex<(Box<Peb64>, Box<PebLdrData>, Box<RtlUserProcessParameters>)>,
}

unsafe impl Send for WinRuntime {}
unsafe impl Sync for WinRuntime {}

static GLOBAL_RUNTIME: OnceLock<WinRuntime> = OnceLock::new();

impl WinRuntime {
    pub fn init_global(prefix_dir: PathBuf, cmdline: String, argv: Vec<String>) -> &'static Self {
        let rt = GLOBAL_RUNTIME.get_or_init(|| Self::new(prefix_dir, cmdline.clone(), argv.clone()));
        *rt.command_line_utf8.lock().unwrap() = cmdline;
        *rt.argv_utf8.lock().unwrap() = argv;
        rt
    }

    pub fn try_global() -> Option<&'static Self> {
        GLOBAL_RUNTIME.get()
    }

    pub fn global() -> &'static Self {
        GLOBAL_RUNTIME.get_or_init(|| {
            let default_prefix = default_prefix_dir();
            Self::new(default_prefix, "app.exe".to_string(), vec!["app.exe".to_string()])
        })
    }

    pub fn new(prefix_dir: PathBuf, cmdline: String, argv: Vec<String>) -> Self {
        let pid = std::process::id();
        let vfs = VirtualFs::new(prefix_dir.clone());
        let registry = RegistryStore::new(Some(prefix_dir.join("registry.tsv")));

        let mut ldr = Box::new(PebLdrData {
            length: std::mem::size_of::<PebLdrData>() as u32,
            initialized: 1,
            _pad0: [0; 3],
            ss_handle: 0,
            in_load_order_module_list: Default::default(),
            in_memory_order_module_list: Default::default(),
            in_initialization_order_module_list: Default::default(),
        });
        peb_teb::init_list_head(&mut ldr.in_load_order_module_list);
        peb_teb::init_list_head(&mut ldr.in_memory_order_module_list);
        peb_teb::init_list_head(&mut ldr.in_initialization_order_module_list);
        let ldr_ptr = (&*ldr as *const PebLdrData) as usize;

        let params = Box::new(RtlUserProcessParameters {
            maximum_length: std::mem::size_of::<RtlUserProcessParameters>() as u32,
            length: std::mem::size_of::<RtlUserProcessParameters>() as u32,
            flags: 1,
            debug_flags: 0,
            console_handle: 0,
            console_flags: 0,
            _pad0: 0,
            standard_input: 0x10,
            standard_output: 0x14,
            standard_error: 0x18,
            _reserved: [0; 0x28],
            image_path_name: Default::default(),
            command_line: Default::default(),
            environment: 0,
        });
        let params_ptr = (&*params as *const RtlUserProcessParameters) as usize;

        let peb = Peb64::new(0x1_4000_0000, ldr_ptr as u64, params_ptr as u64, 0x0001_0000);
        let peb_ptr = (&*peb as *const Peb64) as usize;

        // Seed standard Windows environment variables
        let mut env_vars = vec![
            ("OS".to_string(), "Windows_NT".to_string()),
            ("PROCESSOR_ARCHITECTURE".to_string(), "AMD64".to_string()),
            ("SYSTEMROOT".to_string(), "C:\\Windows".to_string()),
            ("WINDIR".to_string(), "C:\\Windows".to_string()),
            ("COMSPEC".to_string(), "C:\\Windows\\System32\\cmd.exe".to_string()),
            ("TEMP".to_string(), "C:\\Users\\obuntu\\AppData\\Local\\Temp".to_string()),
            ("TMP".to_string(), "C:\\Users\\obuntu\\AppData\\Local\\Temp".to_string()),
            ("USERPROFILE".to_string(), "C:\\Users\\obuntu".to_string()),
            ("USERNAME".to_string(), "obuntu".to_string()),
            ("COMPUTERNAME".to_string(), "OBUNTU-NATIVE".to_string()),
            ("HOMEDRIVE".to_string(), "C:".to_string()),
            ("HOMEPATH".to_string(), "\\Users\\obuntu".to_string()),
            ("APPDATA".to_string(), "C:\\Users\\obuntu\\AppData\\Roaming".to_string()),
            ("LOCALAPPDATA".to_string(), "C:\\Users\\obuntu\\AppData\\Local".to_string()),
            ("PATH".to_string(), "C:\\Windows\\System32;C:\\Windows".to_string()),
        ];
        // Also propagate safe host env vars if desired
        for (k, v) in std::env::vars() {
            if k.starts_with("OBUNTU_") {
                env_vars.push((k, v));
            }
        }

        Self {
            pid,
            vfs,
            registry,
            handles: HandleTable::new(),
            symbols: SymbolRegistry::new(),
            loader: Mutex::new(ModuleLoader::new()),
            command_line_utf8: Mutex::new(cmdline),
            argv_utf8: Mutex::new(argv),
            env_vars: Mutex::new(env_vars),
            peb_ptr,
            ldr_ptr,
            _peb_owner: Mutex::new((peb, ldr, params)),
        }
    }

    pub fn peb_addr(&self) -> u64 {
        self.peb_ptr as u64
    }

    pub fn peb_ldr_ptr(&self) -> *mut PebLdrData {
        self.ldr_ptr as *mut PebLdrData
    }

    pub fn activate_thread_environment(&self) -> Result<u32, String> {
        seh::install_signal_handlers();
        peb_teb::init_thread_teb(self.peb_addr(), self.pid)
    }

    pub fn load_executable(&self, path: &Path) -> Result<LoadedModule, String> {
        let loaded = self.loader.lock().unwrap().load_pe_file(self, path)?;
        self._peb_owner.lock().unwrap().0.set_image_base(loaded.base as u64);
        Ok(loaded)
    }

    pub fn run_executable(&self, path: &Path) -> Result<i32, String> {
        self.activate_thread_environment()?;
        let loaded = self.load_executable(path)?;
        loader::execute_loaded_module(&loaded)
    }
}

pub fn default_prefix_dir() -> PathBuf {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
            PathBuf::from(home).join(".local/share")
        });
    let osmund = data_home.join("osmund/win-aot/prefixes/default");
    let legacy = data_home.join("obuntu-win-aot/prefixes/default");
    if osmund.exists() || !legacy.exists() {
        osmund
    } else {
        legacy
    }
}
