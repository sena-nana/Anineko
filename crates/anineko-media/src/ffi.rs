//! Dynamic runtime loader and minimal C ABI bindings for `libmpv` 2.x.
//!
//! Compiling and running tests never links against `libmpv` at build time.
//! At runtime on Windows, candidate DLLs (`libmpv-2.dll` and `mpv-2.dll`) are
//! probed in strict order:
//! 1. `LIBMPV_PATH` environment variable (explicit file path or directory override)
//! 2. Executable directory (portable package) and `<exe_dir>\runtime`
//! 3. `%LOCALAPPDATA%\Anineko\runtime\` / `%LOCALAPPDATA%\Anineko\Anineko\runtime\`
//! 4. Standard Windows DLL search (`PATH`, etc.)
//! 5. Common Windows install locations (`Scoop`, `Program Files`, `Chocolatey`, `%LOCALAPPDATA%\Programs\*`)

use std::ffi::{CStr, c_char, c_int, c_ulong, c_void};
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, RwLock};

/// `MPV_RENDER_PARAM_SW_*` was introduced in libmpv client API 2.1 (mpv >= 0.36).
const API_VERSION_MINOR_MIN: u32 = 1;

/// `mpv_render_param_type` subset from `mpv/render.h`.
#[allow(dead_code)]
pub(crate) mod render_param {
    use std::ffi::c_int;

    pub(crate) const TERMINATOR: c_int = 0;
    pub(crate) const API_TYPE: c_int = 1;
    pub(crate) const OPENGL_INIT_PARAMS: c_int = 2;
    pub(crate) const OPENGL_FBO: c_int = 3;
    pub(crate) const FLIP_Y: c_int = 4;
    pub(crate) const NEXT_FRAME_INFO: c_int = 11;
    pub(crate) const BLOCK_FOR_TARGET_TIME: c_int = 12;
    pub(crate) const SKIP_RENDERING: c_int = 13;
    pub(crate) const SW_SIZE: c_int = 17;
    pub(crate) const SW_FORMAT: c_int = 18;
    pub(crate) const SW_STRIDE: c_int = 19;
    pub(crate) const SW_POINTER: c_int = 20;
}

/// `mpv_format` subset from `mpv/client.h`.
#[allow(dead_code)]
pub(crate) mod format {
    use std::ffi::c_int;

    pub(crate) const NONE: c_int = 0;
    pub(crate) const STRING: c_int = 1;
    pub(crate) const FLAG: c_int = 3;
    pub(crate) const INT64: c_int = 4;
    pub(crate) const DOUBLE: c_int = 5;
    pub(crate) const NODE: c_int = 6;
    pub(crate) const NODE_ARRAY: c_int = 7;
    pub(crate) const NODE_MAP: c_int = 8;
    pub(crate) const BYTE_ARRAY: c_int = 9;
}

/// `mpv_event_id` subset from `mpv/client.h`.
#[allow(dead_code)]
pub(crate) mod event_id {
    use std::ffi::c_int;

    pub(crate) const NONE: c_int = 0;
    pub(crate) const SHUTDOWN: c_int = 1;
    pub(crate) const LOG_MESSAGE: c_int = 2;
    pub(crate) const END_FILE: c_int = 7;
    pub(crate) const FILE_LOADED: c_int = 8;
    pub(crate) const PLAYBACK_RESTART: c_int = 21;
    pub(crate) const QUEUE_OVERFLOW: c_int = 24;
}

/// `mpv_end_file_reason` subset from `mpv/client.h`.
#[allow(dead_code)]
pub(crate) mod end_file_reason {
    use std::ffi::c_int;

    pub(crate) const EOF: c_int = 0;
    pub(crate) const STOP: c_int = 2;
    pub(crate) const QUIT: c_int = 3;
    pub(crate) const ERROR: c_int = 4;
    pub(crate) const REDIRECT: c_int = 5;
}

pub(crate) const API_TYPE_SW: &CStr = c"sw";
pub(crate) const API_TYPE_OPENGL: &CStr = c"opengl";
pub(crate) const SW_FORMAT_RGBA: &CStr = c"rgba";
pub(crate) const SW_FORMAT_RGB0: &CStr = c"rgb0";

#[repr(C)]
pub(crate) struct MpvOpenGlInitParams {
    pub(crate) get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    pub(crate) get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub(crate) struct MpvOpenGlFbo {
    pub(crate) fbo: c_int,
    pub(crate) width: c_int,
    pub(crate) height: c_int,
    pub(crate) internal_format: c_int,
}

#[repr(C)]
pub(crate) struct MpvRenderParam {
    pub(crate) kind: c_int,
    pub(crate) data: *mut c_void,
}

const _: () = assert!(size_of::<MpvRenderParam>() == 2 * size_of::<usize>());

impl MpvRenderParam {
    pub(crate) fn of<T>(kind: c_int, value: &mut T) -> Self {
        Self {
            kind,
            data: (value as *mut T).cast::<c_void>(),
        }
    }

    pub(crate) fn of_str(kind: c_int, value: &CStr) -> Self {
        Self {
            kind,
            data: value.as_ptr() as *mut c_void,
        }
    }

    pub(crate) fn terminator() -> Self {
        Self {
            kind: render_param::TERMINATOR,
            data: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
pub(crate) struct MpvEvent {
    pub(crate) event_id: c_int,
    pub(crate) error: c_int,
    pub(crate) reply_userdata: u64,
    pub(crate) data: *mut c_void,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<MpvEvent>() == 24);

#[repr(C)]
pub(crate) struct MpvEventEndFile {
    pub(crate) reason: c_int,
    pub(crate) error: c_int,
    pub(crate) playlist_entry_id: i64,
    pub(crate) playlist_insert_id: i64,
    pub(crate) playlist_insert_num_entries: i64,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct MpvRenderFrameInfo {
    pub(crate) flags: u64,
    pub(crate) target_time: i64,
}

#[repr(C)]
pub(crate) union MpvNodeValue {
    pub(crate) string: *mut c_char,
    pub(crate) flag: c_int,
    pub(crate) int64: i64,
    pub(crate) double: f64,
    pub(crate) list: *mut MpvNodeList,
    pub(crate) ba: *mut MpvByteArray,
}

#[repr(C)]
pub(crate) struct MpvNode {
    pub(crate) u: MpvNodeValue,
    pub(crate) format: c_int,
}

impl MpvNode {
    pub(crate) fn none() -> Self {
        Self {
            u: MpvNodeValue {
                string: std::ptr::null_mut(),
            },
            format: format::NONE,
        }
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<MpvNode>() == 16);

#[repr(C)]
pub(crate) struct MpvNodeList {
    pub(crate) num: c_int,
    pub(crate) values: *mut MpvNode,
    pub(crate) keys: *mut *mut c_char,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<MpvNodeList>() == 24);

#[repr(C)]
pub(crate) struct MpvByteArray {
    pub(crate) data: *mut c_void,
    pub(crate) size: usize,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<MpvByteArray>() == 16);

#[cfg(windows)]
mod loader {
    use std::ffi::{CString, c_char, c_int, c_void};

    unsafe extern "system" {
        fn LoadLibraryExW(filename: *const u16, reserved: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> c_int;
        fn GetLastError() -> u32;
    }

    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;

    fn win32_error_brief(code: u32) -> &'static str {
        match code {
            2 => " (file not found)",
            3 => " (path not found)",
            5 => " (access denied)",
            126 => " (DLL or dependency not found)",
            127 => " (exported symbol not found)",
            193 => " (architecture mismatch 32/64-bit)",
            _ => "",
        }
    }

    #[derive(Debug)]
    pub(crate) struct Library {
        handle: *mut c_void,
    }

    impl Drop for Library {
        fn drop(&mut self) {
            // SAFETY: handle came from LoadLibraryExW and is freed once if symbol checks fail.
            unsafe {
                FreeLibrary(self.handle);
            }
        }
    }

    impl Library {
        pub(crate) fn open(path: &str) -> Result<Self, String> {
            let wide = super::to_wide(path);
            let absolute = std::path::Path::new(path).is_absolute();
            let flags = if absolute {
                LOAD_WITH_ALTERED_SEARCH_PATH
            } else {
                0
            };
            // SAFETY: wide is NUL-terminated UTF-16.
            let handle = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), flags) };
            if handle.is_null() {
                // SAFETY: thread-local error code read.
                let code = unsafe { GetLastError() };
                Err(format!(
                    "{path}: Win32 error {code}{}",
                    win32_error_brief(code)
                ))
            } else {
                Ok(Self { handle })
            }
        }

        pub(crate) fn symbol(&self, name: &str) -> Result<*mut c_void, String> {
            let c_name =
                CString::new(name).map_err(|_| format!("symbol name contains NUL: {name}"))?;
            // SAFETY: handle is valid and c_name is NUL-terminated.
            let ptr = unsafe { GetProcAddress(self.handle, c_name.as_ptr()) };
            if ptr.is_null() {
                // SAFETY: thread-local error code read.
                let code = unsafe { GetLastError() };
                Err(format!(
                    "{name}: Win32 error {code}{}",
                    win32_error_brief(code)
                ))
            } else {
                Ok(ptr)
            }
        }
    }
}

#[cfg(unix)]
mod loader {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};

    const RTLD_NOW: c_int = 2;
    const RTLD_LOCAL: c_int = 0;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
        fn dlerror() -> *mut c_char;
    }

    #[derive(Debug)]
    pub(crate) struct Library {
        handle: *mut c_void,
    }

    impl Drop for Library {
        fn drop(&mut self) {
            unsafe {
                dlclose(self.handle);
            }
        }
    }

    fn last_dlerror() -> String {
        let msg = unsafe { dlerror() };
        if msg.is_null() {
            "unknown dlerror".to_string()
        } else {
            unsafe { CStr::from_ptr(msg) }
                .to_string_lossy()
                .into_owned()
        }
    }

    impl Library {
        pub(crate) fn open(path: &str) -> Result<Self, String> {
            let c_path = CString::new(path).map_err(|_| format!("path contains NUL: {path}"))?;
            let handle = unsafe { dlopen(c_path.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
            if handle.is_null() {
                Err(last_dlerror())
            } else {
                Ok(Self { handle })
            }
        }

        pub(crate) fn symbol(&self, name: &str) -> Result<*mut c_void, String> {
            let c_name =
                CString::new(name).map_err(|_| format!("symbol name contains NUL: {name}"))?;
            unsafe {
                dlerror();
                let ptr = dlsym(self.handle, c_name.as_ptr());
                if ptr.is_null() {
                    return Err(format!("{name}: {}", last_dlerror()));
                }
                Ok(ptr)
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod loader {
    pub(crate) struct Library;

    impl Library {
        pub(crate) fn open(_path: &str) -> Result<Self, String> {
            Err("dynamic libmpv loading is only implemented on Windows and Unix".to_string())
        }

        pub(crate) fn symbol(&self, name: &str) -> Result<*mut std::ffi::c_void, String> {
            Err(format!("{name}: unsupported platform"))
        }
    }
}

/// Resolved `libmpv` function pointer table.
#[allow(dead_code)]
pub(crate) struct MpvApi {
    pub(crate) client_api_version: unsafe extern "C" fn() -> c_ulong,
    pub(crate) error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    pub(crate) create: unsafe extern "C" fn() -> *mut c_void,
    pub(crate) initialize: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub(crate) terminate_destroy: unsafe extern "C" fn(*mut c_void),
    pub(crate) set_option_string:
        unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub(crate) command: unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int,
    pub(crate) command_ret:
        unsafe extern "C" fn(*mut c_void, *const *const c_char, *mut MpvNode) -> c_int,
    pub(crate) command_node: unsafe extern "C" fn(*mut c_void, *mut MpvNode, *mut MpvNode) -> c_int,
    pub(crate) free_node_contents: unsafe extern "C" fn(*mut MpvNode),
    pub(crate) set_property:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    pub(crate) get_property:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    pub(crate) render_context_update: unsafe extern "C" fn(*mut c_void) -> u64,
    pub(crate) render_context_get_info: unsafe extern "C" fn(*mut c_void, MpvRenderParam) -> c_int,
    pub(crate) wait_event: unsafe extern "C" fn(*mut c_void, f64) -> *mut MpvEvent,
    pub(crate) render_context_create:
        unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut MpvRenderParam) -> c_int,
    pub(crate) render_context_render:
        unsafe extern "C" fn(*mut c_void, *mut MpvRenderParam) -> c_int,
    pub(crate) render_context_free: unsafe extern "C" fn(*mut c_void),
}

macro_rules! sym {
    ($lib:expr, $name:literal, $ty:ty) => {{
        let addr = $lib.symbol($name)?;
        // SAFETY: symbol signatures match libmpv 2.x client.h / render.h and library stays resident.
        unsafe { std::mem::transmute::<*mut c_void, $ty>(addr) }
    }};
}

fn lookup(lib: &loader::Library) -> Result<MpvApi, String> {
    Ok(MpvApi {
        client_api_version: sym!(
            lib,
            "mpv_client_api_version",
            unsafe extern "C" fn() -> c_ulong
        ),
        error_string: sym!(
            lib,
            "mpv_error_string",
            unsafe extern "C" fn(c_int) -> *const c_char
        ),
        create: sym!(lib, "mpv_create", unsafe extern "C" fn() -> *mut c_void),
        initialize: sym!(
            lib,
            "mpv_initialize",
            unsafe extern "C" fn(*mut c_void) -> c_int
        ),
        terminate_destroy: sym!(
            lib,
            "mpv_terminate_destroy",
            unsafe extern "C" fn(*mut c_void)
        ),
        set_option_string: sym!(
            lib,
            "mpv_set_option_string",
            unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int
        ),
        command: sym!(
            lib,
            "mpv_command",
            unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int
        ),
        command_ret: sym!(
            lib,
            "mpv_command_ret",
            unsafe extern "C" fn(*mut c_void, *const *const c_char, *mut MpvNode) -> c_int
        ),
        command_node: sym!(
            lib,
            "mpv_command_node",
            unsafe extern "C" fn(*mut c_void, *mut MpvNode, *mut MpvNode) -> c_int
        ),
        free_node_contents: sym!(
            lib,
            "mpv_free_node_contents",
            unsafe extern "C" fn(*mut MpvNode)
        ),
        set_property: sym!(
            lib,
            "mpv_set_property",
            unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int
        ),
        get_property: sym!(
            lib,
            "mpv_get_property",
            unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int
        ),
        render_context_update: sym!(
            lib,
            "mpv_render_context_update",
            unsafe extern "C" fn(*mut c_void) -> u64
        ),
        render_context_get_info: sym!(
            lib,
            "mpv_render_context_get_info",
            unsafe extern "C" fn(*mut c_void, MpvRenderParam) -> c_int
        ),
        wait_event: sym!(
            lib,
            "mpv_wait_event",
            unsafe extern "C" fn(*mut c_void, f64) -> *mut MpvEvent
        ),
        render_context_create: sym!(
            lib,
            "mpv_render_context_create",
            unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut MpvRenderParam) -> c_int
        ),
        render_context_render: sym!(
            lib,
            "mpv_render_context_render",
            unsafe extern "C" fn(*mut c_void, *mut MpvRenderParam) -> c_int
        ),
        render_context_free: sym!(
            lib,
            "mpv_render_context_free",
            unsafe extern "C" fn(*mut c_void)
        ),
    })
}

/// Metadata describing a successfully loaded `libmpv` dynamic library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedLibmpvInfo {
    pub path: String,
    pub api_major: u32,
    pub api_minor: u32,
}

impl LoadedLibmpvInfo {
    #[must_use]
    pub fn version_string(&self) -> String {
        format!("{}.{}", self.api_major, self.api_minor)
    }
}

/// Result of probing for `libmpv` at runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibmpvProbeStatus {
    Available(LoadedLibmpvInfo),
    Unavailable {
        reason: String,
        searched_paths: Vec<String>,
    },
}

struct LoadedMpv {
    api: MpvApi,
    info: LoadedLibmpvInfo,
}

#[cfg_attr(not(windows), allow(dead_code))]
fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Managed runtime directory for Windows (`%LOCALAPPDATA%\Anineko\runtime`).
#[must_use]
pub fn managed_runtime_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(|local| PathBuf::from(local).join("Anineko").join("runtime"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(|dir| PathBuf::from(dir).join("anineko").join("runtime"))
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|home| {
                        PathBuf::from(home)
                            .join(".local")
                            .join("share")
                            .join("anineko")
                            .join("runtime")
                    })
            })
    }
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
}

fn looks_like_shared_library(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if cfg!(windows) {
        lower.ends_with(".dll")
    } else if cfg!(target_os = "macos") {
        lower.ends_with(".dylib")
    } else {
        lower.ends_with(".so") || lower.contains(".so.")
    }
}

fn push_unique_candidate(paths: &mut Vec<String>, candidate: String) {
    let duplicate = if cfg!(windows) {
        paths.iter().any(|p| p.eq_ignore_ascii_case(&candidate))
    } else {
        paths.iter().any(|p| p == &candidate)
    };
    if !duplicate {
        paths.push(candidate);
    }
}

fn push_dir_library_candidates(paths: &mut Vec<String>, dir: &std::path::Path) {
    if cfg!(windows) {
        push_unique_candidate(
            paths,
            dir.join("libmpv-2.dll").to_string_lossy().into_owned(),
        );
        push_unique_candidate(paths, dir.join("mpv-2.dll").to_string_lossy().into_owned());
    } else if cfg!(target_os = "macos") {
        push_unique_candidate(
            paths,
            dir.join("libmpv.2.dylib").to_string_lossy().into_owned(),
        );
        push_unique_candidate(
            paths,
            dir.join("libmpv.dylib").to_string_lossy().into_owned(),
        );
    } else {
        push_unique_candidate(
            paths,
            dir.join("libmpv.so.2").to_string_lossy().into_owned(),
        );
    }
}

fn push_existing_dir_library_candidates(paths: &mut Vec<String>, dir: &std::path::Path) {
    if cfg!(windows) {
        for name in ["libmpv-2.dll", "mpv-2.dll"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                push_unique_candidate(paths, candidate.to_string_lossy().into_owned());
            }
        }
    } else if cfg!(target_os = "macos") {
        for name in ["libmpv.2.dylib", "libmpv.dylib"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                push_unique_candidate(paths, candidate.to_string_lossy().into_owned());
            }
        }
    } else {
        let candidate = dir.join("libmpv.so.2");
        if candidate.is_file() {
            push_unique_candidate(paths, candidate.to_string_lossy().into_owned());
        }
    }
}

fn push_override_path_or_dir(paths: &mut Vec<String>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let as_path = std::path::Path::new(trimmed);
    if as_path.is_dir() || !looks_like_shared_library(trimmed) {
        push_dir_library_candidates(paths, as_path);
    } else {
        push_unique_candidate(paths, trimmed.to_string());
    }
}

/// Computes the ordered dynamic library search candidates for the current environment.
#[must_use]
pub fn candidate_paths() -> Vec<String> {
    let custom = custom_libmpv_path();
    let env_value = std::env::var("LIBMPV_PATH").ok();
    let exe = exe_dir();
    let runtime = managed_runtime_dir();
    let mut paths = Vec::new();
    if let Some(custom_path) = custom.as_deref() {
        push_override_path_or_dir(&mut paths, custom_path);
    }
    for candidate in candidate_paths_with(env_value.as_deref(), exe.as_deref(), runtime.as_deref())
    {
        push_unique_candidate(&mut paths, candidate);
    }

    #[cfg(windows)]
    {
        if let Some(dir) = exe.as_deref() {
            let exe_runtime = dir.join("runtime");
            push_existing_dir_library_candidates(&mut paths, &exe_runtime);
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            let app_paths_runtime = PathBuf::from(&local)
                .join("Anineko")
                .join("Anineko")
                .join("runtime");
            push_existing_dir_library_candidates(&mut paths, &app_paths_runtime);
        }
        if let Ok(cwd) = std::env::current_dir() {
            push_existing_dir_library_candidates(&mut paths, &cwd.join("runtime"));
        }

        let mut extra_dirs: Vec<PathBuf> = Vec::new();
        if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            let scoop = PathBuf::from(profile).join("scoop");
            extra_dirs.push(scoop.join("apps").join("mpv").join("current"));
            extra_dirs.push(scoop.join("apps").join("mpv-git").join("current"));
            extra_dirs.push(scoop.join("apps").join("mpv.net").join("current"));
            extra_dirs.push(scoop.join("shims"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles").filter(|v| !v.is_empty()) {
            let pf = PathBuf::from(pf);
            extra_dirs.push(pf.join("mpv"));
            extra_dirs.push(pf.join("mpv.net"));
        }
        if let Some(pf86) = std::env::var_os("ProgramFiles(x86)").filter(|v| !v.is_empty()) {
            extra_dirs.push(PathBuf::from(pf86).join("mpv"));
        }
        if let Some(pdata) = std::env::var_os("ProgramData").filter(|v| !v.is_empty()) {
            let choco = PathBuf::from(pdata).join("chocolatey").join("lib");
            extra_dirs.push(choco.join("mpv").join("tools"));
            extra_dirs.push(choco.join("mpvio.install").join("tools"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            let programs = PathBuf::from(local).join("Programs");
            if let Ok(entries) = std::fs::read_dir(&programs) {
                let mut subdirs: Vec<PathBuf> = entries
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                subdirs.sort();
                extra_dirs.extend(subdirs);
            }
        }
        for dir in extra_dirs {
            push_existing_dir_library_candidates(&mut paths, &dir);
        }
    }

    paths
}

/// Pure candidate path builder (testable without mutating process env vars).
#[must_use]
pub(crate) fn candidate_paths_with(
    libmpv_env: Option<&str>,
    exe_dir: Option<&std::path::Path>,
    runtime_dir: Option<&std::path::Path>,
) -> Vec<String> {
    let mut paths = Vec::new();
    if let Some(path) = libmpv_env {
        push_override_path_or_dir(&mut paths, path);
    }

    if cfg!(windows) {
        if let Some(dir) = exe_dir {
            push_dir_library_candidates(&mut paths, dir);
        }
        if let Some(dir) = runtime_dir {
            push_dir_library_candidates(&mut paths, dir);
        }
        push_unique_candidate(&mut paths, "libmpv-2.dll".to_string());
        push_unique_candidate(&mut paths, "mpv-2.dll".to_string());
    } else if cfg!(target_os = "macos") {
        if let Some(dir) = exe_dir {
            push_unique_candidate(
                &mut paths,
                dir.join("libmpv.2.dylib").to_string_lossy().into_owned(),
            );
        }
        if let Some(dir) = runtime_dir {
            push_unique_candidate(
                &mut paths,
                dir.join("libmpv.2.dylib").to_string_lossy().into_owned(),
            );
        }
        push_unique_candidate(&mut paths, "/opt/homebrew/lib/libmpv.2.dylib".to_string());
        push_unique_candidate(&mut paths, "/usr/local/lib/libmpv.2.dylib".to_string());
        push_unique_candidate(&mut paths, "libmpv.2.dylib".to_string());
        push_unique_candidate(&mut paths, "libmpv.dylib".to_string());
    } else {
        if let Some(dir) = exe_dir {
            push_unique_candidate(
                &mut paths,
                dir.join("libmpv.so.2").to_string_lossy().into_owned(),
            );
        }
        if let Some(dir) = runtime_dir {
            push_unique_candidate(
                &mut paths,
                dir.join("libmpv.so.2").to_string_lossy().into_owned(),
            );
        }
        push_unique_candidate(&mut paths, "libmpv.so.2".to_string());
    }

    paths
}

fn load_libmpv_from(attempts: &[String]) -> Result<&'static LoadedMpv, String> {
    let mut failures = Vec::new();
    for path in attempts {
        let lib = match loader::Library::open(path) {
            Ok(lib) => lib,
            Err(err) => {
                failures.push(err);
                continue;
            }
        };
        let api = match lookup(&lib) {
            Ok(api) => api,
            Err(err) => {
                failures.push(format!("{path}: symbol check failed ({err})"));
                continue;
            }
        };
        // SAFETY: `mpv_client_api_version` has no preconditions.
        let version = unsafe { (api.client_api_version)() };
        let major = (version >> 16) as u32;
        let minor = (version & 0xffff) as u32;
        if major != 2 || minor < API_VERSION_MINOR_MIN {
            failures.push(format!(
                "{path}: incompatible libmpv API version {major}.{minor}, need 2.x (>= 2.{API_VERSION_MINOR_MIN})"
            ));
            continue;
        }
        let info = LoadedLibmpvInfo {
            path: path.clone(),
            api_major: major,
            api_minor: minor,
        };
        // Keep the loaded DLL resident for process lifetime (libmpv threads hold internal state).
        std::mem::forget(lib);
        let loaded = Box::leak(Box::new(LoadedMpv { api, info }));
        return Ok(loaded);
    }

    Err(format!(
        "failed to load libmpv (searched: {}; set LIBMPV_PATH or install libmpv-2.dll into %LOCALAPPDATA%\\Anineko\\runtime): {}",
        attempts.join(" -> "),
        failures.join("; ")
    ))
}

static LIBMPV: OnceLock<&'static LoadedMpv> = OnceLock::new();
static LOAD_LOCK: Mutex<()> = Mutex::new(());
static CUSTOM_LIBMPV_PATH: RwLock<Option<String>> = RwLock::new(None);

/// Sets an explicit user-selected `libmpv` DLL path (or directory) to check ahead of defaults.
pub fn set_custom_libmpv_path(path: Option<String>) {
    let cleaned = path.and_then(|p| {
        let trimmed = p.trim().to_owned();
        (!trimmed.is_empty()).then_some(trimmed)
    });
    if let Ok(mut guard) = CUSTOM_LIBMPV_PATH.write() {
        *guard = cleaned;
    }
}

/// Returns the configured custom `libmpv` override path, if any.
#[must_use]
pub fn custom_libmpv_path() -> Option<String> {
    CUSTOM_LIBMPV_PATH
        .read()
        .ok()
        .and_then(|guard| guard.clone())
}

/// Returns metadata about the already-loaded `libmpv` DLL without probing.
#[must_use]
pub fn loaded_libmpv_info() -> Option<LoadedLibmpvInfo> {
    LIBMPV.get().map(|loaded| loaded.info.clone())
}

pub(crate) fn libmpv() -> Result<&'static MpvApi, String> {
    loaded_mpv().map(|loaded| &loaded.api)
}

fn loaded_mpv() -> Result<&'static LoadedMpv, String> {
    if let Some(loaded) = LIBMPV.get() {
        return Ok(*loaded);
    }
    let _guard = LOAD_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(loaded) = LIBMPV.get() {
        return Ok(*loaded);
    }
    let attempts = candidate_paths();
    let loaded = load_libmpv_from(&attempts)?;
    let _ = LIBMPV.set(loaded);
    Ok(loaded)
}

/// Returns the parent directory of the currently loaded `libmpv` dynamic library, if any.
#[must_use]
pub fn loaded_libmpv_dir() -> Option<PathBuf> {
    let loaded = LIBMPV.get()?;
    let parent = std::path::Path::new(&loaded.info.path).parent()?;
    if parent.as_os_str().is_empty() {
        None
    } else {
        Some(parent.to_path_buf())
    }
}

/// Probes whether `libmpv` can be dynamically loaded in the current environment.
///
/// Success is cached for the process lifetime; failure is never cached so a
/// runtime DLL installation can succeed on subsequent probes.
#[must_use]
pub fn probe_libmpv() -> LibmpvProbeStatus {
    let searched = candidate_paths();
    match loaded_mpv() {
        Ok(loaded) => LibmpvProbeStatus::Available(loaded.info.clone()),
        Err(reason) => LibmpvProbeStatus::Unavailable {
            reason,
            searched_paths: searched,
        },
    }
}

/// Probes an explicit path list without touching the process-wide `OnceLock`.
#[cfg(test)]
pub(crate) fn probe_paths_uncached(paths: &[String]) -> Result<LoadedLibmpvInfo, String> {
    let mut failures = Vec::new();
    for path in paths {
        let lib = match loader::Library::open(path) {
            Ok(lib) => lib,
            Err(err) => {
                failures.push(err);
                continue;
            }
        };
        let api = match lookup(&lib) {
            Ok(api) => api,
            Err(err) => {
                failures.push(format!("{path}: symbol check failed ({err})"));
                continue;
            }
        };
        let version = unsafe { (api.client_api_version)() };
        let major = (version >> 16) as u32;
        let minor = (version & 0xffff) as u32;
        if major != 2 || minor < API_VERSION_MINOR_MIN {
            failures.push(format!(
                "{path}: incompatible API {major}.{minor}, need >= 2.{API_VERSION_MINOR_MIN}"
            ));
            continue;
        }
        return Ok(LoadedLibmpvInfo {
            path: path.clone(),
            api_major: major,
            api_minor: minor,
        });
    }
    Err(failures.join("; "))
}

pub(crate) fn error_message(code: i32) -> String {
    match libmpv() {
        // SAFETY: `mpv_error_string` returns a static NUL-terminated string.
        Ok(api) => unsafe { CStr::from_ptr((api.error_string)(code)) }
            .to_string_lossy()
            .into_owned(),
        Err(_) => format!("mpv error code {code}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn missing_dll_returns_structured_error() {
        let missing = if cfg!(windows) {
            r"C:\nonexistent-anineko-dir\libmpv-2.dll".to_string()
        } else {
            "/nonexistent-anineko-dir/libmpv.so.2".to_string()
        };
        let err = probe_paths_uncached(&[missing]).expect_err("missing DLL must error");
        assert!(!err.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn non_mpv_system_dll_fails_symbol_check_cleanly() {
        let err = probe_paths_uncached(&["user32.dll".to_string()])
            .expect_err("user32.dll must fail mpv symbol verification");
        assert!(
            err.contains("symbol check failed") || err.contains("Win32 error"),
            "unexpected error: {err}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn candidate_paths_respect_priority_order() {
        let paths = candidate_paths_with(
            Some(r"D:\custom\libmpv-2.dll"),
            Some(Path::new(r"C:\Program Files\Anineko")),
            Some(Path::new(r"C:\Users\Test\AppData\Local\Anineko\runtime")),
        );
        assert_eq!(paths[0], r"D:\custom\libmpv-2.dll");
        if cfg!(windows) {
            assert!(paths[1].ends_with("libmpv-2.dll"));
            assert!(paths[2].ends_with("mpv-2.dll"));
            assert!(paths[3].contains("runtime") && paths[3].ends_with("libmpv-2.dll"));
            assert!(paths[4].contains("runtime") && paths[4].ends_with("mpv-2.dll"));
            assert_eq!(paths[5], "libmpv-2.dll");
            assert_eq!(paths[6], "mpv-2.dll");
        }
    }

    #[test]
    fn blank_env_override_is_ignored() {
        let paths = candidate_paths_with(Some("   "), None, None);
        assert!(paths.iter().all(|p| !p.trim().is_empty()));
        if cfg!(windows) {
            assert_eq!(paths[0], "libmpv-2.dll");
        }
    }

    #[test]
    fn wide_string_encodes_nul_terminated_utf16() {
        let encoded = to_wide(r"C:\Anineko\libmpv-2.dll");
        assert_eq!(encoded.last(), Some(&0));
        let decoded = String::from_utf16(&encoded[..encoded.len() - 1]).expect("valid utf16");
        assert_eq!(decoded, r"C:\Anineko\libmpv-2.dll");
    }

    #[test]
    fn directory_env_override_expands_to_platform_candidates() {
        let paths = candidate_paths_with(Some(r"D:\custom\mpv"), None, None);
        if cfg!(windows) {
            assert_eq!(paths[0], r"D:\custom\mpv\libmpv-2.dll");
            assert_eq!(paths[1], r"D:\custom\mpv\mpv-2.dll");
        } else if cfg!(target_os = "macos") {
            assert!(paths[0].ends_with("libmpv.2.dylib"));
        } else {
            assert!(paths[0].ends_with("libmpv.so.2"));
        }
    }

    #[test]
    fn candidate_paths_deduplicates_identical_dirs() {
        let dir = Path::new(r"C:\Anineko\runtime");
        let paths = candidate_paths_with(None, Some(dir), Some(dir));
        let count = paths.iter().filter(|p| p.contains("Anineko")).count();
        if cfg!(windows) {
            assert_eq!(count, 2);
        } else {
            assert_eq!(count, 1);
        }
    }

    #[test]
    fn live_probe_and_media_player_smoke_when_installed() {
        match probe_libmpv() {
            LibmpvProbeStatus::Available(info) => {
                println!(
                    "Detected live libmpv {} at {}",
                    info.version_string(),
                    info.path
                );
                let player = crate::MediaPlayer::new(crate::MediaPlayerConfig {
                    allow_simulated_fallback: false,
                    audio_output: Some("null".to_string()),
                    ..crate::MediaPlayerConfig::default()
                });
                assert!(
                    !player.backend_state().is_unavailable(),
                    "MediaPlayer must initialize cleanly when libmpv is probed: {:?}",
                    player.backend_state()
                );
            }
            LibmpvProbeStatus::Unavailable { reason, .. } => {
                println!("Skipping live libmpv smoke test (not installed): {reason}");
            }
        }
    }
}
