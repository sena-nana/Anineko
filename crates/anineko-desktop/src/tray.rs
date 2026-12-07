//! Windows Win32 system tray icon (`Shell_NotifyIconW`) & popup context menu on a dedicated STA thread.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

/// User interaction events emitted by the native Windows system tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    ShowWindow,
    TogglePlayPause,
    OpenDownloads,
    Quit,
}

/// Owned handle to the background Win32 tray thread and notification icon.
pub struct SystemTrayHandle {
    rx: Receiver<TrayEvent>,
    #[cfg(windows)]
    hwnd_raw: isize,
    #[cfg(windows)]
    thread: Option<JoinHandle<()>>,
}

impl SystemTrayHandle {
    /// Spawns the system tray message window on a dedicated thread and invokes `on_wake`
    /// whenever a tray event is queued so the main UI loop processes it immediately.
    pub fn spawn(on_wake: Arc<dyn Fn() + Send + Sync>) -> Option<Self> {
        #[cfg(windows)]
        {
            spawn_windows_tray(on_wake)
        }
        #[cfg(not(windows))]
        {
            let _ = on_wake;
            None
        }
    }

    /// Drains all pending tray events in FIFO order without blocking.
    pub fn poll_events(&self) -> Vec<TrayEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

#[cfg(windows)]
impl Drop for SystemTrayHandle {
    fn drop(&mut self) {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

        if self.hwnd_raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.hwnd_raw as *mut core::ffi::c_void)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(windows)]
fn spawn_windows_tray(on_wake: Arc<dyn Fn() + Send + Sync>) -> Option<SystemTrayHandle> {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
        HICON, IDI_APPLICATION, LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG, PostQuitMessage,
        RegisterClassW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
        TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND,
        WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WM_USER,
        WNDCLASSW,
    };
    use windows::core::w;

    const WM_TRAY_CALLBACK: u32 = WM_USER + 1;
    const CMD_SHOW_WINDOW: usize = 1001;
    const CMD_TOGGLE_PLAY: usize = 1002;
    const CMD_OPEN_DOWNLOADS: usize = 1003;
    const CMD_QUIT: usize = 1004;

    struct TrayThreadState {
        tx: mpsc::Sender<TrayEvent>,
        on_wake: Arc<dyn Fn() + Send + Sync>,
    }

    static TRAY_STATE: OnceLock<std::sync::Mutex<Option<TrayThreadState>>> = OnceLock::new();

    fn emit_tray_event(ev: TrayEvent) {
        if let Some(lock) = TRAY_STATE.get()
            && let Ok(guard) = lock.lock()
            && let Some(state) = guard.as_ref()
        {
            let _ = state.tx.send(ev);
            (state.on_wake)();
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAY_CALLBACK => {
                let mouse_msg = (lparam.0 & 0xFFFF) as u32;
                match mouse_msg {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        emit_tray_event(TrayEvent::ShowWindow);
                        LRESULT(0)
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        unsafe {
                            if let Ok(hmenu) = CreatePopupMenu() {
                                let _ = AppendMenuW(
                                    hmenu,
                                    MF_STRING,
                                    CMD_SHOW_WINDOW,
                                    w!("显示 Anineko"),
                                );
                                let _ = AppendMenuW(
                                    hmenu,
                                    MF_STRING,
                                    CMD_TOGGLE_PLAY,
                                    w!("暂停 / 继续播放"),
                                );
                                let _ = AppendMenuW(
                                    hmenu,
                                    MF_STRING,
                                    CMD_OPEN_DOWNLOADS,
                                    w!("下载管理"),
                                );
                                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
                                let _ = AppendMenuW(hmenu, MF_STRING, CMD_QUIT, w!("退出 Anineko"));

                                let mut pt = POINT::default();
                                let _ = GetCursorPos(&mut pt);
                                let _ = SetForegroundWindow(hwnd);
                                let _ = TrackPopupMenu(
                                    hmenu,
                                    TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                                    pt.x,
                                    pt.y,
                                    None,
                                    hwnd,
                                    None,
                                );
                                let _ = DestroyMenu(hmenu);
                            }
                        }
                        LRESULT(0)
                    }
                    _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
                }
            }
            WM_COMMAND => {
                let cmd_id = wparam.0 & 0xFFFF;
                match cmd_id {
                    CMD_SHOW_WINDOW => emit_tray_event(TrayEvent::ShowWindow),
                    CMD_TOGGLE_PLAY => emit_tray_event(TrayEvent::TogglePlayPause),
                    CMD_OPEN_DOWNLOADS => emit_tray_event(TrayEvent::OpenDownloads),
                    CMD_QUIT => emit_tray_event(TrayEvent::Quit),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => {
                const WM_CLOSE_CODE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_CLOSE;
                if msg == WM_CLOSE_CODE {
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                    return LRESULT(0);
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
    }

    let (ev_tx, ev_rx) = mpsc::channel();
    let state_mutex = TRAY_STATE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut guard) = state_mutex.lock() {
        *guard = Some(TrayThreadState { tx: ev_tx, on_wake });
    }

    let (ready_tx, ready_rx) = mpsc::channel::<Option<isize>>();
    let thread = std::thread::Builder::new()
        .name("anineko-tray".into())
        .spawn(move || unsafe {
            let com_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let class_name = w!("AninekoTrayMessageWindow");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinstance,
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("AninekoTray"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            ) {
                Ok(h) => h,
                Err(_) => {
                    let _ = ready_tx.send(None);
                    if com_ok {
                        CoUninitialize();
                    }
                    return;
                }
            };

            let custom_icon = CreateIconFromResourceEx(
                crate::APP_ICON_PNG,
                true,
                0x0003_0000,
                32,
                32,
                LR_DEFAULTCOLOR,
            )
            .ok();
            let hicon: HICON = custom_icon.unwrap_or_else(|| {
                windows::Win32::UI::WindowsAndMessaging::LoadIconW(None, IDI_APPLICATION)
                    .unwrap_or_default()
            });

            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_TRAY_CALLBACK,
                hIcon: hicon,
                ..Default::default()
            };
            let tip_utf16: Vec<u16> = "Anineko".encode_utf16().collect();
            for (dst, src) in nid.szTip.iter_mut().zip(tip_utf16.iter().copied()) {
                *dst = src;
            }

            let added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
            if !added {
                let _ = DestroyWindow(hwnd);
                if let Some(icon) = custom_icon {
                    let _ = DestroyIcon(icon);
                }
                let _ = ready_tx.send(None);
                if com_ok {
                    CoUninitialize();
                }
                return;
            }

            let _ = ready_tx.send(Some(hwnd.0 as isize));

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if let Some(icon) = custom_icon {
                let _ = DestroyIcon(icon);
            }
            let _ = &hwnd.0 as *const *mut c_void;
            if com_ok {
                CoUninitialize();
            }
        })
        .ok()?;

    let hwnd_raw = ready_rx.recv().ok().flatten()?;
    Some(SystemTrayHandle {
        rx: ev_rx,
        hwnd_raw,
        thread: Some(thread),
    })
}
