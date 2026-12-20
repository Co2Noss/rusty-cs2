//! Windows tray icon and main-window helpers for the custom title bar.
//!
//! The tray icon lives in a small hidden window on its own thread and offers
//! "Open RustRPC" and "Quit RustRPC". Hiding and showing the eframe window
//! uses plain Win32 calls, so it also works while the window is hidden and
//! egui is not repainting.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    type Hwnd = *mut c_void;
    type Hinstance = *mut c_void;
    type Hicon = *mut c_void;

    const TITLE: &str = "RustRPC — CS2 Rich Presence Controller";
    const TRAY_CLASS: &str = "RustRPC_TrayWindow";

    const WM_NULL: u32 = 0x0000;
    const WM_DESTROY: u32 = 0x0002;
    const WM_CLOSE: u32 = 0x0010;
    const WM_PAINT: u32 = 0x000F;
    const WM_NCDESTROY: u32 = 0x0082;
    const WM_COMMAND: u32 = 0x0111;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_APP: u32 = 0x8000;
    const TRAY_CALLBACK: u32 = WM_APP + 1;

    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;

    const NIM_ADD: u32 = 0;
    const NIM_DELETE: u32 = 2;
    const NIF_MESSAGE: u32 = 1;
    const NIF_ICON: u32 = 2;
    const NIF_TIP: u32 = 4;

    const MENU_ID_OPEN: u32 = 1;
    const MENU_ID_QUIT: u32 = 2;
    const MF_STRING: u32 = 0x0000;
    const MF_SEPARATOR: u32 = 0x0800;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const TPM_BOTTOMALIGN: u32 = 0x0020;
    const TPM_RETURNCMD: u32 = 0x0100;

    const SM_CXSMICON: i32 = 49;
    const SUBCLASS_ID: usize = 0x5250_4331;

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Hinstance,
        h_icon: Hicon,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: Hwnd,
        u_id: u32,
        u_flags: u32,
        u_callback_message: u32,
        h_icon: Hicon,
        sz_tip: [u16; 128],
        dw_state: u32,
        dw_state_mask: u32,
        sz_info: [u16; 256],
        u_version: u32,
        sz_info_title: [u16; 64],
        dw_info_flags: u32,
        guid_item: Guid,
        h_balloon_icon: Hicon,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: Hinstance,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> isize;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(exit_code: i32);
        fn PostMessageW(hwnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> i32;
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn GetCursorPos(pt: *mut Point) -> i32;
        fn CreatePopupMenu() -> *mut c_void;
        fn AppendMenuW(menu: *mut c_void, flags: u32, id: usize, text: *const u16) -> i32;
        fn TrackPopupMenu(
            menu: *mut c_void,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: Hwnd,
            rect: *const c_void,
        ) -> i32;
        fn DestroyMenu(menu: *mut c_void) -> i32;
        fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
        fn IsWindow(hwnd: Hwnd) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn EnumWindows(callback: unsafe extern "system" fn(Hwnd, isize) -> i32, l_param: isize)
            -> i32;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn GetWindowTextW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
        fn CreateIconFromResourceEx(
            bits: *const u8,
            size: u32,
            icon: i32,
            version: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> Hicon;
        fn DestroyIcon(icon: Hicon) -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(message: u32, data: *const NotifyIconDataW) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn GetModuleHandleW(name: *const u16) -> Hinstance;
    }

    type SubclassProc =
        Option<unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize>;

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(hwnd: Hwnd, proc: SubclassProc, id: usize, data: usize) -> i32;
        fn RemoveWindowSubclass(hwnd: Hwnd, proc: SubclassProc, id: usize) -> i32;
        fn DefSubclassProc(hwnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> isize;
    }

    static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);
    static MENU_OPEN: AtomicBool = AtomicBool::new(false);
    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    static WATCHED_HWND: AtomicIsize = AtomicIsize::new(0);
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static TRAY_ICON: AtomicIsize = AtomicIsize::new(0);
    static ICON_BYTES_PTR: AtomicUsize = AtomicUsize::new(0);
    static ICON_BYTES_LEN: AtomicUsize = AtomicUsize::new(0);
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // -----------------------------------------------------------------------
    // Main window show / hide
    // -----------------------------------------------------------------------

    unsafe extern "system" fn enum_main_proc(hwnd: Hwnd, l_param: isize) -> i32 {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != GetCurrentProcessId() {
            return 1;
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == TITLE {
            *(l_param as *mut Hwnd) = hwnd;
            return 0;
        }
        1
    }

    fn find_main_window() -> Hwnd {
        let cached = MAIN_HWND.load(Ordering::Relaxed) as Hwnd;
        if !cached.is_null() && unsafe { IsWindow(cached) } != 0 {
            return cached;
        }
        let mut found: Hwnd = null_mut();
        unsafe {
            EnumWindows(enum_main_proc, &mut found as *mut Hwnd as isize);
        }
        if !found.is_null() {
            MAIN_HWND.store(found as isize, Ordering::Relaxed);
        }
        found
    }

    /// A hidden window gets no paint message from the normal repaint
    /// request, so eframe never runs a frame and never handles a close
    /// request. Post one paint message after any close request to a hidden
    /// window, so eframe sees it and runs its close logic.
    unsafe extern "system" fn main_subclass_proc(
        hwnd: Hwnd,
        msg: u32,
        w_param: usize,
        l_param: isize,
        _id: usize,
        _data: usize,
    ) -> isize {
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(main_subclass_proc), SUBCLASS_ID);
            WATCHED_HWND.store(0, Ordering::Relaxed);
        }
        let result = DefSubclassProc(hwnd, msg, w_param, l_param);
        if msg == WM_CLOSE && IsWindowVisible(hwnd) == 0 {
            PostMessageW(hwnd, WM_PAINT, 0, 0);
        }
        result
    }

    /// Caches the main window handle and watches its close requests. Must
    /// be called from the main window's thread.
    pub fn watch_main_window() {
        if MAIN_HWND.load(Ordering::Relaxed) == 0 {
            find_main_window();
        }
        let hwnd = MAIN_HWND.load(Ordering::Relaxed) as Hwnd;
        if hwnd.is_null() || WATCHED_HWND.load(Ordering::Relaxed) == hwnd as isize {
            return;
        }
        unsafe {
            if SetWindowSubclass(hwnd, Some(main_subclass_proc), SUBCLASS_ID, 0) != 0 {
                WATCHED_HWND.store(hwnd as isize, Ordering::Relaxed);
            }
        }
    }

    /// Shows the main window again (from the tray icon).
    pub fn show_main_window() {
        let hwnd = find_main_window();
        if hwnd.is_null() {
            return;
        }
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
    }

    /// Hides the main window to the tray. The app keeps running.
    pub fn hide_main_window() {
        let hwnd = find_main_window();
        if hwnd.is_null() {
            return;
        }
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }

    /// True after the tray menu asked the app to quit. The close request is
    /// then a real quit, not "hide to tray".
    pub fn quit_requested() -> bool {
        QUIT_REQUESTED.load(Ordering::Relaxed)
    }

    fn request_quit() {
        QUIT_REQUESTED.store(true, Ordering::Relaxed);
        let hwnd = find_main_window();
        if !hwnd.is_null() {
            // The main window's subclass proc wakes a hidden window so
            // eframe handles this close request as a real quit.
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        } else {
            std::process::exit(0);
        }
    }

    // -----------------------------------------------------------------------
    // Tray icon
    // -----------------------------------------------------------------------

    /// Picks the icon image closest to `target` pixels from an .ico file and
    /// returns its raw image bytes (PNG or DIB, as stored in the file).
    fn ico_entry(data: &'static [u8], target: i32) -> Option<&'static [u8]> {
        if data.len() < 6 {
            return None;
        }
        let count = u16::from_le_bytes([data[4], data[5]]) as usize;
        if count == 0 || data.len() < 6 + count * 16 {
            return None;
        }
        let mut best: Option<((i32, i32), &'static [u8])> = None;
        for i in 0..count {
            let entry = &data[6 + i * 16..6 + i * 16 + 16];
            let width = if entry[0] == 0 { 256 } else { entry[0] as i32 };
            let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
            let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
            if size == 0 || offset + size > data.len() {
                continue;
            }
            let key = if width == target {
                (0, 0)
            } else if width < target {
                (1, -width)
            } else {
                (2, width)
            };
            if best.as_ref().is_none_or(|(best_key, _)| key < *best_key) {
                best = Some((key, &data[offset..offset + size]));
            }
        }
        best.map(|(_, bytes)| bytes)
    }

    unsafe fn icon_from_ico(data: &'static [u8], target: i32) -> Hicon {
        let Some(image) = ico_entry(data, target) else {
            return null_mut();
        };
        // fIcon = TRUE, version 0x00030000 (Vista and later), default color.
        let icon =
            CreateIconFromResourceEx(image.as_ptr(), image.len() as u32, 1, 0x0003_0000, target, target, 0);
        if icon.is_null() {
            CreateIconFromResourceEx(image.as_ptr(), image.len() as u32, 1, 0x0003_0000, 0, 0, 0)
        } else {
            icon
        }
    }

    unsafe fn add_tray_icon(hwnd: Hwnd) -> bool {
        let mut hicon = TRAY_ICON.load(Ordering::Relaxed) as Hicon;
        if hicon.is_null() {
            let ptr = ICON_BYTES_PTR.load(Ordering::Relaxed) as *const u8;
            let len = ICON_BYTES_LEN.load(Ordering::Relaxed);
            if ptr.is_null() || len == 0 {
                return false;
            }
            let bytes: &'static [u8] = std::slice::from_raw_parts(ptr, len);
            let size = GetSystemMetrics(SM_CXSMICON).max(16);
            hicon = icon_from_ico(bytes, size);
            if hicon.is_null() {
                return false;
            }
            TRAY_ICON.store(hicon as isize, Ordering::Relaxed);
        }
        let mut nid: NotifyIconDataW = std::mem::zeroed();
        nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = hwnd;
        nid.u_id = 1;
        nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.u_callback_message = TRAY_CALLBACK;
        nid.h_icon = hicon;
        let tip = wide(TITLE);
        let n = tip.len().min(nid.sz_tip.len() - 1);
        nid.sz_tip[..n].copy_from_slice(&tip[..n]);
        Shell_NotifyIconW(NIM_ADD, &nid) != 0
    }

    unsafe fn remove_tray_icon(hwnd: Hwnd) {
        let mut nid: NotifyIconDataW = std::mem::zeroed();
        nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = hwnd;
        nid.u_id = 1;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }

    unsafe fn show_tray_menu(hwnd: Hwnd) {
        // Do not stack menus when a second menu request arrives while one is
        // open.
        if MENU_OPEN.swap(true, Ordering::SeqCst) {
            return;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            MENU_OPEN.store(false, Ordering::SeqCst);
            return;
        }
        let open = wide("Open RustRPC");
        let quit = wide("Quit RustRPC");
        AppendMenuW(menu, MF_STRING, MENU_ID_OPEN as usize, open.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, MENU_ID_QUIT as usize, quit.as_ptr());
        let mut pt = Point { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        MENU_OPEN.store(false, Ordering::SeqCst);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        if cmd == MENU_ID_OPEN as i32 {
            show_main_window();
        } else if cmd == MENU_ID_QUIT as i32 {
            request_quit();
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: Hwnd,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        if msg == TRAY_CALLBACK {
            match (l_param & 0xFFFF) as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show_main_window(),
                // Classic tray icons report a right click as WM_RBUTTONUP.
                WM_RBUTTONUP => show_tray_menu(hwnd),
                _ => {}
            }
            return 0;
        }
        if msg == WM_COMMAND {
            match (w_param & 0xFFFF) as u32 {
                MENU_ID_OPEN => show_main_window(),
                MENU_ID_QUIT => request_quit(),
                _ => {}
            }
            return 0;
        }
        if msg == WM_CLOSE {
            DestroyWindow(hwnd);
            return 0;
        }
        if msg == WM_DESTROY {
            remove_tray_icon(hwnd);
            let hicon = TRAY_ICON.swap(0, Ordering::Relaxed) as Hicon;
            if !hicon.is_null() {
                DestroyIcon(hicon);
            }
            PostQuitMessage(0);
            return 0;
        }
        let taskbar_msg = TASKBAR_CREATED.load(Ordering::Relaxed);
        if taskbar_msg != 0 && msg == taskbar_msg {
            // Explorer restarted: add the tray icon again.
            add_tray_icon(hwnd);
            return 0;
        }
        DefWindowProcW(hwnd, msg, w_param, l_param)
    }

    fn tray_thread(ready: mpsc::Sender<isize>) {
        unsafe {
            let hinstance = GetModuleHandleW(null());
            let class_name = wide(TRAY_CLASS);
            let window_name = wide("RustRPC Tray");
            let wc = WndClassW {
                style: 0,
                lpfn_wnd_proc: Some(tray_wnd_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinstance,
                h_icon: null_mut(),
                h_cursor: null_mut(),
                hbr_background: null_mut(),
                lpsz_menu_name: null(),
                lpsz_class_name: class_name.as_ptr(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinstance,
                null_mut(),
            );
            if hwnd.is_null() {
                let _ = ready.send(0);
                return;
            }
            TRAY_HWND.store(hwnd as isize, Ordering::Relaxed);
            let taskbar_name = wide("TaskbarCreated");
            let taskbar_msg = RegisterWindowMessageW(taskbar_name.as_ptr());
            TASKBAR_CREATED.store(taskbar_msg, Ordering::Relaxed);
            let _ = ready.send(hwnd as isize);
            add_tray_icon(hwnd);
            let mut msg: Msg = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            TRAY_HWND.store(0, Ordering::Relaxed);
        }
    }

    /// A running tray icon. Dropping it removes the icon and stops its thread.
    pub struct Tray {
        hwnd: isize,
        thread: Option<JoinHandle<()>>,
    }

    impl Tray {
        /// Starts the tray icon with `icon` (the bytes of an .ico file). The
        /// bytes must live for the rest of the program (`include_bytes!`).
        pub fn start(icon: &'static [u8]) -> Option<Tray> {
            ICON_BYTES_PTR.store(icon.as_ptr() as usize, Ordering::Relaxed);
            ICON_BYTES_LEN.store(icon.len(), Ordering::Relaxed);
            let (tx, rx) = mpsc::channel::<isize>();
            let thread = thread::spawn(move || tray_thread(tx));
            match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(hwnd) if hwnd != 0 => Some(Tray {
                    hwnd,
                    thread: Some(thread),
                }),
                _ => None,
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            if self.hwnd != 0 {
                unsafe {
                    PostMessageW(self.hwnd as Hwnd, WM_CLOSE, 0, 0);
                }
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn embedded_icon_has_expected_sizes() {
            let ico: &'static [u8] = include_bytes!("../assets/icon.ico");
            for size in [16, 24, 32, 48, 64, 128, 256] {
                let entry = ico_entry(ico, size).unwrap_or_else(|| panic!("missing {size}px icon"));
                assert!(!entry.is_empty());
            }
            // Falls back to the nearest size when the exact one is missing.
            assert!(ico_entry(ico, 20).is_some());
            assert!(ico_entry(&[], 32).is_none());
            assert!(ico_entry(&[0u8; 10], 32).is_none());
            assert!(ico_entry(&[0u8; 6], 32).is_none());
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct Tray;

    impl Tray {
        pub fn start(_icon: &'static [u8]) -> Option<Tray> {
            None
        }
    }

    pub fn watch_main_window() {}
    pub fn show_main_window() {}
    pub fn hide_main_window() {}
    pub fn quit_requested() -> bool {
        false
    }
}

pub use imp::*;
