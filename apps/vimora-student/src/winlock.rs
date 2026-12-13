//! Windows: the lock screen and the presentation drawn with plain Win32 / GDI.
//!
//! The GPU path (OpenGL / Direct3D through egui) left the screen black on some PCs — a
//! full-screen GPU window depends on the graphics driver. GDI draws on every Windows PC. The fade
//! in / out is the window's own transparency (a layered window), not a black veil.
//!
//! Lives inside `overlay` (shares its state, the stdin commands and the input hooks).

use super::{input_block, Mode, Shared};
use eframe::egui;
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vimora_ui::icons;
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const FADE_IN: f32 = 0.2;
const FADE_OUT: f32 = 0.15;

fn rgb(c: egui::Color32) -> COLORREF {
    c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16
}

fn mix(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    egui::Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The unlock code box (same rules as the egui version).
#[derive(Default)]
struct Code {
    entered: String,
    failures: u32,
    wrong_at: Option<Instant>,
    blocked_until: Option<Instant>,
    unlocked_at: Option<Instant>,
    typed_at: Option<Instant>,
}

struct State {
    shared: Arc<Mutex<Shared>>,
    started: Instant,
    code: Code,
    alpha: u8,
    /// Announce a successful visible paint once, not merely process/window creation.
    ready: bool,
    /// What was drawn last (redraw only when it changes).
    drawn: String,
    /// Background for this size (gradient, glow, corners).
    background: Option<(i32, i32, HDC, HBITMAP)>,
    /// Presentation frame as BGRA, with its size.
    frame: Option<(Vec<u8>, i32, i32)>,
    scale: f32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn font(height: f32, bold: bool, face: &str) -> HFONT {
    let f = wide(face);
    unsafe {
        CreateFontW(
            -(height.round() as i32),
            0,
            0,
            0,
            if bold { 700 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET as _,
            OUT_TT_PRECIS as _,
            CLIP_DEFAULT_PRECIS as _,
            CLEARTYPE_QUALITY as _,
            (DEFAULT_PITCH | FF_DONTCARE) as _,
            f.as_ptr(),
        )
    }
}

/// Text centred (horizontally) in `r`, wrapped; returns its height.
unsafe fn text(hdc: HDC, s: &str, f: HFONT, color: egui::Color32, r: RECT, flags: u32) -> i32 {
    let old = SelectObject(hdc, f as HGDIOBJ);
    SetTextColor(hdc, rgb(color));
    // Even an empty password field must point to actual UTF-16 storage. An empty Vec's
    // dangling pointer can be 0x2; never pass that across the Win32 text boundary.
    let mut w = wide(s);
    let len = (w.len() - 1) as i32;
    let mut calc = r;
    DrawTextW(hdc, w.as_mut_ptr(), len, &mut calc, flags | DT_CALCRECT);
    let h = calc.bottom - calc.top;
    let mut out = r;
    if flags & DT_SINGLELINE == 0 {
        out.bottom = out.top + h;
    }
    DrawTextW(hdc, w.as_mut_ptr(), len, &mut out, flags);
    SelectObject(hdc, old);
    h
}

unsafe fn fill(hdc: HDC, r: RECT, c: egui::Color32) {
    let b = CreateSolidBrush(rgb(c));
    FillRect(hdc, &r, b);
    DeleteObject(b as HGDIOBJ);
}

unsafe fn frame_rect(hdc: HDC, r: RECT, c: egui::Color32, width: i32) {
    for i in 0..width {
        let b = CreateSolidBrush(rgb(c));
        let rr = RECT {
            left: r.left + i,
            top: r.top + i,
            right: r.right - i,
            bottom: r.bottom - i,
        };
        FrameRect(hdc, &rr, b);
        DeleteObject(b as HGDIOBJ);
    }
}

unsafe fn circle(hdc: HDC, x: i32, y: i32, r: i32, c: egui::Color32) {
    let b = CreateSolidBrush(rgb(c));
    let ob = SelectObject(hdc, b as HGDIOBJ);
    let op = SelectObject(hdc, GetStockObject(NULL_PEN));
    Ellipse(hdc, x - r, y - r, x + r + 1, y + r + 1);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(b as HGDIOBJ);
}

/// Gradient, soft glow behind the icon and the corner brackets, drawn once per size.
unsafe fn make_background(screen: HDC, w: i32, h: i32, s: f32) -> (HDC, HBITMAP) {
    let p = vimora_ui::DARK;
    let dc = CreateCompatibleDC(screen);
    let bmp = CreateCompatibleBitmap(screen, w, h);
    SelectObject(dc, bmp as HGDIOBJ);
    let (top, bottom) = (vimora_ui::LOCK_TOP, vimora_ui::LOCK_BOTTOM);
    let step = 4;
    let mut y = 0;
    while y < h {
        let c = mix(top, bottom, y as f32 / h.max(1) as f32);
        fill(
            dc,
            RECT {
                left: 0,
                top: y,
                right: w,
                bottom: y + step,
            },
            c,
        );
        y += step;
    }
    // Glow: the same layers as the other lock screens (`vimora_ui::LOCK_GLOWS`), drawn as many
    // thin rings from the widest to the smallest so no step shows.
    let (cx, cy) = (w / 2, h / 2 - (70.0 * s) as i32);
    let base = mix(top, bottom, cy as f32 / h.max(1) as f32);
    let widest = vimora_ui::LOCK_GLOWS[0].0 * s;
    let rings = 300;
    for i in 0..rings {
        let d = widest * (1.0 - i as f32 / rings as f32);
        // Each layer fades linearly from its centre to its edge; they add up.
        let strength: f32 = vimora_ui::LOCK_GLOWS
            .iter()
            .map(|(r, a)| a * (1.0 - d / (r * s)).max(0.0))
            .sum();
        circle(
            dc,
            cx,
            cy,
            d.max(1.0) as i32,
            mix(base, p.accent, strength.min(1.0)),
        );
    }
    // Corner brackets.
    let m = (28.0 * s) as i32;
    let len = (46.0 * s) as i32;
    let th = (2.0 * s).max(1.0) as i32;
    let line = mix(base, p.accent, 0.55);
    for (x, y, dx, dy) in [(0, 0, 1, 1), (w, 0, -1, 1), (0, h, 1, -1), (w, h, -1, -1)] {
        let ox = x + dx * m;
        let oy = y + dy * m;
        let hr = RECT {
            left: ox.min(ox + dx * len),
            top: oy.min(oy + dy * th),
            right: ox.max(ox + dx * len),
            bottom: oy.max(oy + dy * th),
        };
        let vr = RECT {
            left: ox.min(ox + dx * th),
            top: oy.min(oy + dy * len),
            right: ox.max(ox + dx * th),
            bottom: oy.max(oy + dy * len),
        };
        fill(dc, hr, line);
        fill(dc, vr, line);
    }
    (dc, bmp)
}

/// Feeds typed keys into the code box (from the keyboard hook).
fn handle_code(st: &mut State) {
    let keys = input_block::take_keys();
    let code = st.shared.lock().unwrap().code.clone();
    let Some((salt, hash, digits)) = code else {
        return;
    };
    let c = &mut st.code;
    if c.unlocked_at.is_some() || c.blocked_until.is_some_and(|t| Instant::now() < t) {
        return;
    }
    c.blocked_until = None;
    for k in keys {
        c.typed_at = Some(Instant::now());
        if super::edit_credential(&mut c.entered, k, digits) {
            let persistent = st.shared.lock().unwrap().persistent;
            if super::verify_code(persistent, digits == 0, &salt, &hash, &c.entered) {
                c.unlocked_at = Some(Instant::now());
                use std::io::Write;
                let mut out = std::io::stdout().lock();
                let _ = writeln!(out, "UNLOCK");
                let _ = out.flush();
            } else {
                c.failures += 1;
                c.wrong_at = Some(Instant::now());
                if c.failures.is_multiple_of(5) {
                    let secs = (30 * (c.failures as u64 / 5)).min(300);
                    c.blocked_until = Some(Instant::now() + Duration::from_secs(secs));
                }
            }
            c.entered.clear();
            break;
        }
    }
}

unsafe fn paint(hwnd: HWND, st: &mut State) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let screen = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let (w, h) = (rc.right, rc.bottom);
    let s = st.scale;
    let p = vimora_ui::DARK;
    let dc = CreateCompatibleDC(screen);
    let bmp = CreateCompatibleBitmap(screen, w, h);
    let old_bmp = SelectObject(dc, bmp as HGDIOBJ);
    SetBkMode(dc, TRANSPARENT as _);

    let mode = st.shared.lock().unwrap().mode.clone();
    match mode {
        Mode::Show => {
            fill(dc, rc, egui::Color32::BLACK);
            if let Some((px, fw, fh)) = &st.frame {
                let k = (w as f32 / *fw as f32).min(h as f32 / *fh as f32);
                let (dw, dh) = ((*fw as f32 * k) as i32, (*fh as f32 * k) as i32);
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bi.bmiHeader.biWidth = *fw;
                bi.bmiHeader.biHeight = -*fh; // top-down
                bi.bmiHeader.biPlanes = 1;
                bi.bmiHeader.biBitCount = 32;
                bi.bmiHeader.biCompression = BI_RGB;
                SetStretchBltMode(dc, HALFTONE);
                StretchDIBits(
                    dc,
                    (w - dw) / 2,
                    (h - dh) / 2,
                    dw,
                    dh,
                    0,
                    0,
                    *fw,
                    *fh,
                    px.as_ptr() as *const _,
                    &bi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            } else {
                let f = font(26.0 * s, false, "Mona Sans");
                text(
                    dc,
                    crate::layout::text(
                        "Loading the teacher's screen…",
                        "Загрузка экрана учителя…",
                    ),
                    f,
                    p.muted,
                    rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                DeleteObject(f as HGDIOBJ);
            }
        }
        Mode::Lock { title, message } => {
            let look = st.shared.lock().unwrap().look.clone();
            let persistent = st.shared.lock().unwrap().persistent;
            let mut p = p;
            if persistent {
                p.accent = egui::Color32::from_gray(220);
                p.card = egui::Color32::from_rgb(52, 55, 60);
                p.sunken = egui::Color32::from_rgb(44, 47, 52);
            } else if look.accent != [0, 0, 0] {
                p.accent = egui::Color32::from_rgb(look.accent[0], look.accent[1], look.accent[2]);
            }
            let face = if look.font == 1 {
                "Geist Mono"
            } else {
                "Mona Sans"
            };
            if persistent {
                // A solid neutral background for persistent protection; never reuse the
                // attention screen's green glow, including when the mode changes in-place.
                fill(dc, rc, egui::Color32::from_rgb(40, 43, 48));
            } else {
                if st.background.map(|b| (b.0, b.1)) != Some((w, h)) {
                    if let Some((_, _, bdc, bb)) = st.background.take() {
                        DeleteDC(bdc);
                        DeleteObject(bb as HGDIOBJ);
                    }
                    let (bdc, bb) = make_background(screen, w, h, s);
                    st.background = Some((w, h, bdc, bb));
                }
                if let Some((_, _, bdc, _)) = st.background {
                    BitBlt(dc, 0, 0, w, h, bdc, 0, 0, SRCCOPY);
                }
            }
            let (icon_name, digits) = {
                let sh = st.shared.lock().unwrap();
                (sh.icon.clone(), sh.code.as_ref().map(|c| c.2))
            };
            let c = &st.code;
            let now = Instant::now();
            let unlocked = c.unlocked_at.is_some();
            let wrong = c
                .wrong_at
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(1200));
            let typing = c
                .typed_at
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(6));
            let cx = w / 2;
            let cy = h / 2 - (70.0 * s) as i32;

            // Clock remains visible without product branding.
            let clock = font(26.0 * s, true, "Geist Mono");
            let nowc = chrono::Local::now();
            text(
                dc,
                &nowc.format("%H:%M").to_string(),
                clock,
                p.text,
                RECT {
                    left: w / 2,
                    top: (38.0 * s) as i32,
                    right: w - (48.0 * s) as i32,
                    bottom: (68.0 * s) as i32,
                },
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
            DeleteObject(clock as HGDIOBJ);
            let date = font(13.0 * s, false, "Geist Mono");
            text(
                dc,
                &nowc.format("%d.%m.%Y").to_string(),
                date,
                p.faint,
                RECT {
                    left: w / 2,
                    top: (68.0 * s) as i32,
                    right: w - (48.0 * s) as i32,
                    bottom: (86.0 * s) as i32,
                },
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
            DeleteObject(date as HGDIOBJ);

            // The icon.
            let glyph = if unlocked {
                icons::LOCK_OPEN.to_string()
            } else {
                icon_name.unwrap_or_else(|| icons::LOCK.to_string())
            };
            let icon_font = font(84.0 * s, false, "lucide");
            let half = (70.0 * s) as i32;
            text(
                dc,
                &glyph,
                icon_font,
                if unlocked { p.success } else { p.accent },
                RECT {
                    left: cx - half * 2,
                    top: cy - half,
                    right: cx + half * 2,
                    bottom: cy + half,
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            DeleteObject(icon_font as HGDIOBJ);

            // Title and message.
            let mut y = cy + (92.0 * s) as i32;
            if !title.trim().is_empty() {
                let f = font(38.0 * s, true, face);
                let r = RECT {
                    left: w / 10,
                    top: y,
                    right: w - w / 10,
                    bottom: y + 400,
                };
                y += text(dc, &title, f, p.text, r, DT_CENTER | DT_WORDBREAK) + (14.0 * s) as i32;
                DeleteObject(f as HGDIOBJ);
            }
            if !message.trim().is_empty() {
                let f = font(21.0 * s, false, face);
                let r = RECT {
                    left: w * 175 / 1000,
                    top: y,
                    right: w - w * 175 / 1000,
                    bottom: y + 400,
                };
                y +=
                    text(dc, &message, f, p.muted, r, DT_CENTER | DT_WORDBREAK) + (14.0 * s) as i32;
                DeleteObject(f as HGDIOBJ);
            }

            // Code cells.
            if let Some(n) = digits {
                y += (26.0 * s) as i32;
                let cell = (56.0 * s) as i32;
                let gap = (12.0 * s) as i32;
                let total = n as i32 * cell + (n as i32 - 1) * gap;
                let shake = c
                    .wrong_at
                    .map(|t| now.duration_since(t).as_secs_f32())
                    .filter(|a| *a < 0.5)
                    .map(|a| ((a * 46.0).sin() * 14.0 * s * (1.0 - a / 0.5)) as i32)
                    .unwrap_or(0);
                let x0 = cx - total / 2 + shake;
                let blocked = c.blocked_until.and_then(|t| t.checked_duration_since(now));
                let edge = if unlocked {
                    p.success
                } else if wrong || blocked.is_some() {
                    p.danger
                } else if typing {
                    p.accent
                } else {
                    p.line_strong
                };
                let filled_n = if unlocked {
                    n as usize
                } else {
                    c.entered.len()
                };
                if n == 0 {
                    let r = RECT {
                        left: cx - (240.0 * s) as i32 + shake,
                        top: y,
                        right: cx + (240.0 * s) as i32 + shake,
                        bottom: y + cell,
                    };
                    fill(dc, r, p.card);
                    frame_rect(dc, r, edge, 1);
                    let f = font(22.0 * s, false, "Mona Sans");
                    text(
                        dc,
                        &"•".repeat(c.entered.chars().count().min(32)),
                        f,
                        edge,
                        r,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    DeleteObject(f as HGDIOBJ);
                }
                for i in 0..n as usize {
                    let r = RECT {
                        left: x0 + i as i32 * (cell + gap),
                        top: y,
                        right: x0 + i as i32 * (cell + gap) + cell,
                        bottom: y + cell,
                    };
                    let filled = i < filled_n;
                    fill(dc, r, if filled { p.sunken } else { p.card });
                    let active = i == filled_n && typing && !unlocked;
                    frame_rect(dc, r, edge, if active { (2.0 * s) as i32 } else { 1 });
                    if filled {
                        let dot = if unlocked {
                            p.success
                        } else if wrong {
                            p.danger
                        } else {
                            p.accent
                        };
                        circle(
                            dc,
                            (r.left + r.right) / 2,
                            (r.top + r.bottom) / 2,
                            (8.5 * s) as i32,
                            dot,
                        );
                    }
                }
                let (msg, col) = if unlocked {
                    (
                        crate::layout::text("Unlocked", "Разблокировано").to_string(),
                        p.success,
                    )
                } else if let Some(left) = blocked {
                    (
                        crate::layout::text(
                            "Too many attempts. Try again in {} seconds",
                            "Слишком много попыток. Повторите через {} сек.",
                        )
                        .replace("{}", &(left.as_secs() + 1).to_string()),
                        p.danger,
                    )
                } else if wrong {
                    (
                        crate::layout::text("Incorrect code", "Неверный код").to_string(),
                        p.danger,
                    )
                } else if n == 0 {
                    (
                        crate::layout::text(
                            "Enter password, then press Enter",
                            "Введите пароль и нажмите Enter",
                        )
                        .to_string(),
                        p.faint,
                    )
                } else {
                    (
                        crate::layout::text("Enter the unlock code", "Введите код разблокировки")
                            .to_string(),
                        p.faint,
                    )
                };
                let f = font(14.0 * s, false, "Geist Mono");
                let top = y + cell + (14.0 * s) as i32;
                text(
                    dc,
                    &msg,
                    f,
                    col,
                    RECT {
                        left: 0,
                        top,
                        right: w,
                        bottom: top + (28.0 * s) as i32,
                    },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                DeleteObject(f as HGDIOBJ);
            }
        }
    }

    let painted = BitBlt(screen, 0, 0, w, h, dc, 0, 0, SRCCOPY) != 0;
    if painted && st.alpha > 0 && !st.ready {
        st.ready = true;
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "READY");
        let _ = out.flush();
    }
    SelectObject(dc, old_bmp);
    DeleteObject(bmp as HGDIOBJ);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

/// Every 33 ms: keys, the presentation frame, transparency, and a redraw when anything shown
/// changed.
unsafe fn tick(hwnd: HWND, st: &mut State) {
    // The mouse can't move (the hook eats it), so the pointer never "enters" us: hide it here.
    SetCursor(null_mut());
    handle_code(st);
    let (closing, frame, mode_key) = {
        let mut sh = st.shared.lock().unwrap();
        let frame = if sh.frame_dirty {
            sh.frame_dirty = false;
            sh.frame.take()
        } else {
            None
        };
        let key = match &sh.mode {
            Mode::Show => "show".to_string(),
            Mode::Lock { title, message } => {
                format!(
                    "{title}|{message}|{:?}|{:?}|{}",
                    sh.icon,
                    sh.code.as_ref().map(|c| c.2),
                    sh.persistent
                )
            }
        };
        (sh.closing, frame, key)
    };
    let mut force = false;
    if let Some(img) = frame {
        let px: Vec<u8> = img
            .pixels
            .iter()
            .flat_map(|c| [c.b(), c.g(), c.r(), 255])
            .collect();
        st.frame = Some((px, img.size[0] as i32, img.size[1] as i32));
        force = true;
    }
    // Transparency: fade in from nothing, fade out to nothing, then leave.
    let fin = (st.started.elapsed().as_secs_f32() / FADE_IN).min(1.0);
    let fin = 1.0 - (1.0 - fin).powi(3);
    let fout = closing
        .map(|t| (t.elapsed().as_secs_f32() / FADE_OUT).min(1.0))
        .unwrap_or(0.0);
    if fout >= 1.0 {
        std::process::exit(0);
    }
    let alpha = (255.0 * fin * (1.0 - fout)) as u8;
    if alpha != st.alpha {
        st.alpha = alpha;
        SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
    }
    let now = Instant::now();
    let c = &st.code;
    let shaking = c
        .wrong_at
        .is_some_and(|t| now.duration_since(t) < Duration::from_millis(600));
    let key = format!(
        "{mode_key}|{}|{}|{}|{}|{:?}|{}",
        c.entered.len(),
        c.unlocked_at.is_some(),
        c.wrong_at
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(1200)),
        c.typed_at
            .is_some_and(|t| now.duration_since(t) < Duration::from_secs(6)),
        c.blocked_until
            .and_then(|t| t.checked_duration_since(now))
            .map(|d| d.as_secs()),
        chrono::Local::now().format("%H:%M"),
    );
    if force || shaking || key != st.drawn {
        st.drawn = key;
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            STATE.with(|s| {
                // A synchronous WinAPI call can re-enter this callback. If the
                // state is busy, leave the update region pending for the message loop.
                if let Ok(mut state) = s.try_borrow_mut() {
                    if let Some(st) = state.as_mut() {
                        paint(hwnd, st);
                    }
                }
            });
            0
        }
        WM_TIMER => {
            STATE.with(|s| {
                // Nested timer messages must not panic across the Win32 boundary.
                if let Ok(mut state) = s.try_borrow_mut() {
                    if let Some(st) = state.as_mut() {
                        tick(hwnd, st);
                    }
                }
            });
            0
        }
        WM_ERASEBKGND => 1,
        // No pointer over the lock screen.
        WM_SETCURSOR => {
            SetCursor(null_mut());
            1
        }
        // Never closed or minimized by the student (the agent ends the process).
        WM_CLOSE | WM_SYSCOMMAND
            if msg == WM_CLOSE
                || (w & 0xFFF0) == SC_CLOSE as usize
                || (w & 0xFFF0) == SC_MINIMIZE as usize =>
        {
            0
        }
        // "Show desktop" (Win+D, a touchpad swipe) and the like try to hide or minimize every
        // window: this one stays where it is.
        WM_WINDOWPOSCHANGING => {
            if l != 0 {
                let wp = &mut *(l as *mut WINDOWPOS);
                wp.flags &= !SWP_HIDEWINDOW;
                if wp.x <= -30000 || wp.y <= -30000 {
                    wp.flags |= SWP_NOMOVE | SWP_NOSIZE;
                }
            }
            0
        }
        WM_SIZE if w as u32 == SIZE_MINIMIZED => {
            PostMessageW(hwnd, WM_SYSCOMMAND, SC_RESTORE as usize, 0);
            0
        }
        WM_DPICHANGED => {
            STATE.with(|s| {
                if let Ok(mut state) = s.try_borrow_mut() {
                    if let Some(st) = state.as_mut() {
                        st.scale = (w & 0xFFFF) as f32 / 96.0;
                        if let Some((_, _, dc, bitmap)) = st.background.take() {
                            DeleteDC(dc);
                            DeleteObject(bitmap as HGDIOBJ);
                        }
                    }
                } else {
                    // This handler does not use the suggested-rectangle pointer in l.
                    // Queue only the DPI value, never a pointer whose lifetime ends here.
                    PostMessageW(hwnd, WM_DPICHANGED, w, 0);
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// Loads the fonts the screen uses (Mona Sans, Geist Mono, the icon font) for this process only.
unsafe fn load_fonts() {
    for data in [
        vimora_ui::font_files::REGULAR,
        vimora_ui::font_files::BOLD,
        vimora_ui::font_files::MONO_BOLD,
        vimora_ui::font_files::BRAND,
        vimora_ui::font_files::ICONS,
    ] {
        let mut n = 0u32;
        // windows-sys declares this WinAPI output parameter const; the backing storage
        // must nevertheless be mutable (GDI writes the number of installed fonts).
        AddFontMemResourceEx(
            data.as_ptr() as *const _,
            data.len() as u32,
            null(),
            &raw mut n,
        );
    }
}

#[cfg(test)]
mod callback_tests {
    use super::*;

    #[test]
    fn empty_password_text_uses_valid_utf16_storage() {
        let empty = wide("");
        assert_eq!(empty, [0]);
        // Exercise the actual GDI entry point without creating a window or blocking input.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let f = font(22.0, false, "Segoe UI");
            assert!(!f.is_null());
            for value in ["", "•", "Пароль"] {
                let height = text(
                    dc,
                    value,
                    f,
                    egui::Color32::WHITE,
                    RECT {
                        left: 0,
                        top: 0,
                        right: 480,
                        bottom: 56,
                    },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                assert!(height >= 0);
            }
            DeleteObject(f as HGDIOBJ);
            DeleteDC(dc);
        }
    }

    #[test]
    fn nested_paint_and_timer_do_not_borrow_busy_state() {
        STATE.with(|state| {
            let _busy = state.borrow_mut();
            // No HWND is needed: a re-entrant call must skip state-dependent WinAPI work.
            unsafe {
                assert_eq!(wndproc(null_mut(), WM_PAINT, 0, 0), 0);
                assert_eq!(wndproc(null_mut(), WM_TIMER, 0, 0), 0);
            }
        });
    }

    #[test]
    fn window_position_message_without_payload_is_ignored() {
        unsafe {
            assert_eq!(wndproc(null_mut(), WM_WINDOWPOSCHANGING, 0, 0), 0);
        }
    }
}

pub(super) fn run(shared: Arc<Mutex<Shared>>) -> anyhow::Result<()> {
    run_window(shared, false)
}

pub(super) fn preview(shared: Arc<Mutex<Shared>>) -> anyhow::Result<()> {
    run_window(shared, true)
}

fn run_window(shared: Arc<Mutex<Shared>>, preview: bool) -> anyhow::Result<()> {
    unsafe {
        crate::system::set_dpi_aware();
        load_fonts();
        let module = GetModuleHandleW(null());
        let class = wide("VimoraLock");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: module,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let title = wide(vimora_ui::PRODUCT_NAME);
        let (x, y, width, height) = if preview {
            let width = cx.min(1000);
            let height = cy.min(760);
            ((cx - width) / 2, (cy - height) / 2, width, height)
        } else {
            (0, 0, cx, cy + 1)
        };
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | if preview { 0 } else { WS_EX_TOPMOST },
            class.as_ptr(),
            title.as_ptr(),
            if preview {
                WS_OVERLAPPEDWINDOW
            } else {
                WS_POPUP
            },
            x,
            y,
            width,
            // Real lock windows are one pixel taller to avoid exclusive full screen.
            height,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if hwnd.is_null() {
            anyhow::bail!("lock window could not be created");
        }
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96);
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                shared,
                started: Instant::now(),
                code: Code::default(),
                alpha: 0,
                ready: false,
                drawn: String::new(),
                background: None,
                frame: None,
                scale: dpi as f32 / 96.0,
            })
        });
        // Fully transparent first; the timer fades it in.
        tracing::info!(
            pid = std::process::id(),
            role = "overlay",
            "native lock window created"
        );
        SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, 1, 33, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
