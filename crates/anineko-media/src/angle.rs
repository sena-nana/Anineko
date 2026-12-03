//! Windows ANGLE + D3D11 shared-surface zero-copy interop for `nana-gpu::NativeImportPool`.
//!
//! Aligns with the proven `LiliaBilibili` pattern:
//! - All EGL/D3D11 calls stay confined to the render thread (`!Send`, `!Sync`).
//! - Only NT shared texture & fence handles cross the media/host boundary.
//! - Zero CPU pixel readback when ANGLE (`libEGL.dll` + `libGLESv2.dll` / `av_libglesv2.dll`)
//!   is present alongside the executable, in `%LOCALAPPDATA%\Anineko\runtime`, or `ANGLE_LIBRARY_DIR`.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_void};
use std::marker::PhantomData;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11CreateDevice,
    ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4, ID3D11Fence, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCSTR, PCWSTR};

type Egl = *mut c_void;
type GetProc = unsafe extern "system" fn(*const c_char) -> *mut c_void;
type CreateDevice = unsafe extern "system" fn(i32, *mut c_void, *const isize) -> Egl;
type ReleaseDevice = unsafe extern "system" fn(Egl) -> u32;
type GetPlatformDisplay = unsafe extern "system" fn(u32, *mut c_void, *const i32) -> Egl;
type Initialize = unsafe extern "system" fn(Egl, *mut i32, *mut i32) -> u32;
type Terminate = unsafe extern "system" fn(Egl) -> u32;
type BindApi = unsafe extern "system" fn(u32) -> u32;
type ChooseConfig = unsafe extern "system" fn(Egl, *const i32, *mut Egl, i32, *mut i32) -> u32;
type CreateContext = unsafe extern "system" fn(Egl, Egl, Egl, *const i32) -> Egl;
type DestroyContext = unsafe extern "system" fn(Egl, Egl) -> u32;
type CreatePbuffer = unsafe extern "system" fn(Egl, Egl, *const i32) -> Egl;
type CreateClientPbuffer = unsafe extern "system" fn(Egl, u32, Egl, Egl, *const i32) -> Egl;
type DestroySurface = unsafe extern "system" fn(Egl, Egl) -> u32;
type MakeCurrent = unsafe extern "system" fn(Egl, Egl, Egl, Egl) -> u32;
type GetError = unsafe extern "system" fn() -> i32;
type GlFlush = unsafe extern "system" fn();

const EGL_NONE: i32 = 0x3038;
const EGL_WIDTH: i32 = 0x3057;
const EGL_HEIGHT: i32 = 0x3056;
const EGL_D3D11_DEVICE_ANGLE: i32 = 0x33A1;
const EGL_PLATFORM_DEVICE_EXT: u32 = 0x313F;
const EGL_OPENGL_ES_API: u32 = 0x30A0;
const EGL_D3D_TEXTURE_ANGLE: u32 = 0x33A3;

struct AngleApi {
    directory: PathBuf,
    egl_module: usize,
    gles_module: usize,
    get_proc: GetProc,
    create_device: CreateDevice,
    release_device: ReleaseDevice,
    get_display: GetPlatformDisplay,
    initialize: Initialize,
    terminate: Terminate,
    bind_api: BindApi,
    choose_config: ChooseConfig,
    create_context: CreateContext,
    destroy_context: DestroyContext,
    create_pbuffer: CreatePbuffer,
    create_client_pbuffer: CreateClientPbuffer,
    destroy_surface: DestroySurface,
    make_current: MakeCurrent,
    get_error: GetError,
    gl_flush: GlFlush,
}

fn push_unique_angle_dir(dirs: &mut Vec<PathBuf>, dir: PathBuf) {
    if dir.as_os_str().is_empty() {
        return;
    }
    if !dirs.iter().any(|existing| {
        existing
            .to_string_lossy()
            .eq_ignore_ascii_case(&dir.to_string_lossy())
    }) {
        dirs.push(dir);
    }
}

fn candidate_angle_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(value) = std::env::var_os("ANGLE_LIBRARY_DIR")
        && !value.is_empty()
    {
        push_unique_angle_dir(&mut dirs, PathBuf::from(value));
    }
    if let Some(mpv_dir) = crate::ffi::loaded_libmpv_dir() {
        push_unique_angle_dir(&mut dirs, mpv_dir);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        push_unique_angle_dir(&mut dirs, parent.to_path_buf());
        push_unique_angle_dir(&mut dirs, parent.join("runtime"));
    }
    if let Some(runtime) = crate::ffi::managed_runtime_dir() {
        push_unique_angle_dir(&mut dirs, runtime);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        push_unique_angle_dir(
            &mut dirs,
            PathBuf::from(local)
                .join("Anineko")
                .join("Anineko")
                .join("runtime"),
        );
    }
    dirs
}

fn directory_has_angle(dir: &Path) -> bool {
    dir.join("libEGL.dll").is_file()
        && (dir.join("libGLESv2.dll").is_file() || dir.join("av_libglesv2.dll").is_file())
}

/// Probes whether Windows ANGLE DLLs (`libEGL.dll` + `libGLESv2.dll` / `av_libglesv2.dll`)
/// are available for DX12 zero-copy interop.
pub fn probe_angle_runtime() -> Result<PathBuf, String> {
    AngleApi::load().map(|api| api.directory.clone())
}

impl AngleApi {
    fn load() -> Result<&'static Self, String> {
        static API: OnceLock<Result<AngleApi, String>> = OnceLock::new();
        API.get_or_init(Self::load_inner)
            .as_ref()
            .map_err(Clone::clone)
    }

    fn load_inner() -> Result<Self, String> {
        let candidates = candidate_angle_dirs();
        let directory = candidates
            .iter()
            .find(|dir| directory_has_angle(dir))
            .cloned()
            .ok_or_else(|| {
                let searched: Vec<String> =
                    candidates.iter().map(|p| p.display().to_string()).collect();
                format!(
                    "ANGLE DLLs (libEGL.dll + libGLESv2.dll) not found in: {}",
                    searched.join(", ")
                )
            })?;
        let directory = directory
            .canonicalize()
            .map_err(|e| format!("ANGLE directory canonicalize failed: {e}"))?;

        let load = |name: &str| -> Result<HMODULE, String> {
            let path = directory.join(name);
            if !path.is_file() {
                return Err(format!("ANGLE library missing: {}", path.display()));
            }
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: absolute, NUL-terminated path; dependency lookup restricted to DLL dir + System32.
            unsafe {
                LoadLibraryExW(
                    PCWSTR(wide.as_ptr()),
                    None,
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            }
            .map_err(|e| format!("ANGLE {}: {e}", path.display()))
        };

        let gles = if directory.join("libGLESv2.dll").is_file() {
            load("libGLESv2.dll")?
        } else {
            load("av_libglesv2.dll")?
        };
        let egl = load("libEGL.dll")?;

        let direct = |module: HMODULE, name: &CStr| -> Result<*mut c_void, String> {
            // SAFETY: loaded module + NUL-terminated exported symbol.
            unsafe { GetProcAddress(module, PCSTR(name.as_ptr().cast())) }
                .map(|f| f as *mut c_void)
                .ok_or_else(|| format!("ANGLE symbol missing: {}", name.to_string_lossy()))
        };

        // SAFETY: signatures match EGL 1.5 / ANGLE extension headers; DLLs remain loaded process-wide.
        unsafe {
            let get_proc: GetProc =
                std::mem::transmute::<*mut c_void, GetProc>(direct(egl, c"eglGetProcAddress")?);
            let extension = |name: &CStr| -> Result<*mut c_void, String> {
                let p = get_proc(name.as_ptr());
                if p.is_null() {
                    direct(egl, name)
                } else {
                    Ok(p)
                }
            };
            Ok(Self {
                directory,
                egl_module: egl.0 as usize,
                gles_module: gles.0 as usize,
                get_proc,
                create_device: std::mem::transmute::<*mut c_void, CreateDevice>(extension(
                    c"eglCreateDeviceANGLE",
                )?),
                release_device: std::mem::transmute::<*mut c_void, ReleaseDevice>(extension(
                    c"eglReleaseDeviceANGLE",
                )?),
                get_display: std::mem::transmute::<*mut c_void, GetPlatformDisplay>(extension(
                    c"eglGetPlatformDisplayEXT",
                )?),
                initialize: std::mem::transmute::<*mut c_void, Initialize>(direct(
                    egl,
                    c"eglInitialize",
                )?),
                terminate: std::mem::transmute::<*mut c_void, Terminate>(direct(
                    egl,
                    c"eglTerminate",
                )?),
                bind_api: std::mem::transmute::<*mut c_void, BindApi>(direct(egl, c"eglBindAPI")?),
                choose_config: std::mem::transmute::<*mut c_void, ChooseConfig>(direct(
                    egl,
                    c"eglChooseConfig",
                )?),
                create_context: std::mem::transmute::<*mut c_void, CreateContext>(direct(
                    egl,
                    c"eglCreateContext",
                )?),
                destroy_context: std::mem::transmute::<*mut c_void, DestroyContext>(direct(
                    egl,
                    c"eglDestroyContext",
                )?),
                create_pbuffer: std::mem::transmute::<*mut c_void, CreatePbuffer>(direct(
                    egl,
                    c"eglCreatePbufferSurface",
                )?),
                create_client_pbuffer: std::mem::transmute::<*mut c_void, CreateClientPbuffer>(
                    direct(egl, c"eglCreatePbufferFromClientBuffer")?,
                ),
                destroy_surface: std::mem::transmute::<*mut c_void, DestroySurface>(direct(
                    egl,
                    c"eglDestroySurface",
                )?),
                make_current: std::mem::transmute::<*mut c_void, MakeCurrent>(direct(
                    egl,
                    c"eglMakeCurrent",
                )?),
                get_error: std::mem::transmute::<*mut c_void, GetError>(direct(
                    egl,
                    c"eglGetError",
                )?),
                gl_flush: std::mem::transmute::<*mut c_void, GlFlush>(direct(gles, c"glFlush")?),
            })
        }
    }

    fn error(&self, operation: &str) -> String {
        // SAFETY: per-thread EGL error query.
        format!("ANGLE {operation}: EGL error {:#x}", unsafe {
            (self.get_error)()
        })
    }
}

struct AngleTarget {
    key: (isize, u32, u32),
    surface: Egl,
    _texture: ID3D11Texture2D,
    last_fence_value: Cell<u64>,
}

/// Thread-confined ANGLE D3D11 + EGL context for zero-copy DX12 shared-surface rendering.
pub struct AngleContext {
    api: &'static AngleApi,
    device: ID3D11Device5,
    immediate: ID3D11DeviceContext4,
    egl_device: Egl,
    display: Egl,
    config: Egl,
    context: Egl,
    dummy: Egl,
    targets: Vec<AngleTarget>,
    active_target_key: Cell<Option<(isize, u32, u32)>>,
    fence: Option<ID3D11Fence>,
    last_signaled_value: Cell<u64>,
    _thread: PhantomData<Rc<()>>,
}

impl AngleContext {
    /// Returns whether the ANGLE / `nana-gpu::NativeImportPool` shared-surface path currently
    /// transports HDR pixel formats.
    ///
    /// `nana-gpu::NativeImportPool` currently allocates `DXGI_FORMAT_B8G8R8A8_UNORM` shared
    /// textures (viewed as `Bgra8UnormSrgb`) and `AngleContext` validates single-sample BGRA8,
    /// so HDR output stays safely tone-mapped to SDR until 10-bit/FP16 shared surfaces are added.
    #[must_use]
    pub const fn supports_hdr_surface() -> bool {
        false
    }

    /// Creates an ANGLE context on the DXGI adapter matching `adapter_luid`.
    pub fn new(adapter_luid: i64) -> Result<Self, String> {
        let api = AngleApi::load()?;
        let (device, immediate) = unsafe {
            let factory: IDXGIFactory1 =
                CreateDXGIFactory1().map_err(|e| format!("DXGI factory: {e}"))?;
            let mut index = 0;
            let adapter = loop {
                let candidate = factory
                    .EnumAdapters1(index)
                    .map_err(|_| "ANGLE host GPU adapter LUID not found")?;
                let desc = candidate
                    .GetDesc1()
                    .map_err(|e| format!("DXGI adapter description: {e}"))?;
                let luid = ((desc.AdapterLuid.HighPart as i64) << 32)
                    | i64::from(desc.AdapterLuid.LowPart);
                if luid == adapter_luid {
                    break candidate;
                }
                index += 1;
            };
            let mut device = None;
            let mut immediate: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut immediate),
            )
            .map_err(|e| format!("ANGLE D3D11 device: {e}"))?;
            let device = device
                .ok_or("ANGLE D3D11 device absent")?
                .cast::<ID3D11Device5>()
                .map_err(|e| format!("ANGLE D3D11 fence device: {e}"))?;
            let immediate = immediate
                .ok_or("ANGLE D3D11 context absent")?
                .cast::<ID3D11DeviceContext4>()
                .map_err(|e| format!("ANGLE GPU fence support: {e}"))?;
            (device, immediate)
        };

        let mut result = Self {
            api,
            device,
            immediate,
            egl_device: std::ptr::null_mut(),
            display: std::ptr::null_mut(),
            config: std::ptr::null_mut(),
            context: std::ptr::null_mut(),
            dummy: std::ptr::null_mut(),
            targets: Vec::with_capacity(nana_gpu::NATIVE_IMPORT_SLOTS),
            active_target_key: Cell::new(None),
            fence: None,
            last_signaled_value: Cell::new(0),
            _thread: PhantomData,
        };

        unsafe {
            result.egl_device = (api.create_device)(
                EGL_D3D11_DEVICE_ANGLE,
                result.device.as_raw(),
                [EGL_NONE as isize].as_ptr(),
            );
            if result.egl_device.is_null() {
                return Err(api.error("create D3D11 EGL device"));
            }
            result.display = (api.get_display)(
                EGL_PLATFORM_DEVICE_EXT,
                result.egl_device,
                [EGL_NONE].as_ptr(),
            );
            if result.display.is_null() {
                return Err(api.error("platform device display"));
            }
            if (api.initialize)(result.display, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                return Err(api.error("initialize display"));
            }
            if (api.bind_api)(EGL_OPENGL_ES_API) == 0 {
                return Err(api.error("bind OpenGL ES"));
            }
            let attributes = [
                0x3033, 1, 0x3040, 0x40, 0x3024, 8, 0x3023, 8, 0x3022, 8, 0x3021, 8, EGL_NONE,
            ];
            let mut count = 0;
            if (api.choose_config)(
                result.display,
                attributes.as_ptr(),
                &mut result.config,
                1,
                &mut count,
            ) == 0
                || count == 0
            {
                return Err(api.error("choose ES3 pbuffer config"));
            }
            result.context = (api.create_context)(
                result.display,
                result.config,
                std::ptr::null_mut(),
                [0x3098, 3, EGL_NONE].as_ptr(),
            );
            if result.context.is_null() {
                return Err(api.error("create ES3 context"));
            }
            result.dummy = (api.create_pbuffer)(
                result.display,
                result.config,
                [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE].as_ptr(),
            );
            if result.dummy.is_null() {
                return Err(api.error("create offscreen pbuffer"));
            }
        }
        result.set_current(result.dummy)?;
        Ok(result)
    }

    /// Resolves an OpenGL ES / EGL symbol for `libmpv`'s `get_proc_address` callback.
    pub fn get_proc_address(&self, name: &CStr) -> *mut c_void {
        unsafe {
            let pointer = (self.api.get_proc)(name.as_ptr());
            if !pointer.is_null() {
                return pointer;
            }
            for module in [self.api.gles_module, self.api.egl_module] {
                if let Some(f) =
                    GetProcAddress(HMODULE(module as *mut c_void), PCSTR(name.as_ptr().cast()))
                {
                    return f as *mut c_void;
                }
            }
        }
        std::ptr::null_mut()
    }

    /// Binds a `nana_gpu::NativeImportTarget` (shared BGRA8 texture + fence) and queues GPU wait.
    pub fn prepare_native_target(
        &mut self,
        target: &nana_gpu::NativeImportTarget,
    ) -> Result<[u32; 2], String> {
        let [width, height] = target.extent();
        let tex_handle = target.texture_handle().as_raw_handle() as isize;
        let fence_handle = target.fence_handle().as_raw_handle() as isize;
        self.bind_fence(fence_handle)?;
        self.bind_target(tex_handle, width, height)?;
        self.wait(target.release_value())?;
        Ok([width, height])
    }

    /// Binds an NT shared BGRA8 texture handle as the current EGL FBO 0 surface.
    pub fn bind_target(
        &mut self,
        texture_handle: isize,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        if texture_handle == 0
            || width == 0
            || height == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
        {
            return Err("ANGLE invalid shared texture handle or dimensions".into());
        }
        let key = (texture_handle, width, height);
        if let Some(target) = self.targets.iter().find(|target| target.key == key) {
            self.active_target_key.set(Some(key));
            return self.set_current(target.surface);
        }
        self.set_current(self.dummy)?;
        unsafe {
            let texture: ID3D11Texture2D = self
                .device
                .OpenSharedResource1(HANDLE(texture_handle as *mut c_void))
                .map_err(|e| format!("ANGLE open shared texture: {e}"))?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            if desc.Width != width
                || desc.Height != height
                || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                || desc.SampleDesc.Count != 1
            {
                return Err("ANGLE shared texture must be matching single-sample BGRA8".into());
            }
            let surface = (self.api.create_client_pbuffer)(
                self.display,
                EGL_D3D_TEXTURE_ANGLE,
                texture.as_raw(),
                self.config,
                [EGL_NONE].as_ptr(),
            );
            if surface.is_null() {
                return Err(self.api.error("create shared texture pbuffer"));
            }
            if let Err(error) = self.set_current(surface) {
                (self.api.destroy_surface)(self.display, surface);
                return Err(error);
            }
            if self.targets.len() == nana_gpu::NATIVE_IMPORT_SLOTS {
                let retired = self.targets.remove(0);
                self.wait_fence_cpu(retired.last_fence_value.get());
                (self.api.destroy_surface)(self.display, retired.surface);
            }
            self.targets.push(AngleTarget {
                key,
                surface,
                _texture: texture,
                last_fence_value: Cell::new(0),
            });
            self.active_target_key.set(Some(key));
        }
        Ok(())
    }

    pub fn bind_fence(&mut self, fence_handle: isize) -> Result<(), String> {
        if fence_handle == 0 {
            return Err("ANGLE invalid shared fence handle".into());
        }
        unsafe {
            let mut fence = None;
            self.device
                .OpenSharedFence(HANDLE(fence_handle as *mut c_void), &mut fence)
                .map_err(|e| format!("ANGLE open shared fence: {e}"))?;
            self.fence = Some(fence.ok_or("ANGLE shared fence absent")?);
        }
        Ok(())
    }

    pub fn wait(&self, value: u64) -> Result<(), String> {
        let fence = self.fence.as_ref().ok_or("ANGLE shared fence not bound")?;
        unsafe { self.immediate.Wait(fence, value) }.map_err(|e| format!("ANGLE GPU wait: {e}"))
    }

    /// Flushes ES rendering, releases the shared pbuffer back to COMMON, and signals the GPU fence.
    pub fn flush_and_signal(&self, value: u64) -> Result<(), String> {
        let fence = self.fence.as_ref().ok_or("ANGLE shared fence not bound")?;
        unsafe {
            (self.api.gl_flush)();
        }
        self.set_current(self.dummy)?;
        unsafe {
            self.immediate.Flush();
            self.immediate
                .Signal(fence, value)
                .map_err(|e| format!("ANGLE GPU signal: {e}"))?;
            self.immediate.Flush();
        }
        if value > self.last_signaled_value.get() {
            self.last_signaled_value.set(value);
        }
        if let Some(active_key) = self.active_target_key.get()
            && let Some(target) = self.targets.iter().find(|t| t.key == active_key)
        {
            target.last_fence_value.set(value);
        }
        Ok(())
    }

    pub fn make_current(&self) -> Result<(), String> {
        self.set_current(self.dummy)
    }

    pub fn clear_targets(&mut self) -> Result<(), String> {
        self.make_current()?;
        let max_fence = self
            .targets
            .iter()
            .map(|t| t.last_fence_value.get())
            .max()
            .unwrap_or(0)
            .max(self.last_signaled_value.get());
        self.wait_fence_cpu(max_fence);
        self.active_target_key.set(None);
        unsafe {
            for target in self.targets.drain(..) {
                (self.api.destroy_surface)(self.display, target.surface);
            }
        }
        Ok(())
    }

    fn wait_fence_cpu(&self, value: u64) {
        if value == 0 {
            return;
        }
        let Some(fence) = self.fence.as_ref() else {
            return;
        };
        unsafe {
            if fence.GetCompletedValue() >= value {
                return;
            }
            if let Ok(event) = CreateEventW(None, true, false, PCWSTR::null()) {
                if fence.SetEventOnCompletion(value, event).is_ok() {
                    let _ = WaitForSingleObject(event, 1_000);
                }
                let _ = CloseHandle(event);
            }
        }
    }

    fn set_current(&self, surface: Egl) -> Result<(), String> {
        if unsafe { (self.api.make_current)(self.display, surface, surface, self.context) } == 0 {
            Err(self.api.error("make offscreen context current"))
        } else {
            Ok(())
        }
    }
}

/// `libmpv` `get_proc_address` trampoline for [`AngleContext`].
///
/// # Safety
/// `context` must be null or point to a live, pinned [`AngleContext`] on its owning thread.
/// `name` must be null or point to a valid NUL-terminated ASCII symbol name.
pub unsafe extern "C" fn get_proc_address_callback(
    context: *mut c_void,
    name: *const c_char,
) -> *mut c_void {
    if context.is_null() || name.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: caller upholds pointer validity and thread affinity.
    unsafe { (&*context.cast::<AngleContext>()).get_proc_address(CStr::from_ptr(name)) }
}

impl Drop for AngleContext {
    fn drop(&mut self) {
        let max_fence = self
            .targets
            .iter()
            .map(|t| t.last_fence_value.get())
            .max()
            .unwrap_or(0)
            .max(self.last_signaled_value.get());
        self.wait_fence_cpu(max_fence);
        unsafe {
            if !self.display.is_null() {
                (self.api.make_current)(
                    self.display,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                for target in self.targets.drain(..) {
                    (self.api.destroy_surface)(self.display, target.surface);
                }
                if !self.dummy.is_null() {
                    (self.api.destroy_surface)(self.display, self.dummy);
                }
                if !self.context.is_null() {
                    (self.api.destroy_context)(self.display, self.context);
                }
                (self.api.terminate)(self.display);
            }
            if !self.egl_device.is_null() {
                (self.api.release_device)(self.egl_device);
            }
        }
    }
}
