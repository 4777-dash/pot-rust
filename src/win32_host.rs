use crate::config::BackdropMode;
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Once;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, FillRect, GetMonitorInfoW, GetStockObject, MonitorFromWindow,
    BLACK_BRUSH, HBRUSH, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, RegisterClassW,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, CS_DBLCLKS, GWLP_USERDATA, HTCLIENT,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOW, WM_DROPFILES,
    WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
    WM_PAINT, WM_RBUTTONUP, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_VISIBLE,
};

const DWMWCP_DONOTROUND: i32 = 1;
const DWMWCP_ROUND: i32 = 2;

/// Apply Windows 11 DWM dark mode, rounded corners, and Mica / Mica Alt backdrop to the main window.
pub fn apply_window_backdrop(parent_hwnd: isize, mode: BackdropMode, fullscreen: bool) {
    let hwnd = parent_hwnd as HWND;
    if hwnd.is_null() {
        return;
    }

    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast::<c_void>(),
            std::mem::size_of::<i32>() as u32,
        );

        let corner: i32 = if fullscreen {
            DWMWCP_DONOTROUND
        } else {
            DWMWCP_ROUND
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner as *const i32).cast::<c_void>(),
            std::mem::size_of::<i32>() as u32,
        );

        let backdrop: i32 = if fullscreen {
            1 // DWMSBT_NONE in fullscreen for pure black borderless video
        } else {
            mode.dwm_backdrop_type()
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            (&backdrop as *const i32).cast::<c_void>(),
            std::mem::size_of::<i32>() as u32,
        );

        let margins = if !fullscreen && mode != BackdropMode::SolidDark {
            MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            }
        } else {
            MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 0,
                cyBottomHeight: 0,
            }
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let _ = SetWindowPos(
            hwnd,
            ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | 0x0001 /* SWP_NOSIZE */ | 0x0002 /* SWP_NOMOVE */,
        );
    }
}

/// Returns the physical pixel bounds `(x, y, width, height)` of the monitor hosting `parent_hwnd`.
pub fn get_monitor_rect(parent_hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let hwnd = parent_hwnd as HWND;
    if hwnd.is_null() {
        return None;
    }
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: std::mem::zeroed(),
            rcWork: std::mem::zeroed(),
            dwFlags: 0,
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let r = info.rcMonitor;
        Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
    }
}

#[derive(Debug, Clone)]
pub enum HostEvent {
    LeftClick,
    DoubleClick,
    RightClick,
    MouseWheel(f32),
    MouseMove,
    DroppedFiles(Vec<PathBuf>),
}

static REGISTER_CLASS: Once = Once::new();
const CLASS_NAME: &[u16] = &[
    b'P' as u16,
    b'o' as u16,
    b't' as u16,
    b'R' as u16,
    b'u' as u16,
    b's' as u16,
    b't' as u16,
    b'V' as u16,
    b'i' as u16,
    b'd' as u16,
    b'e' as u16,
    b'o' as u16,
    b'H' as u16,
    b'o' as u16,
    b's' as u16,
    b't' as u16,
    0,
];

struct CallbackState {
    tx: Sender<HostEvent>,
    egui_ctx: eframe::egui::Context,
    last_mx: AtomicI32,
    last_my: AtomicI32,
}

impl CallbackState {
    fn emit(&self, ev: HostEvent) {
        let _ = self.tx.send(ev);
        self.egui_ctx.request_repaint();
    }
}

pub struct Win32VideoHost {
    hwnd: HWND,
    state_ptr: *mut CallbackState,
    rx: Receiver<HostEvent>,
    last_rect: (i32, i32, i32, i32),
    visible: bool,
}

unsafe impl Send for Win32VideoHost {}

impl Win32VideoHost {
    pub fn new(parent_hwnd: isize, egui_ctx: eframe::egui::Context) -> Result<Self, String> {
        let parent = parent_hwnd as HWND;
        if parent.is_null() {
            return Err("父窗口 HWND 为空".to_string());
        }

        unsafe {
            let hinst = GetModuleHandleW(ptr::null());
            REGISTER_CLASS.call_once(|| {
                let wc = WNDCLASSW {
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(video_host_wndproc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinst,
                    hIcon: ptr::null_mut(),
                    hCursor: ptr::null_mut(),
                    hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
                    lpszMenuName: ptr::null(),
                    lpszClassName: CLASS_NAME.as_ptr(),
                };
                RegisterClassW(&wc);
            });

            let hwnd = CreateWindowExW(
                0,
                CLASS_NAME.as_ptr(),
                ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                0,
                0,
                1,
                1,
                parent,
                ptr::null_mut(),
                hinst,
                ptr::null(),
            );
            if hwnd.is_null() {
                return Err("创建 Win32 视频宿主子窗口失败".to_string());
            }

            let (tx, rx) = mpsc::channel();
            let state = Box::new(CallbackState {
                tx,
                egui_ctx,
                last_mx: AtomicI32::new(i32::MIN),
                last_my: AtomicI32::new(i32::MIN),
            });
            let state_ptr = Box::into_raw(state);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
            DragAcceptFiles(hwnd, 1);

            Ok(Self {
                hwnd,
                state_ptr,
                rx,
                last_rect: (0, 0, 1, 1),
                visible: true,
            })
        }
    }

    pub fn wid(&self) -> i64 {
        self.hwnd as isize as i64
    }

    pub fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        unsafe {
            ShowWindow(self.hwnd, if visible { SW_SHOW } else { SW_HIDE });
        }
    }

    pub fn set_rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let w = w.max(1);
        let h = h.max(1);
        if self.last_rect == (x, y, w, h) {
            return;
        }
        self.last_rect = (x, y, w, h);
        unsafe {
            SetWindowPos(
                self.hwnd,
                ptr::null_mut(),
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn drain_events(&self) -> Vec<HostEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.is_null() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
            }
            self.hwnd = ptr::null_mut();
        }
        if !self.state_ptr.is_null() {
            unsafe {
                drop(Box::from_raw(self.state_ptr));
            }
            self.state_ptr = ptr::null_mut();
        }
    }
}

impl Drop for Win32VideoHost {
    fn drop(&mut self) {
        self.destroy();
    }
}

unsafe extern "system" fn video_host_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const CallbackState;
    let state = if ptr.is_null() { None } else { Some(&*ptr) };

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                FillRect(hdc, &ps.rcPaint, GetStockObject(BLACK_BRUSH) as HBRUSH);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_NCHITTEST => HTCLIENT as LRESULT,
        WM_LBUTTONDOWN => {
            if let Some(s) = state {
                s.emit(HostEvent::LeftClick);
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            if let Some(s) = state {
                s.emit(HostEvent::DoubleClick);
            }
            0
        }
        WM_RBUTTONUP => {
            if let Some(s) = state {
                s.emit(HostEvent::RightClick);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta_raw = ((wparam >> 16) & 0xFFFF) as u16 as i16;
            if let Some(s) = state {
                s.emit(HostEvent::MouseWheel(delta_raw as f32 / 120.0));
            }
            0
        }
        WM_MOUSEMOVE => {
            // Deduplicate phantom WM_MOUSEMOVE fired by Windows after SetWindowPos/focus changes
            let mx = (lparam & 0xFFFF) as u16 as i16 as i32;
            let my = ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32;
            if let Some(s) = state {
                let prev_x = s.last_mx.swap(mx, Ordering::Relaxed);
                let prev_y = s.last_my.swap(my, Ordering::Relaxed);
                if prev_x != i32::MIN && ((mx - prev_x).abs() > 2 || (my - prev_y).abs() > 2) {
                    s.emit(HostEvent::MouseMove);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DROPFILES => {
            let hdrop = wparam as HDROP;
            let count = DragQueryFileW(hdrop, u32::MAX, ptr::null_mut(), 0);
            let mut files = Vec::new();
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, ptr::null_mut(), 0);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; len as usize + 1];
                let copied = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), len + 1);
                if copied > 0 {
                    buf.truncate(copied as usize);
                    files.push(PathBuf::from(OsString::from_wide(&buf)));
                }
            }
            DragFinish(hdrop);
            if !files.is_empty() {
                if let Some(s) = state {
                    s.emit(HostEvent::DroppedFiles(files));
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
