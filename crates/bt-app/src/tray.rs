//! Native OS System Tray support (Windows `Shell_NotifyIconW` notification-area icon & menu).
//! Restores / hides the main GPUI window via Win32 window title lookup and cleanly removes
//! the tray icon on application exit.

#[cfg(target_os = "windows")]
mod imp {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use std::thread::{self, JoinHandle};

    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
        DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetSystemMetrics,
        HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, LR_LOADFROMFILE, LoadIconW,
        LoadImageW, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
        RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SW_HIDE, SW_RESTORE,
        SetForegroundWindow, ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu,
        TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND, WM_DESTROY,
        WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_USER, WNDCLASSW,
    };
    use windows::core::{PCWSTR, w};

    const WM_TRAY_ICON: u32 = WM_USER + 42;
    const TRAY_UID: u32 = 1001;
    const CMD_SHOW: usize = 2001;
    const CMD_HIDE: usize = 2002;
    const CMD_QUIT: usize = 2003;

    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static TRAY_HICON: AtomicIsize = AtomicIsize::new(0);
    static TRAY_HICON_OWNED: AtomicBool = AtomicBool::new(false);
    static TRAY_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static TRAY_RUNNING: AtomicBool = AtomicBool::new(false);

    pub struct SystemTray {
        thread: Option<JoinHandle<()>>,
    }

    unsafe fn load_icon_from_path(path: &Path, cx: i32, cy: i32) -> Option<HICON> {
        if !path.is_file() {
            return None;
        }
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide.push(0);
        unsafe {
            LoadImageW(
                None,
                PCWSTR(wide.as_ptr()),
                IMAGE_ICON,
                cx,
                cy,
                LR_LOADFROMFILE | LR_DEFAULTCOLOR,
            )
            .ok()
            .filter(|h| !h.is_invalid() && !h.0.is_null())
            .map(|h| HICON(h.0))
        }
    }

    /// Loads the BT-Native application icon at the exact DPI-scaled system tray size.
    /// Returns `(hicon, owned)` where `owned == true` means caller should call `DestroyIcon`.
    unsafe fn load_tray_icon(hinst: HINSTANCE) -> (HICON, bool) {
        let cx = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let cy = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);

        // 1. Embedded icon resource #1 (compiled into the executable by build.rs)
        if let Ok(h) = unsafe {
            LoadImageW(
                Some(hinst),
                PCWSTR(1 as *const u16),
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR,
            )
        } && !h.is_invalid()
            && !h.0.is_null()
        {
            return (HICON(h.0), true);
        }

        // 2. Fallback: app.ico located next to the executable (portable / installed layout)
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
            && let Some(icon) = unsafe { load_icon_from_path(&dir.join("app.ico"), cx, cy) }
        {
            return (icon, true);
        }

        // 3. Fallback: repository asset path during development
        for candidate in [
            Path::new("assets/icon/app.ico").to_path_buf(),
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon/app.ico"),
        ] {
            if let Some(icon) = unsafe { load_icon_from_path(&candidate, cx, cy) } {
                return (icon, true);
            }
        }

        // 4. Last-resort shared system fallback icon
        let fallback = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default();
        (fallback, false)
    }

    unsafe fn add_or_update_tray_icon(hwnd: HWND, hicon: HICON) -> bool {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: hicon,
            ..Default::default()
        };
        let tip: Vec<u16> = "BT-Native · Multi-Server SSH & Panel Workbench"
            .encode_utf16()
            .collect();
        let n = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                true
            } else {
                Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool()
            }
        }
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
        let taskbar_created = TRAY_TASKBAR_CREATED.load(Ordering::Acquire);
        if taskbar_created != 0 && msg == taskbar_created {
            let raw_icon = TRAY_HICON.load(Ordering::Acquire);
            if raw_icon != 0 {
                let hicon = HICON(raw_icon as *mut std::ffi::c_void);
                let _ = unsafe { add_or_update_tray_icon(hwnd, hicon) };
            }
            return LRESULT(0);
        }

        match msg {
            WM_TRAY_ICON => {
                let event = (lparam.0 & 0xFFFF) as u32;
                if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
                    show_main_window();
                    return LRESULT(0);
                } else if event == WM_RBUTTONUP {
                    unsafe {
                        if let Ok(menu) = CreatePopupMenu() {
                            let _ =
                                AppendMenuW(menu, MF_STRING, CMD_SHOW, w!("显示 BT-Native 窗口"));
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
                            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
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
                    let raw_icon = TRAY_HICON.swap(0, Ordering::AcqRel);
                    if raw_icon != 0 && TRAY_HICON_OWNED.swap(false, Ordering::AcqRel) {
                        let _ = DestroyIcon(HICON(raw_icon as *mut std::ffi::c_void));
                    }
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
                    let taskbar_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
                    TRAY_TASKBAR_CREATED.store(taskbar_msg, Ordering::Release);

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

                    let (hicon, owned) = load_tray_icon(hinst.into());
                    TRAY_HICON.store(hicon.0 as isize, Ordering::Release);
                    TRAY_HICON_OWNED.store(owned, Ordering::Release);
                    if !add_or_update_tray_icon(hwnd, hicon) {
                        tracing::warn!("Shell_NotifyIconW(NIM_ADD) failed for system tray icon");
                    }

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

    #[cfg(test)]
    mod tests {
        use super::*;

        unsafe extern "system" fn test_wnd_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        #[test]
        fn loads_custom_app_icon_and_registers_tray_entry() {
            unsafe {
                let hinst = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
                let (hicon, owned) = load_tray_icon(hinst.into());
                assert!(!hicon.0.is_null(), "tray icon handle must not be null");
                assert!(owned, "expected custom app icon rather than IDI_APPLICATION fallback");

                let cls_name = w!("BtNativeTrayTestWindow");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(test_wnd_proc),
                    hInstance: hinst.into(),
                    lpszClassName: cls_name,
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    cls_name,
                    w!("BT-Native Tray Test"),
                    WINDOW_STYLE::default(),
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(hinst.into()),
                    None,
                )
                .expect("test tray window creation failed");

                assert!(
                    add_or_update_tray_icon(hwnd, hicon),
                    "Shell_NotifyIconW(NIM_ADD) must succeed"
                );
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: TRAY_UID,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = DestroyWindow(hwnd);
                if owned {
                    let _ = DestroyIcon(hicon);
                }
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
