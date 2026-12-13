//! The student program's tray icon: shows that Vimora is running. A click (left or right) opens
//! the small Vimora window in the middle of the screen (`vimora-student about`): version, the teacher computer,
//! updates. No "quit": the program must keep running.

use super::*;
use vimora_tray::{Event, Spec, Tray};

/// The open tray window (one at a time).
static WINDOW: Mutex<Option<std::process::Child>> = Mutex::new(None);

fn open_window(state: &Shared) {
    let mut w = WINDOW.lock().unwrap();
    // A click and a double click both open the window; the two events of one double click
    // must not open it twice (or close it again): a click right after the last one is ignored.
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < Duration::from_millis(700)) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    // Still open: it comes to the front again (a fresh copy replaces it), never piles up.
    if let Some(child) = w.as_mut() {
        let _ = child.kill();
        let _ = child.wait();
        *w = None;
    }
    let (teacher, connected) = {
        let s = state.lock().unwrap();
        (s.teacher.clone().unwrap_or_default(), s.connected)
    };
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("about")
        .env("VIMORA_TEACHER", teacher)
        .env("VIMORA_CONNECTED", if connected { "1" } else { "0" });
    match cmd.spawn() {
        Ok(child) => *w = Some(child),
        Err(e) => warn!("tray window: {e}"),
    }
}

pub(super) fn start(state: Shared) {
    let _ = std::thread::Builder::new()
        .name("student-tray".into())
        .spawn(move || {
            let Some(icons) = vimora_tray::brand_icons() else {
                return;
            };
            let version = format!("{} v{}", vimora_ui::PRODUCT_NAME, env!("CARGO_PKG_VERSION"));
            let st = state.clone();
            let Some(tray) = Tray::spawn(
                Spec {
                    id: "vimora-student",
                    title: vimora_ui::PRODUCT_NAME.into(),
                    tooltip: version.clone(),
                    icons,
                    items: vec![],
                },
                move |ev| {
                    if let Event::Click(..) = ev {
                        open_window(&st);
                    }
                },
            ) else {
                return;
            };
            let mut last = None;
            loop {
                let now = {
                    let s = state.lock().unwrap();
                    (s.connected, s.teacher.clone())
                };
                if last.as_ref() != Some(&now) {
                    let line = match &now {
                        (true, Some(t)) => format!("{version}\n{t}"),
                        _ => version.clone(),
                    };
                    tray.set_tooltip(line);
                    last = Some(now);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
}
