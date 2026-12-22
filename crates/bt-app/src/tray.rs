//! Native OS System Tray support (Windows `Shell_NotifyIconW` notification-area icon & menu).
//! Restores / hides the main GPUI window via Win32 window title lookup and cleanly removes
//! the tray icon on application exit.

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::thread::{self, JoinHandle};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, IDI_APPLICATION, LoadIconW,
        MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
        SW_RESTORE, SetForegroundWindow, ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
        TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND, WM_DESTROY,
        WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_USER, WNDCLASSW,
    };
    use windows::core::{PCWSTR, w};

    const WM_TRAY_ICON: u32 = WM_USER + 42;
    const TRAY_UID: u32 = 1001;
    const CMD_SHOW: usize = 2001;
    const CMD_HIDE: usize = 2002;
    const CMD_QUIT: usize = 2003;

    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static TRAY_RUNNING: AtomicBool = AtomicBool::new(false);

    pub struct SystemTray {
        thread: Option<JoinHandle<()>>,
    }

    fn find_main_app_window() -> Option<HWND> {
        unsafe {
            let title = w!("BT-Native · Multi-Server SSH & Panel Workbench");
            let hwnd = FindWindowW(PCWSTR::null(), title).ok()?;
            if hwnd.0.is_null() { None } else { Some(hwnd) }
        }
    }

    fn show_main_window() {
        if let Some(hwnd) = find_main_app_window() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }

    fn hide_main_window() {
        if let Some(hwnd) = find_main_app_window() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAY_ICON => {
                let event = (lparam.0 & 0xFFFF) as u32;
                if event == WM_LBUTTONDBLCLK {
                    show_main_window();
                    return LRESULT(0);
                } else if event == WM_RBUTTONUP {
                    unsafe {
                        if let Ok(menu) = CreatePopupMenu() {
                            let _ = AppendMenuW(menu, MF_STRING, CMD_SHOW, w!("显示 BT-Native 窗口"));
                            let _ = AppendMenuW(menu, MF_STRING, CMD_HIDE, w!("隐藏到系统托盘"));
                            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                            let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("退出程序"));
                            let mut pt = POINT::default();
                            let _ = GetCursorPos(&mut pt);
                            let _ = SetForegroundWindow(hwnd);
                            let _ = TrackPopupMenu(
                                menu,
                                TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                                pt.x,
                                pt.y,
                                None,
                                hwnd,
                                None,
                            );
                            let _ = DestroyMenu(menu);
                        }
                    }
                    return LRESULT(0);
                }
            }
            WM_COMMAND => {
                let cmd = wparam.0 & 0xFFFF;
                match cmd {
                    CMD_SHOW => show_main_window(),
                    CMD_HIDE => hide_main_window(),
                    CMD_QUIT => {
                        unsafe {
                            let mut nid = NOTIFYICONDATAW {
                                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                                hWnd: hwnd,
                                uID: TRAY_UID,
                                ..Default::default()
                            };
                            let _ = Shell_NotifyIconW(NIM_DELETE, &mut nid);
                        }
                        std::process::exit(0);
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                unsafe {
                    let mut nid = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: hwnd,
                        uID: TRAY_UID,
                        ..Default::default()
                    };
                    let _ = Shell_NotifyIconW(NIM_DELETE, &mut nid);
                    PostQuitMessage(0);
                }
                return LRESULT(0);
            }
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    impl SystemTray {
        pub fn start() -> Self {
            if TRAY_RUNNING.swap(true, Ordering::AcqRel) {
                return Self { thread: None };
            }
            let handle = thread::Builder::new()
                .name("bt-tray".into())
                .spawn(|| unsafe {
                    let hinst = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
                    let cls_name = w!("BtNativeTrayHiddenWindow");
                    let wc = WNDCLASSW {
                        lpfnWndProc: Some(tray_wnd_proc),
                        hInstance: hinst.into(),
                        lpszClassName: cls_name,
                        ..Default::default()
                    };
                    let _ = RegisterClassW(&wc);
                    let Ok(hwnd) = CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        cls_name,
                        w!("BT-Native Tray"),
                        WINDOW_STYLE::default(),
                        0,
                        0,
                        0,
                        0,
                        None,
                        None,
                        Some(hinst.into()),
                        None,
                    ) else {
                        TRAY_RUNNING.store(false, Ordering::Release);
                        return;
                    };
                    TRAY_HWND.store(hwnd.0 as isize, Ordering::Release);

                    let mut nid = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: hwnd,
                        uID: TRAY_UID,
                        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                        uCallbackMessage: WM_TRAY_ICON,
                        hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
                        ..Default::default()
                    };
                    let tip: Vec<u16> = "BT-Native · Multi-Server SSH & Panel Workbench"
                        .encode_utf16()
                        .collect();
                    let n = tip.len().min(nid.szTip.len() - 1);
                    nid.szTip[..n].copy_from_slice(&tip[..n]);
                    let _ = Shell_NotifyIconW(NIM_ADD, &nid);

                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    let _ = DestroyWindow(hwnd);
                    TRAY_HWND.store(0, Ordering::Release);
                    TRAY_RUNNING.store(false, Ordering::Release);
                })
                .ok();
            Self { thread: handle }
        }

        pub fn hide_to_tray() {
            hide_main_window();
        }
    }

    impl Drop for SystemTray {
        fn drop(&mut self) {
            let raw = TRAY_HWND.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let hwnd = HWND(raw as *mut std::ffi::c_void);
                    let _ = PostMessageW(Some(hwnd), WM_DESTROY, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    pub struct SystemTray;

    impl SystemTray {
        pub fn start() -> Self {
            Self
        }

        pub fn hide_to_tray() {}
    }
}

pub use imp::SystemTray;
