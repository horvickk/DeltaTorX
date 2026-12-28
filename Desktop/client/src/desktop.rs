//! Windows shell integration belongs to the unelevated UI process. The
//! subclass runs on the window thread and never owns Rust app references.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    io,
    mem::zeroed,
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};
use windows_sys::Win32::{
    Foundation::*,
    System::Registry::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const EVENT: u32 = WM_APP + 531;
const HIDE: u32 = EVENT + 1;
const QUIT: u32 = EVENT + 2;
static REGISTERED: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static RESTART: AtomicU32 = AtomicU32::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn run_key() -> Vec<u16> {
    wide(r"Software\Microsoft\Windows\CurrentVersion\Run")
}
fn command() -> io::Result<Vec<u16>> {
    let exe = std::env::current_exe()?;
    let mut value = vec![b'"' as u16];
    value.extend(exe.as_os_str().encode_wide());
    value.extend(wide("\" --startup"));
    if value.len() > 260 {
        return Err(io::Error::other(
            "Path too long for Windows sign-in. Move DeltaTorX to a shorter path.",
        ));
    }
    Ok(value)
}
fn query(key: &[u16], name: &[u16]) -> io::Result<Option<Vec<u16>>> {
    let mut buf = vec![0u16; 1024];
    let mut bytes = 2048;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if rc == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    buf.truncate((bytes / 2) as usize);
    Ok(Some(buf))
}
pub fn startup() -> bool {
    let Ok(value) = command() else { return false };
    query(&run_key(), &wide("DeltaTorX"))
        .ok()
        .flatten()
        .as_ref()
        == Some(&value)
}
fn register(key: &[u16], name: &[u16], on: bool) -> io::Result<()> {
    let cmd = command()?;
    let previous = query(key, name)?;
    if !on && previous.as_ref() != Some(&cmd) {
        return Ok(());
    }
    let code = unsafe {
        if on {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                cmd.as_ptr().cast(),
                (cmd.len() * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr())
        }
    };
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}
pub fn set_startup(on: bool) -> io::Result<()> {
    register(&run_key(), &wide("DeltaTorX"), on)
}

unsafe fn notify(hwnd: HWND, op: NOTIFY_ICON_MESSAGE, tip: &str) -> bool {
    let mut n: NOTIFYICONDATAW = zeroed();
    n.cbSize = std::mem::size_of_val(&n) as u32;
    n.hWnd = hwnd;
    n.uID = 1;
    n.uCallbackMessage = EVENT;
    n.uFlags = NIF_TIP | NIF_MESSAGE;
    for (slot, ch) in n.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
        *slot = ch
    }
    if op == NIM_ADD {
        n.uFlags |= NIF_ICON;
        n.hIcon = SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0) as HICON;
        if n.hIcon.is_null() {
            n.hIcon = LoadIconW(null_mut(), IDI_APPLICATION)
        }
    }
    Shell_NotifyIconW(op, &n) != 0
}
unsafe fn restore(hwnd: HWND) {
    ShowWindow(hwnd, SW_RESTORE);
    SetForegroundWindow(hwnd);
}
pub fn show_existing() {
    unsafe {
        let hwnd = FindWindowW(null(), wide("DeltaTorX").as_ptr());
        if !hwnd.is_null() {
            restore(hwnd);
        }
    }
}
unsafe extern "system" fn events(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg != 0 && msg == RESTART.load(Ordering::Relaxed) {
        let added = notify(hwnd, NIM_ADD, "DeltaTorX");
        REGISTERED.store(added, Ordering::Relaxed);
        if !added {
            restore(hwnd)
        }
        return 0;
    }
    match msg {
        // Let Windows handle minimize. Without a tray icon, closing must
        // still exit so the user cannot be left with an inaccessible window.
        WM_CLOSE | HIDE if REGISTERED.load(Ordering::Relaxed) => {
            ShowWindow(hwnd, SW_HIDE);
            return 0;
        }
        // Deliver Quit to winit as a normal close without re-entering our
        // WM_CLOSE handler. This lets the session worker restore networking.
        QUIT => return DefSubclassProc(hwnd, WM_CLOSE, 0, 0),
        EVENT if wp == 1 => {
            match lp as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => restore(hwnd),
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let menu = CreatePopupMenu();
                    if menu.is_null() {
                        restore(hwnd);
                        return 0;
                    }
                    AppendMenuW(menu, MF_STRING, 1, wide("Open DeltaTorX").as_ptr());
                    AppendMenuW(menu, MF_STRING, 2, wide("Disconnect").as_ptr());
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    AppendMenuW(menu, MF_STRING, 3, wide("Quit").as_ptr());
                    let mut pt = zeroed();
                    GetCursorPos(&mut pt);
                    SetForegroundWindow(hwnd);
                    let item = TrackPopupMenu(
                        menu,
                        TPM_RETURNCMD | TPM_RIGHTBUTTON,
                        pt.x,
                        pt.y,
                        0,
                        hwnd,
                        null(),
                    );
                    DestroyMenu(menu);
                    PostMessageW(hwnd, WM_NULL, 0, 0);
                    match item {
                        1 => restore(hwnd),
                        2 => {
                            STOP.store(true, Ordering::Release);
                            restore(hwnd);
                        }
                        3 => {
                            restore(hwnd);
                            PostMessageW(hwnd, QUIT, 0, 0);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            return 0;
        }
        WM_NCDESTROY => {
            REGISTERED.store(false, Ordering::Relaxed);
            notify(hwnd, NIM_DELETE, "");
            RemoveWindowSubclass(hwnd, Some(events), 1);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}
pub struct Tray {
    window: isize,
    last: String,
    start_hidden: bool,
}
impl Tray {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_tray: bool) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = cc.window_handle().ok()?.as_raw() else {
            return None;
        };
        let window = handle.hwnd.get();
        unsafe {
            let hwnd = window as HWND;
            if SetWindowSubclass(hwnd, Some(events), 1, 0) == 0 {
                return None;
            }
            RESTART.store(
                RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                Ordering::Relaxed,
            );
            if !notify(hwnd, NIM_ADD, "DeltaTorX") {
                RemoveWindowSubclass(hwnd, Some(events), 1);
                return None;
            }
        }
        REGISTERED.store(true, Ordering::Relaxed);
        Some(Self {
            window,
            last: String::new(),
            start_hidden: startup_tray && std::env::args().nth(1).as_deref() == Some("--startup"),
        })
    }
    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.window as HWND) != 0 && IsIconic(self.window as HWND) == 0 }
    }
    pub fn tick(&mut self, status: &str) -> bool {
        let hwnd = self.window as HWND;
        if !REGISTERED.load(Ordering::Relaxed) {
            let added = unsafe { notify(hwnd, NIM_ADD, "DeltaTorX") };
            REGISTERED.store(added, Ordering::Relaxed);
        }
        if status != self.last {
            self.last = status.to_string();
            unsafe {
                notify(hwnd, NIM_MODIFY, &format!("DeltaTorX  ·  {status}"));
            }
        }
        if std::mem::take(&mut self.start_hidden) {
            unsafe {
                PostMessageW(hwnd, HIDE, 0, 0);
            }
        }
        STOP.swap(false, Ordering::AcqRel)
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let hwnd = self.window as HWND;
            if IsWindow(hwnd) != 0 {
                notify(hwnd, NIM_DELETE, "");
                RemoveWindowSubclass(hwnd, Some(events), 1);
            }
        }
    }
}

#[test]
fn startup_value_round_trip() {
    if std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted") {
        return;
    }
    let key = wide(r"Software\DeltaTorX\Tests");
    let name = wide(&format!("Startup{}", std::process::id()));
    register(&key, &name, true).unwrap();
    let value = query(&key, &name).unwrap();
    register(&key, &name, false).unwrap();
    assert_eq!(value, Some(command().unwrap()));
    assert_eq!(query(&key, &name).unwrap(), None);
}

#[test]
fn minimize_keeps_taskbar_close_hides_and_quit_exits() {
    if std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted") {
        return;
    }
    unsafe {
        // Use the actual subclass on an isolated HWND, without Explorer automation.
        let hwnd = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("DeltaTorX tray smoke test").as_ptr(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            160,
            80,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!hwnd.is_null());
        assert_ne!(SetWindowSubclass(hwnd, Some(events), 1, 0), 0);
        let icon = notify(hwnd, NIM_ADD, "DeltaTorX test");
        REGISTERED.store(true, Ordering::Relaxed);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        assert_ne!(IsWindowVisible(hwnd), 0);
        SendMessageW(hwnd, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
        assert_ne!(IsWindowVisible(hwnd), 0);
        assert_ne!(IsIconic(hwnd), 0);
        let mut msg = zeroed();
        assert_eq!(PeekMessageW(&mut msg, hwnd, HIDE, HIDE, PM_REMOVE), 0);
        restore(hwnd);
        assert_eq!(IsIconic(hwnd), 0);
        for message in [WM_CLOSE, HIDE] {
            SendMessageW(hwnd, message, 0, 0);
            assert_ne!(IsWindow(hwnd), 0);
            assert_eq!(IsWindowVisible(hwnd), 0);
            SendMessageW(hwnd, EVENT, 1, WM_LBUTTONUP as isize);
            assert_ne!(IsWindowVisible(hwnd), 0);
        }
        SendMessageW(hwnd, QUIT, 0, 0);
        assert_eq!(IsWindow(hwnd), 0);
        assert!(!REGISTERED.load(Ordering::Relaxed));
        println!(
            "Taskbar minimize, close to tray, restore and quit passed. Shell accepted icon: {icon}"
        );
    }
}
