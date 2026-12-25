//! 系统托盘（对齐 llama-gui-yf / AI-GUI-Server-YF 的机制）：tray-icon crate，
//! × / 最小化收进托盘，托盘菜单「打开控制台 / 退出」。事件不接 winit 循环，
//! 由后台线程每帧 try_recv 轮询（eframe 不暴露 EventLoopProxy，轮询侵入最小）。

use std::sync::Mutex;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub const MENU_OPEN: &str = "open";
pub const MENU_EXIT: &str = "quit";

static OPEN_ID: Mutex<Option<tray_icon::menu::MenuId>> = Mutex::new(None);
static QUIT_ID: Mutex<Option<tray_icon::menu::MenuId>> = Mutex::new(None);

use std::sync::atomic::{AtomicBool, Ordering};
static SHOW_REQ: AtomicBool = AtomicBool::new(false);

const WM_HOTKEY: u32 = 0x0312;
const MOD_CONTROL: u32 = 0x0002;
const MOD_ALT: u32 = 0x0001;
const HOTKEY_ID: u32 = 1;
const VK_S: u32 = 0x53;

#[cfg(windows)]
extern "system" {
    fn RegisterClassExW(lp: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(ex: u32, cls: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, inst: isize, param: *const u16) -> isize;
    fn DefWindowProcW(h: isize, m: u32, w: isize, l: isize) -> isize;
    fn GetModuleHandleW(n: *const u16) -> isize;
    fn RegisterHotKey(h: isize, id: u32, fs: u32, vk: u32) -> i32;
    fn UnregisterHotKey(h: isize, id: u32) -> i32;
    fn DestroyWindow(h: isize) -> i32;
    fn GetLastError() -> u32;
    fn GetCurrentProcessId() -> u32;
    fn EnumWindows(cb: Option<extern "system" fn(isize, isize) -> i32>, lp: isize) -> i32;
    fn GetWindowThreadProcessId(h: isize, pid: *mut u32) -> u32;
    fn GetWindowRect(h: isize, r: *mut RECT0) -> i32;
    fn IsWindowVisible(h: isize) -> i32;
    fn LoadIconW(inst: isize, name: *const u16) -> isize;
    fn SendMessageW(h: isize, msg: u32, wp: isize, lp: isize) -> isize;
}

#[cfg(windows)]
#[repr(C)]
struct RECT0 {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(windows)]
const WM_SETICON: u32 = 0x0080;

#[cfg(windows)]
static MAIN_HWND: Mutex<isize> = Mutex::new(0);

#[cfg(windows)]
extern "system" fn enum_cb(h: isize, _lp: isize) -> i32 {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == GetCurrentProcessId() {
            let mut r = RECT0 { left: 0, top: 0, right: 0, bottom: 0 };
            GetWindowRect(h, &mut r);
            if IsWindowVisible(h) != 0 && (r.right - r.left) > 300 {
                *MAIN_HWND.lock().unwrap() = h;
                return 0;
            }
        }
        1
    }
}

/// Force the exe's embedded icon onto the main window so the taskbar button
/// shows it even when the framework's window-icon path leaves it blank.
#[cfg(windows)]
/// Returns true once the icon has been forced onto a found main window.
/// Call every frame until it returns true (the window may not be visible on
/// the first frame).
pub fn force_main_window_icon() -> bool {
    unsafe {
        EnumWindows(Some(enum_cb), 0);
        let hwnd = *MAIN_HWND.lock().unwrap();
        if hwnd == 0 {
            return false;
        }
        let hinst = GetModuleHandleW(std::ptr::null());
        let hicon = LoadIconW(hinst, 1 as *const u16);
        hk_log(&format!("force_icon: hwnd={hwnd} hinst={hinst} hicon={hicon} err={}", GetLastError()));
        if hicon != 0 {
            SendMessageW(hwnd, WM_SETICON, 0, hicon); // ICON_SMALL
            SendMessageW(hwnd, WM_SETICON, 1, hicon); // ICON_BIG
            return true;
        }
        false
    }
}

#[cfg(windows)]
#[repr(C)]
struct WNDCLASSEXW {
    cb_size: u32,
    style: u32,
    lpfnWndProc: isize,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: isize,
    hIcon: isize,
    hCursor: isize,
    hbrBackground: isize,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
    hIconSm: isize,
}

#[cfg(windows)]
extern "system" fn hotkey_proc(hwnd: isize, msg: u32, wp: isize, lp: isize) -> isize {
    if msg == WM_HOTKEY {
        SHOW_REQ.store(true, Ordering::Relaxed);
        hk_log(&format!("WM_HOTKEY fired id={}", wp));
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn hk_log(msg: &str) {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let logs = dir.join("logs");
            let _ = std::fs::create_dir_all(&logs);
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(logs.join("hotkey.log")) {
                let _ = writeln!(f, "{}", msg);
            }
        }
    }
}

/// Hidden message window + global hotkey Ctrl+Alt+S: restores the window even
/// when the tray icon is not visible in the shell (guaranteed entry).
#[cfg(windows)]
fn create_hotkey_window() -> isize {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide("StrataConsoleHotkeyWnd");
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: hotkey_proc as isize,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc);
        let title = wide("");
        let hwnd = CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), 0x80000000, 0, 0, 0, 0, 0, 0, hinst, std::ptr::null());
        if hwnd != 0 {
            let r = RegisterHotKey(hwnd, HOTKEY_ID, MOD_CONTROL | MOD_ALT, VK_S);
            hk_log(&format!("hotkey window hwnd={hwnd} RegisterHotKey={r} err={}", unsafe { GetLastError() }));
        } else {
            hk_log(&format!("hotkey window create failed err={}", unsafe { GetLastError() }));
        }
        hwnd
    }
}

/// 32x32 RGBA icon: dark background with a blue->violet diagonal gradient
/// (same palette as monitor.html's favicon).
pub fn app_icon_rgba() -> (Vec<u8>, u32, u32) {
    let size: u32 = 32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let t = (x + y) as f32 / (2.0 * (size - 1) as f32);
            let r = (0x5b as f32 + (0x7d - 0x5b) as f32 * t) as u8;
            let g = (0xc0 as f32 + (0x6b - 0xc0) as f32 * t) as u8;
            let b = (0xff as f32 + (0xff - 0xff) as f32 * t) as u8;
            let i = ((y * size + x) * 4) as usize;
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = b;
            rgba[i + 3] = 255;
        }
    }
    (rgba, size, size)
}

pub fn egui_icon_data() -> egui::IconData {
    // Load the shared assets/icon.png (the "S" logo) for the window icon too.
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("assets/icon.png missing")
        .into_rgba8();
    let (w, h) = (img.width(), img.height());
    egui::IconData { rgba: img.into_raw(), width: w, height: h }
}

/// Keeps the TrayIcon and hotkey window alive; drop removes both.
pub struct Tray {
    _icon: TrayIcon,
    pub hk_hwnd: isize,
}

impl Drop for Tray {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if self.hk_hwnd != 0 {
                UnregisterHotKey(self.hk_hwnd, HOTKEY_ID);
                DestroyWindow(self.hk_hwnd);
            }
        }
    }
}

/// Build the tray icon + menu. Call on the thread that pumps messages.
pub fn build_tray(tooltip: &str) -> Result<Tray, String> {
    // Load the real PNG icon (like the reference app) rather than a procedural
    // buffer; some shells only render shell-loaded icons.
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .map_err(|e| format!("图标解码失败: {e}"))?
        .into_rgba8();
    let (w, h) = (img.width(), img.height());
    let icon = Icon::from_rgba(img.into_raw(), w, h).map_err(|e| format!("图标无效: {e}"))?;

    let open = MenuItem::new("打开控制台", true, None);
    let quit = MenuItem::new("退出", true, None);
    let menu = Menu::new();
    menu.append(&open).map_err(|e| format!("菜单创建失败: {e}"))?;
    menu.append(&quit).map_err(|e| format!("菜单创建失败: {e}"))?;
    *OPEN_ID.lock().unwrap() = Some(open.id().clone());
    *QUIT_ID.lock().unwrap() = Some(quit.id().clone());

    let icon = TrayIconBuilder::new()
        .with_tooltip(tooltip)
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .build()
        .map_err(|e| format!("托盘创建失败: {e}"))?;
    #[cfg(windows)]
    let hk_hwnd = create_hotkey_window();
    #[cfg(not(windows))]
    let hk_hwnd = 0isize;
    Ok(Tray { _icon: icon, hk_hwnd })
}

/// Poll one pending tray action; None if none. Menu events beat icon clicks.
pub fn poll_tray_events() -> Option<&'static str> {
    if SHOW_REQ.swap(false, Ordering::Relaxed) {
        return Some("click");
    }
    while let Ok(ev) = MenuEvent::receiver().try_recv() {
        let q = QUIT_ID.lock().unwrap().clone();
        let o = OPEN_ID.lock().unwrap().clone();
        if let Some(q) = &q {
            if ev.id == *q {
                return Some(MENU_EXIT);
            }
        }
        if let Some(o) = &o {
            if ev.id == *o {
                return Some(MENU_OPEN);
            }
        }
    }
    while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
        match ev {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => return Some("click"),
            TrayIconEvent::DoubleClick { .. } => return Some("click"),
            _ => {}
        }
    }
    None
}