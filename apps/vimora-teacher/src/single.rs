//! One teacher per computer. A second start (desktop shortcut, menu, autostart) doesn't open a
//! second teacher — it asks the running one to show its window and exits.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

/// Local-only port the running teacher listens on for "show yourself".
const PORT: u16 = 47803;

/// `Some(listener)`: we are the first teacher. `None`: another one is running and was asked
/// to come to the front (the caller should exit).
pub fn claim() -> Option<TcpListener> {
    if std::env::var_os("VIMORA_SCREENSHOT").is_some() || std::env::var_os("VIMORA_MULTI").is_some()
    {
        // Dev runs next to a live teacher.
        return TcpListener::bind(("127.0.0.1", 0)).ok();
    }
    match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(l) => Some(l),
        Err(_) => {
            if let Ok(mut s) =
                TcpStream::connect_timeout(&([127, 0, 0, 1], PORT).into(), Duration::from_secs(2))
            {
                let _ = s.write_all(b"show");
            }
            None
        }
    }
}

#[cfg(windows)]
static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Remember the actual root HWND, not a title lookup that could match another program.
pub fn register_window(cc: &eframe::CreationContext<'_>) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = cc.window_handle() {
            if let RawWindowHandle::Win32(handle) = handle.as_raw() {
                WINDOW.store(handle.hwnd.get(), std::sync::atomic::Ordering::Release);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = cc;
}

/// Hidden Windows windows don't necessarily receive RedrawRequested. Wake the native window
/// before asking egui to process its pending viewport commands.
pub fn show_window(ctx: &eframe::egui::Context) {
    #[cfg(windows)]
    native_wake(false);
    use eframe::egui::{ViewportCommand as V, ViewportId};
    for cmd in [V::Visible(true), V::Minimized(false), V::Focus] {
        ctx.send_viewport_cmd_to(ViewportId::ROOT, cmd);
    }
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// Call only after setting the application's explicit-quit flag.
pub fn close_window(ctx: &eframe::egui::Context) {
    use eframe::egui::{ViewportCommand as V, ViewportId};
    ctx.send_viewport_cmd_to(ViewportId::ROOT, V::Close);
    #[cfg(windows)]
    native_wake(true);
    ctx.request_repaint_of(ViewportId::ROOT);
}

#[cfg(windows)]
fn native_wake(close: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, PostMessageW, SetForegroundWindow, ShowWindowAsync, SW_RESTORE,
        WM_CLOSE,
    };
    let hwnd = WINDOW.load(std::sync::atomic::Ordering::Acquire) as *mut std::ffi::c_void;
    if hwnd.is_null() {
        return;
    }
    // Only touch our own window even if an HWND were recycled during shutdown.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() {
            return;
        }
        ShowWindowAsync(hwnd, SW_RESTORE);
        if close {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        } else {
            SetForegroundWindow(hwnd);
        }
    }
}

/// Brings the window back whenever another start knocks.
pub fn serve(listener: TcpListener, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut buf = [0u8; 4];
            let mut s = stream;
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            if s.read_exact(&mut buf).is_ok() && &buf == b"show" {
                show_window(&ctx);
            }
        }
    });
}
