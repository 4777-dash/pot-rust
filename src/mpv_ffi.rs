#![allow(non_camel_case_types, dead_code)]

use libloading::Library;
use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr;

// Opaque handles
pub enum MpvHandle {}
pub enum MpvRenderContext {}

// mpv_format
pub const MPV_FORMAT_NONE: c_int = 0;
pub const MPV_FORMAT_STRING: c_int = 1;
pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_INT64: c_int = 4;
pub const MPV_FORMAT_DOUBLE: c_int = 5;

// mpv_event_id
pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_VIDEO_RECONFIG: c_int = 17;
pub const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

// mpv_end_file_reason
pub const MPV_END_FILE_REASON_EOF: c_int = 0;
pub const MPV_END_FILE_REASON_STOP: c_int = 2;
pub const MPV_END_FILE_REASON_QUIT: c_int = 3;
pub const MPV_END_FILE_REASON_ERROR: c_int = 4;

// mpv_render_param_type
pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
pub const MPV_RENDER_PARAM_ADVANCED_CONTROL: c_int = 10;
pub const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;

// mpv_render_update_flag
pub const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;

pub const MPV_RENDER_API_TYPE_OPENGL: &[u8] = b"opengl\0";

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEventEndFile {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[repr(C)]
pub struct MpvEventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvRenderParam {
    pub param_type: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvOpenGlInitParams {
    pub get_proc_address: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void>,
    pub get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub struct MpvOpenGlFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

pub type MpvRenderUpdateFn = Option<unsafe extern "C" fn(*mut c_void)>;

type FnErrorString = unsafe extern "C" fn(c_int) -> *const c_char;
type FnCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type FnInitialize = unsafe extern "C" fn(*mut MpvHandle) -> c_int;
type FnTerminateDestroy = unsafe extern "C" fn(*mut MpvHandle);
type FnSetOptionString = unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnCommand = unsafe extern "C" fn(*mut MpvHandle, *mut *const c_char) -> c_int;
type FnCommandAsync =
    unsafe extern "C" fn(*mut MpvHandle, u64, *mut *const c_char) -> c_int;
type FnObserveProperty =
    unsafe extern "C" fn(*mut MpvHandle, u64, *const c_char, c_int) -> c_int;
type FnSetProperty = unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnSetPropertyString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnGetProperty = unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnGetPropertyString = unsafe extern "C" fn(*mut MpvHandle, *const c_char) -> *mut c_char;
type FnFree = unsafe extern "C" fn(*mut c_void);
type FnWaitEvent = unsafe extern "C" fn(*mut MpvHandle, c_double) -> *mut MpvEvent;

type FnRenderContextCreate =
    unsafe extern "C" fn(*mut *mut MpvRenderContext, *mut MpvHandle, *mut MpvRenderParam) -> c_int;
type FnRenderContextSetUpdateCallback =
    unsafe extern "C" fn(*mut MpvRenderContext, MpvRenderUpdateFn, *mut c_void);
type FnRenderContextUpdate = unsafe extern "C" fn(*mut MpvRenderContext) -> u64;
type FnRenderContextRender =
    unsafe extern "C" fn(*mut MpvRenderContext, *mut MpvRenderParam) -> c_int;
type FnRenderContextReportSwap = unsafe extern "C" fn(*mut MpvRenderContext);
type FnRenderContextFree = unsafe extern "C" fn(*mut MpvRenderContext);

pub struct MpvApi {
    _lib: Library,
    pub dll_path: String,
    pub error_string: FnErrorString,
    pub create: FnCreate,
    pub initialize: FnInitialize,
    pub terminate_destroy: FnTerminateDestroy,
    pub set_option_string: FnSetOptionString,
    pub command: FnCommand,
    pub command_async: FnCommandAsync,
    pub observe_property: FnObserveProperty,
    pub set_property: FnSetProperty,
    pub set_property_string: FnSetPropertyString,
    pub get_property: FnGetProperty,
    pub get_property_string: FnGetPropertyString,
    pub free: FnFree,
    pub wait_event: FnWaitEvent,
    pub render_context_create: FnRenderContextCreate,
    pub render_context_set_update_callback: FnRenderContextSetUpdateCallback,
    pub render_context_update: FnRenderContextUpdate,
    pub render_context_render: FnRenderContextRender,
    pub render_context_report_swap: FnRenderContextReportSwap,
    pub render_context_free: FnRenderContextFree,
}

impl MpvApi {
    pub fn load() -> Result<Self, String> {
        let candidates = candidate_dll_paths();
        let mut errors = Vec::new();

        for cand in candidates {
            match unsafe { Library::new(&cand) } {
                Ok(lib) => {
                    return unsafe { Self::from_library(lib, cand.to_string_lossy().into_owned()) };
                }
                Err(e) => {
                    errors.push(format!("{}: {e}", cand.display()));
                }
            }
        }

        // Last resort: search PATH by bare name
        match unsafe { Library::new("libmpv-2.dll") } {
            Ok(lib) => unsafe { Self::from_library(lib, "libmpv-2.dll (PATH)".to_string()) },
            Err(e) => {
                errors.push(format!("libmpv-2.dll (PATH): {e}"));
                Err(format!(
                    "未找到可用的 libmpv-2.dll。\n请确认 libmpv-2.dll 位于程序同级目录或 third_party/libmpv/libmpv-2.dll。\n\n尝试路径:\n{}",
                    errors.join("\n")
                ))
            }
        }
    }

    unsafe fn from_library(lib: Library, dll_path: String) -> Result<Self, String> {
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let s: libloading::Symbol<$ty> = lib
                    .get($name)
                    .map_err(|e| format!("libmpv 缺少导出符号 {:?}: {e}", std::str::from_utf8($name).unwrap_or("?")))?;
                *s
            }};
        }

        Ok(Self {
            error_string: sym!(b"mpv_error_string\0", FnErrorString),
            create: sym!(b"mpv_create\0", FnCreate),
            initialize: sym!(b"mpv_initialize\0", FnInitialize),
            terminate_destroy: sym!(b"mpv_terminate_destroy\0", FnTerminateDestroy),
            set_option_string: sym!(b"mpv_set_option_string\0", FnSetOptionString),
            command: sym!(b"mpv_command\0", FnCommand),
            command_async: sym!(b"mpv_command_async\0", FnCommandAsync),
            observe_property: sym!(b"mpv_observe_property\0", FnObserveProperty),
            set_property: sym!(b"mpv_set_property\0", FnSetProperty),
            set_property_string: sym!(b"mpv_set_property_string\0", FnSetPropertyString),
            get_property: sym!(b"mpv_get_property\0", FnGetProperty),
            get_property_string: sym!(b"mpv_get_property_string\0", FnGetPropertyString),
            free: sym!(b"mpv_free\0", FnFree),
            wait_event: sym!(b"mpv_wait_event\0", FnWaitEvent),
            render_context_create: sym!(b"mpv_render_context_create\0", FnRenderContextCreate),
            render_context_set_update_callback: sym!(
                b"mpv_render_context_set_update_callback\0",
                FnRenderContextSetUpdateCallback
            ),
            render_context_update: sym!(b"mpv_render_context_update\0", FnRenderContextUpdate),
            render_context_render: sym!(b"mpv_render_context_render\0", FnRenderContextRender),
            render_context_report_swap: sym!(
                b"mpv_render_context_report_swap\0",
                FnRenderContextReportSwap
            ),
            render_context_free: sym!(b"mpv_render_context_free\0", FnRenderContextFree),
            _lib: lib,
            dll_path,
        })
    }

    pub fn format_err(&self, code: c_int) -> String {
        unsafe {
            let ptr = (self.error_string)(code);
            if ptr.is_null() {
                format!("mpv error {code}")
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        }
    }

    pub fn set_option_str(&self, handle: *mut MpvHandle, name: &str, value: &str) -> Result<(), String> {
        let cname = CString::new(name).map_err(|e| e.to_string())?;
        let cval = CString::new(value).map_err(|e| e.to_string())?;
        let rc = unsafe { (self.set_option_string)(handle, cname.as_ptr(), cval.as_ptr()) };
        if rc < 0 {
            Err(format!("set_option({name}={value}): {}", self.format_err(rc)))
        } else {
            Ok(())
        }
    }

    pub fn set_prop_str(&self, handle: *mut MpvHandle, name: &str, value: &str) -> Result<(), String> {
        let cname = CString::new(name).map_err(|e| e.to_string())?;
        let cval = CString::new(value).map_err(|e| e.to_string())?;
        let rc = unsafe { (self.set_property_string)(handle, cname.as_ptr(), cval.as_ptr()) };
        if rc < 0 {
            Err(format!("set_property({name}={value}): {}", self.format_err(rc)))
        } else {
            Ok(())
        }
    }

    pub fn set_prop_flag(&self, handle: *mut MpvHandle, name: &str, value: bool) -> Result<(), String> {
        let cname = CString::new(name).map_err(|e| e.to_string())?;
        let mut flag: c_int = if value { 1 } else { 0 };
        let rc = unsafe {
            (self.set_property)(
                handle,
                cname.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut flag as *mut c_int).cast(),
            )
        };
        if rc < 0 {
            Err(format!("set_property_flag({name}): {}", self.format_err(rc)))
        } else {
            Ok(())
        }
    }

    pub fn set_prop_f64(&self, handle: *mut MpvHandle, name: &str, value: f64) -> Result<(), String> {
        let cname = CString::new(name).map_err(|e| e.to_string())?;
        let mut v: c_double = value;
        let rc = unsafe {
            (self.set_property)(
                handle,
                cname.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut v as *mut c_double).cast(),
            )
        };
        if rc < 0 {
            Err(format!("set_property_f64({name}): {}", self.format_err(rc)))
        } else {
            Ok(())
        }
    }

    pub fn get_prop_str(&self, handle: *mut MpvHandle, name: &str) -> Option<String> {
        let cname = CString::new(name).ok()?;
        unsafe {
            let ptr = (self.get_property_string)(handle, cname.as_ptr());
            if ptr.is_null() {
                return None;
            }
            let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            (self.free)(ptr.cast());
            Some(s)
        }
    }

    pub fn get_prop_flag(&self, handle: *mut MpvHandle, name: &str) -> Option<bool> {
        let cname = CString::new(name).ok()?;
        let mut flag: c_int = 0;
        let rc = unsafe {
            (self.get_property)(
                handle,
                cname.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut flag as *mut c_int).cast(),
            )
        };
        if rc >= 0 {
            Some(flag != 0)
        } else {
            None
        }
    }

    pub fn get_prop_i64(&self, handle: *mut MpvHandle, name: &str) -> Option<i64> {
        let cname = CString::new(name).ok()?;
        let mut v: i64 = 0;
        let rc = unsafe {
            (self.get_property)(
                handle,
                cname.as_ptr(),
                MPV_FORMAT_INT64,
                (&mut v as *mut i64).cast(),
            )
        };
        if rc >= 0 {
            Some(v)
        } else {
            None
        }
    }

    pub fn get_prop_f64(&self, handle: *mut MpvHandle, name: &str) -> Option<f64> {
        let cname = CString::new(name).ok()?;
        let mut v: c_double = 0.0;
        let rc = unsafe {
            (self.get_property)(
                handle,
                cname.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut v as *mut c_double).cast(),
            )
        };
        if rc >= 0 {
            Some(v)
        } else {
            None
        }
    }

    pub fn command_args(&self, handle: *mut MpvHandle, args: &[&str]) -> Result<(), String> {
        let cstrings: Vec<CString> = args
            .iter()
            .map(|a| CString::new(*a).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());
        let rc = unsafe { (self.command)(handle, ptrs.as_mut_ptr()) };
        if rc < 0 {
            Err(format!("command({args:?}): {}", self.format_err(rc)))
        } else {
            Ok(())
        }
    }

    pub fn command_args_async(&self, handle: *mut MpvHandle, args: &[&str]) -> Result<(), String> {
        let cstrings: Vec<CString> = args
            .iter()
            .map(|a| CString::new(*a).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());
        let rc = unsafe { (self.command_async)(handle, 0, ptrs.as_mut_ptr()) };
        if rc < 0 {
            Err(format!("command_async({args:?}): {}", self.format_err(rc)))
        } else {
            Ok(())
        }
    }

    pub fn observe(&self, handle: *mut MpvHandle, userdata: u64, name: &str, format: c_int) {
        if let Ok(cname) = CString::new(name) {
            unsafe {
                let _ = (self.observe_property)(handle, userdata, cname.as_ptr(), format);
            }
        }
    }
}

fn candidate_dll_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("libmpv-2.dll"));
            paths.push(dir.join("mpv-2.dll"));
            paths.push(dir.join("third_party").join("libmpv").join("libmpv-2.dll"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        paths.push(cwd.join("third_party").join("libmpv").join("libmpv-2.dll"));
        paths.push(cwd.join("libmpv-2.dll"));
    }
    paths
}

/// Windows OpenGL proc address resolver compatible with `mpv_opengl_init_params`.
/// Falls back to `opengl32.dll` for OpenGL 1.1 symbols where `wglGetProcAddress` returns sentinel values.
pub unsafe extern "C" fn win32_gl_get_proc_address(
    _ctx: *mut c_void,
    name: *const c_char,
) -> *mut c_void {
    use windows_sys::Win32::Graphics::OpenGL::wglGetProcAddress;
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleA, GetProcAddress, LoadLibraryA,
    };

    if name.is_null() {
        return ptr::null_mut();
    }

    let proc_addr = wglGetProcAddress(name as *const u8);
    if let Some(f) = proc_addr {
        let addr = f as usize;
        if addr != 0 && addr != 1 && addr != 2 && addr != 3 && addr != usize::MAX {
            return addr as *mut c_void;
        }
    }

    let mut module = GetModuleHandleA(b"opengl32.dll\0".as_ptr());
    if module.is_null() {
        module = LoadLibraryA(b"opengl32.dll\0".as_ptr());
    }
    if module.is_null() {
        return ptr::null_mut();
    }
    match GetProcAddress(module, name as *const u8) {
        Some(f) => f as *mut c_void,
        None => ptr::null_mut(),
    }
}
