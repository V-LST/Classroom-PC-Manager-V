//! Fullscreen overlay process: lock screen and teacher-screen presentation.
//!
//! Driven by the agent over stdin using length-prefixed bincode [`OverlayCmd`]s. When stdin
//! closes (agent stopped or wants the overlay gone) the process exits.

use eframe::egui;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vimora_ui::icons;
#[cfg(not(windows))]
use vimora_ui::ThemeMode;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OverlayCmd {
    Lock {
        title: String,
        message: String,
    },
    Show,
    Frame {
        jpeg: Vec<u8>,
    },
    /// Offline unlock code (salted hash + length); an empty hash means "no code".
    Code {
        salt: Vec<u8>,
        hash: Vec<u8>,
        digits: u8,
    },
    /// Fade out and exit (the agent kills it anyway shortly after).
    Bye,
    /// The icon in the middle of the lock screen (one glyph of the icon font; empty = lock).
    Style {
        icon: String,
    },
    /// The rest of the look (clock, logo, typeface, accent).
    Look(vimora_core::LockLook),
    /// Explicit persistent lock: verification and rate limiting belong to the service.
    PersistentCode {
        digits: u8,
    },
    /// Service-authoritative password, submitted explicitly with Enter (never a local verifier).
    PersistentPassword,
}

/// Windows: the screen is drawn with GDI (see `winlock`), not through the GPU.
#[cfg(windows)]
#[path = "winlock.rs"]
mod native;

#[derive(Clone)]
enum Mode {
    Lock { title: String, message: String },
    Show,
}

struct Shared {
    /// Icon the teacher chose for the lock screen.
    icon: Option<String>,
    /// Sent by older teachers (they could change the clock, logo and colours): kept, not used.
    #[allow(dead_code)]
    look: vimora_core::LockLook,
    code: Option<(Vec<u8>, Vec<u8>, u8)>,
    persistent: bool,
    mode: Mode,
    frame: Option<egui::ColorImage>,
    frame_dirty: bool,
    /// Asked to leave: fading out since then.
    closing: Option<std::time::Instant>,
}

/// A visual-only development preview: no hooks, desktop switch, IPC, credentials or kiosk.
#[cfg(windows)]
pub fn preview() -> anyhow::Result<()> {
    let (title, message) = persistent_copy(String::new(), String::new(), true);
    native::preview(Arc::new(Mutex::new(Shared {
        icon: None,
        look: Default::default(),
        code: Some((vec![], vec![], 0)),
        persistent: true,
        mode: Mode::Lock { title, message },
        frame: None,
        frame_dirty: false,
        // Closing starts after five seconds; the normal timer then fades it out.
        closing: Some(Instant::now() + std::time::Duration::from_secs(5)),
    })))
}

pub fn run() -> anyhow::Result<()> {
    let shared = Arc::new(Mutex::new(Shared {
        icon: None,
        look: Default::default(),
        code: None,
        persistent: false,
        mode: Mode::Lock {
            title: String::new(),
            message: String::new(),
        },
        frame: None,
        frame_dirty: false,
        closing: None,
    }));

    // Windows: a desktop of its own — nothing to Alt+Tab or Start-menu to (see `desktop`).
    // Must come before any window or hook is created on this thread.
    // The agent turns it off (VIMORA_LOCK_DESKTOP=0) when no graphics backend can draw there.
    let own_desktop =
        std::env::var("VIMORA_LOCK_DESKTOP").as_deref() != Ok("0") && crate::desktop::enter();
    tracing::info!("overlay on its own desktop: {own_desktop}");
    #[cfg(windows)]
    input_block::install();

    // Windows: native window, drawn with GDI (works with every graphics driver).
    #[cfg(windows)]
    {
        if let Ok(code) = std::env::var("VIMORA_OVERLAY_DEMO") {
            let salt = vec![1u8, 2, 3];
            let mut sh = shared.lock().unwrap();
            sh.code = Some((
                salt.clone(),
                vimora_core::pin::hash(&salt, &code),
                code.len() as u8,
            ));
            sh.mode = Mode::Lock {
                title: crate::layout::text(
                    "Attention! Screen locked",
                    "Внимание! Экран заблокирован",
                )
                .into(),
                message: crate::layout::text(
                    "Please listen to the teacher.",
                    "Пожалуйста, слушайте учителя.",
                )
                .into(),
            };
        } else {
            spawn_stdin_reader(shared.clone(), || {});
        }
        native::run(shared)
    }

    #[cfg(not(windows))]
    {
        let viewport = egui::ViewportBuilder::default()
            .with_title(vimora_ui::PRODUCT_NAME)
            .with_icon(crate::smallwin::icon())
            .with_fullscreen(true)
            .with_always_on_top()
            .with_decorations(false)
            .with_taskbar(false);
        let opts = eframe::NativeOptions {
            viewport,
            renderer: crate::ui_renderer(),
            ..Default::default()
        };

        let s2 = shared.clone();
        eframe::run_native(
            "vimora-overlay",
            opts,
            Box::new(move |cc| {
                vimora_ui::install_fonts(&cc.egui_ctx);
                vimora_ui::apply_theme(&cc.egui_ctx, ThemeMode::Dark);
                // Dev aid: VIMORA_OVERLAY_DEMO=<code> shows a sample lock screen without the agent;
                // VIMORA_OVERLAY_TYPE=<digits> pretends they were typed; VIMORA_OVERLAY_SCREENSHOT=<file>.
                let demo = std::env::var("VIMORA_OVERLAY_DEMO").ok();
                let mut entered = String::new();
                let mut typed_at = None;
                if let Some(code) = &demo {
                    let salt = vec![1u8, 2, 3];
                    let mut sh = s2.lock().unwrap();
                    sh.code = Some((
                        salt.clone(),
                        vimora_core::pin::hash(&salt, code),
                        code.len() as u8,
                    ));
                    sh.mode = Mode::Lock {
                        title: crate::layout::text(
                            "Attention! Screen locked",
                            "Внимание! Экран заблокирован",
                        )
                        .into(),
                        message: crate::layout::text(
                            "Please listen to the teacher.",
                            "Пожалуйста, слушайте учителя.",
                        )
                        .into(),
                    };
                    if let Ok(t) = std::env::var("VIMORA_OVERLAY_TYPE") {
                        entered = t;
                        typed_at = Some(Instant::now());
                    }
                } else {
                    let ctx = cc.egui_ctx.clone();
                    spawn_stdin_reader(s2.clone(), move || ctx.request_repaint());
                }
                Ok(Box::new(OverlayApp {
                    shared: s2,
                    texture: None,
                    last_focus: Instant::now(),
                    started: Instant::now(),
                    entered,
                    wrong_at: None,
                    failures: 0,
                    blocked_until: None,
                    unlocked_at: None,
                    typed_at,
                }))
            }),
        )
        .map_err(|e| anyhow::anyhow!("overlay: {e}"))
    }
}

/// PINs auto-submit at their original length; passwords accept Unicode and require Enter.
fn edit_credential(entered: &mut String, key: char, digits: u8) -> bool {
    match key {
        '\u{8}' => {
            entered.pop();
        }
        '\u{1b}' => entered.clear(),
        '\r' | '\n' if digits == 0 => return !entered.is_empty(),
        c if digits == 0 && !c.is_control() && entered.len() + c.len_utf8() <= 256 => {
            entered.push(c)
        }
        c if digits > 0 && c.is_ascii_digit() && entered.len() < digits as usize => entered.push(c),
        _ => {}
    }
    digits > 0 && entered.len() == digits as usize
}

#[cfg(test)]
mod credential_tests {
    use super::*;
    #[test]
    fn unicode_password_is_masked_input_submitted_only_on_enter() {
        let mut input = String::new();
        for c in "Пароль abc!".chars() {
            assert!(!edit_credential(&mut input, c, 0));
        }
        assert_eq!(input, "Пароль abc!");
        assert!(edit_credential(&mut input, '\r', 0));
        assert!(!edit_credential(&mut input, '\u{8}', 0));
        assert_eq!(input, "Пароль abc");
        edit_credential(&mut input, '\u{1b}', 0);
        assert!(!edit_credential(&mut input, '\r', 0));
    }
    #[test]
    fn persistent_copy_replaces_stock_text_but_preserves_custom_messages() {
        for password in [false, true] {
            for (title, message) in [
                ("", ""),
                (
                    "Attention! The screen is locked",
                    "Please listen to your teacher.",
                ),
                (
                    "Внимание! Экран заблокирован",
                    "Пожалуйста, слушайте учителя.",
                ),
                (
                    "Diqqat! Ekran qulflangan",
                    "Iltimos, o'qituvchini tinglang.",
                ),
            ] {
                let (title, message) = persistent_copy(title.into(), message.into(), password);
                assert!(matches!(
                    title.as_str(),
                    "Computer locked" | "Компьютер заблокирован"
                ));
                assert!(!message.contains("слушайте"));
                assert!(!message.contains("tinglang"));
                if !password {
                    assert!(message.contains("PIN"));
                }
            }
        }
        assert_eq!(
            persistent_copy("Lesson 5".into(), "Ask at desk 2".into(), true),
            ("Lesson 5".into(), "Ask at desk 2".into())
        );
    }

    #[test]
    fn input_byte_limit_and_legacy_pin_autosubmit() {
        let mut input = "x".repeat(255);
        edit_credential(&mut input, 'Я', 0);
        assert_eq!(input.len(), 255);
        edit_credential(&mut input, '!', 0);
        assert_eq!(input.len(), 256);
        input.clear();
        for c in "a123".chars() {
            assert!(!edit_credential(&mut input, c, 4));
        }
        assert!(edit_credential(&mut input, '4', 4));
        assert_eq!(input, "1234");
    }
}

/// Persistent PINs never rely on a message from the drawing process or a local verifier.
/// The service persists its attempt budget and the unlock before returning success.
fn verify_code(persistent: bool, password: bool, salt: &[u8], hash: &[u8], code: &str) -> bool {
    if !persistent {
        return vimora_core::pin::verify(salt, hash, code);
    }
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    let request = if password {
        crate::service::IpcReq::TryStudentPassword {
            password: code.to_owned(),
        }
    } else {
        crate::service::IpcReq::TryStudentUnlock {
            code: code.to_owned(),
        }
    };
    matches!(
        rt.block_on(crate::service::call(request)),
        Ok(crate::service::IpcResp::StudentUnlock(true))
    )
}

/// Replace only stock attention-screen wording; keep teacher-authored messages intact.
fn persistent_copy(title: String, message: String, password: bool) -> (String, String) {
    let title = if matches!(
        title.trim(),
        "" | "Attention! The screen is locked"
            | "Attention! Screen locked"
            | "Внимание! Экран заблокирован"
            | "Diqqat! Ekran qulflangan"
    ) {
        crate::layout::text("Computer locked", "Компьютер заблокирован").into()
    } else {
        title
    };
    let message = if matches!(
        message.trim(),
        "" | "Please listen to your teacher."
            | "Please listen to the teacher."
            | "Пожалуйста, слушайте учителя."
            | "Iltimos, o'qituvchini tinglang."
    ) {
        if password {
            crate::layout::text(
                "Enter your password or ask the teacher to unlock this computer.",
                "Введите пароль или обратитесь к учителю для разблокировки.",
            )
            .into()
        } else {
            crate::layout::text(
                "Enter your PIN or ask the teacher to unlock this computer.",
                "Введите PIN-код или обратитесь к учителю для разблокировки.",
            )
            .into()
        }
    } else {
        message
    };
    (title, message)
}

fn spawn_stdin_reader(shared: Arc<Mutex<Shared>>, wake: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut len = [0u8; 4];
            if stdin.read_exact(&mut len).is_err() {
                break;
            }
            let len = u32::from_be_bytes(len) as usize;
            if len > vimora_core::net::MAX_FRAME {
                break;
            }
            let mut buf = vec![0u8; len];
            if stdin.read_exact(&mut buf).is_err() {
                break;
            }
            let Ok(cmd) = bincode::deserialize::<OverlayCmd>(&buf) else {
                continue;
            };
            let mut s = shared.lock().unwrap();
            match cmd {
                OverlayCmd::Lock { title, message } => {
                    let (title, message) = if s.persistent {
                        persistent_copy(title, message, s.code.as_ref().is_some_and(|c| c.2 == 0))
                    } else {
                        (title, message)
                    };
                    s.mode = Mode::Lock { title, message };
                }
                OverlayCmd::Show => s.mode = Mode::Show,
                OverlayCmd::Look(l) => s.look = l,
                OverlayCmd::Bye => s.closing = Some(std::time::Instant::now()),
                OverlayCmd::Style { icon } => {
                    // Only a single glyph of the icon font is accepted.
                    let mut ch = icon.chars();
                    s.icon = match (ch.next(), ch.next()) {
                        (Some(c), None) if ('\u{e000}'..='\u{f8ff}').contains(&c) => Some(icon),
                        _ => None,
                    };
                }
                OverlayCmd::PersistentPassword => {
                    s.persistent = true;
                    // Zero is an internal password-input marker, not a wire PIN length.
                    s.code = Some((vec![], vec![], 0));
                }
                OverlayCmd::PersistentCode { digits } => {
                    s.persistent = true;
                    s.code = (4..=8)
                        .contains(&digits)
                        .then_some((vec![], vec![], digits));
                }
                OverlayCmd::Code { salt, hash, digits } => {
                    s.persistent = false;
                    s.code = (!hash.is_empty()).then_some((salt, hash, digits.clamp(4, 8)))
                }
                OverlayCmd::Frame { jpeg } => {
                    drop(s);
                    if let Ok(f) = vimora_core::capture::decode_jpeg(&jpeg) {
                        let img = egui::ColorImage::from_rgba_unmultiplied(
                            [f.width as usize, f.height as usize],
                            &f.rgba,
                        );
                        let mut s = shared.lock().unwrap();
                        s.frame = Some(img);
                        s.frame_dirty = true;
                    }
                }
            }
            wake();
        }
        // Agent went away: leave.
        std::process::exit(0);
    });
}

#[cfg_attr(windows, allow(dead_code))]
struct OverlayApp {
    shared: Arc<Mutex<Shared>>,
    texture: Option<egui::TextureHandle>,
    last_focus: Instant,
    started: Instant,
    /// Digits typed so far.
    entered: String,
    /// When the last wrong code was entered (drives the shake).
    wrong_at: Option<Instant>,
    failures: u32,
    /// Too many wrong codes: no input until then.
    blocked_until: Option<Instant>,
    /// The right code was entered.
    unlocked_at: Option<Instant>,
    /// Last key press (the cells light up while someone is typing).
    typed_at: Option<Instant>,
}

#[cfg_attr(windows, allow(dead_code))]
impl OverlayApp {
    /// Digits the student typed since the last frame: from the hook on Windows (the hook eats
    /// every key before any window sees it), from the window's own events elsewhere.
    fn typed_chars(&self, ctx: &egui::Context) -> Vec<char> {
        #[cfg(windows)]
        {
            let _ = ctx;
            input_block::take_keys()
        }
        #[cfg(not(windows))]
        {
            let mut out = vec![];
            ctx.input(|i| {
                for e in &i.events {
                    match e {
                        egui::Event::Text(t) => out.extend(t.chars()),
                        egui::Event::Key {
                            key: egui::Key::Enter,
                            pressed: true,
                            ..
                        } => out.push('\r'),
                        egui::Event::Key {
                            key: egui::Key::Backspace,
                            pressed: true,
                            ..
                        } => out.push('\u{8}'),
                        egui::Event::Key {
                            key: egui::Key::Escape,
                            pressed: true,
                            ..
                        } => out.push('\u{1b}'),
                        _ => {}
                    }
                }
            });
            out
        }
    }

    /// Feeds typed keys into the code box and checks the code once it is complete.
    fn handle_code_input(&mut self, ctx: &egui::Context) {
        let code = self.shared.lock().unwrap().code.clone();
        let chars = self.typed_chars(ctx);
        let Some((salt, hash, digits)) = code else {
            return;
        };
        if self.unlocked_at.is_some() {
            return;
        }
        if self.blocked_until.is_some_and(|t| Instant::now() < t) {
            return;
        }
        self.blocked_until = None;
        for c in chars {
            self.typed_at = Some(Instant::now());
            if edit_credential(&mut self.entered, c, digits) {
                let persistent = self.shared.lock().unwrap().persistent;
                if verify_code(persistent, digits == 0, &salt, &hash, &self.entered) {
                    self.unlocked_at = Some(Instant::now());
                    // The agent reads this line and lifts the lock.
                    use std::io::Write;
                    let mut out = std::io::stdout().lock();
                    let _ = writeln!(out, "UNLOCK");
                    let _ = out.flush();
                } else {
                    self.failures += 1;
                    self.wrong_at = Some(Instant::now());
                    if self.failures.is_multiple_of(5) {
                        let secs = (30 * (self.failures as u64 / 5)).min(300);
                        self.blocked_until = Some(Instant::now() + Duration::from_secs(secs));
                    }
                }
                self.entered.clear();
                break;
            }
        }
    }
}

#[cfg_attr(windows, allow(dead_code))]
impl eframe::App for OverlayApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Refuse to close and keep ourselves on top.
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        // The pointer may move (so it ends up over us) but is never shown.
        ctx.set_cursor_icon(egui::CursorIcon::None);
        // Only repair what was actually lost: re-sending fullscreen/focus on a timer made the
        // screen flash (the window was re-laid out every time). On Windows the hooks swallow
        // all input, so egui never even sees the window as focused: the native guard thread in
        // `input_block` keeps it in front instead, and this block must stay out of the way.
        if cfg!(not(windows)) && self.last_focus.elapsed() > Duration::from_secs(1) {
            self.last_focus = Instant::now();
            let (full, focused) = ctx.input(|i| {
                let v = i.viewport();
                (v.fullscreen.unwrap_or(true), v.focused.unwrap_or(true))
            });
            if !full {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            }
            if !focused {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(500));

        overlay_dev_screenshot(ctx);
        // Enter: fade in from black; leave: fade to black, then exit. Every frame is drawn while
        // that happens (the screen otherwise repaints only twice a second, which made the
        // background and the glow jump in instead of fading).
        const LEAVE_SECS: f32 = 0.15;
        let leave = self
            .shared
            .lock()
            .unwrap()
            .closing
            .map(|t| (t.elapsed().as_secs_f32() / LEAVE_SECS).min(1.0))
            .unwrap_or(0.0);
        if leave >= 1.0 {
            std::process::exit(0);
        }
        let entering = self.started.elapsed() < Duration::from_millis(400);
        if entering || leave > 0.0 {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        self.handle_code_input(ctx);
        let mode = {
            let mut s = self.shared.lock().unwrap();
            if s.frame_dirty {
                s.frame_dirty = false;
                if let Some(img) = s.frame.take() {
                    match &mut self.texture {
                        Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                        None => {
                            self.texture =
                                Some(ctx.load_texture("show", img, egui::TextureOptions::LINEAR))
                        }
                    }
                }
            }
            s.mode.clone()
        };

        let p = vimora_ui::DARK;
        match mode {
            Mode::Lock { title, message } => {
                let now = Instant::now();
                let view = LockView {
                    icon: self.shared.lock().unwrap().icon.clone(),
                    digits: self.shared.lock().unwrap().code.as_ref().map(|c| c.2),
                    filled: self.entered.len(),
                    wrong_age: self
                        .wrong_at
                        .map(|t| now.duration_since(t).as_secs_f32())
                        .filter(|a| *a < 1.6),
                    blocked_secs: self
                        .blocked_until
                        .and_then(|t| t.checked_duration_since(now))
                        .map(|d| d.as_secs() + 1),
                    unlocked: self.unlocked_at.is_some(),
                    typing: self
                        .typed_at
                        .is_some_and(|t| now.duration_since(t) < Duration::from_secs(6)),
                    time: self.started.elapsed().as_secs_f32(),
                    leave,
                };
                let animated = view.digits.is_some();
                egui::CentralPanel::default()
                    .frame(egui::Frame::none().fill(p.bg))
                    .show(ctx, |ui| {
                        lock_screen(ui, &title, &message, &view);
                    });
                if animated {
                    ctx.request_repaint_after(Duration::from_millis(33));
                }
            }
            Mode::Show => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none().fill(egui::Color32::BLACK))
                    .show(ctx, |ui| {
                        let avail = ui.available_rect_before_wrap();
                        if let Some(t) = &self.texture {
                            let s = t.size_vec2();
                            let scale = (avail.width() / s.x).min(avail.height() / s.y);
                            let rect = egui::Rect::from_center_size(avail.center(), s * scale);
                            ui.painter().image(
                                t.id(),
                                rect,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );
                        } else {
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}  {}",
                                        icons::CAST,
                                        crate::layout::text(
                                            "Loading the teacher's screen…",
                                            "Загрузка экрана учителя…"
                                        )
                                    ))
                                    .size(22.0)
                                    .color(p.muted),
                                );
                            });
                        }
                    });
            }
        }
    }
}

/// Everything the lock screen draws besides the texts.
#[cfg_attr(windows, allow(dead_code))]
struct LockView {
    /// The teacher's icon (None = the lock).
    icon: Option<String>,
    /// Length of the unlock code (None = no code set, nothing to type).
    digits: Option<u8>,
    filled: usize,
    /// Seconds since a wrong code (shake / red flash).
    wrong_age: Option<f32>,
    /// Too many wrong codes: seconds left.
    blocked_secs: Option<u64>,
    unlocked: bool,
    /// Someone is typing right now.
    typing: bool,
    /// Seconds since the overlay started (animations).
    time: f32,
    /// 0 → 1 while fading out before closing.
    leave: f32,
}

#[cfg_attr(windows, allow(dead_code))]
fn lock_screen(ui: &mut egui::Ui, title: &str, message: &str, v: &LockView) {
    use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Rounding, Stroke};
    let p = vimora_ui::DARK;
    let text_font = FontId::proportional;
    let rect = ui.max_rect();
    let painter = ui.painter();
    // Ease-out fade in over 0.25 s, ease-in fade out while leaving.
    let t_in = (v.time / 0.25).clamp(0.0, 1.0);
    let fade = (1.0 - (1.0 - t_in).powi(3)) * (1.0 - v.leave * v.leave);

    // Background: the same as the teacher's code screen (see `vimora_ui::lock_background`).
    let c = pos2(rect.center().x, rect.center().y - 70.0);
    vimora_ui::lock_background(painter, rect, c, p.accent, fade);

    // Keep the clock, but no product branding on the waiting screen.
    let now = chrono::Local::now();
    painter.text(
        pos2(rect.right() - 48.0, rect.top() + 38.0),
        Align2::RIGHT_TOP,
        now.format("%H:%M").to_string(),
        // 5 characters as wide as the 10 of the date (13 pt) under it: the same width.
        FontId::new(26.0, vimora_ui::mono_bold()),
        p.text.gamma_multiply(fade),
    );
    painter.text(
        pos2(rect.right() - 48.0, rect.top() + 70.0),
        Align2::RIGHT_TOP,
        now.format("%d.%m.%Y").to_string(),
        FontId::new(13.0, vimora_ui::mono()),
        p.faint.gamma_multiply(fade),
    );

    // The lock itself: a large icon on the soft glow, no box around it.
    painter.text(
        c,
        Align2::CENTER_CENTER,
        if v.unlocked {
            icons::LOCK_OPEN
        } else {
            v.icon.as_deref().unwrap_or(icons::LOCK)
        },
        // Grows into place as it fades in.
        FontId::proportional(84.0 * (0.86 + 0.14 * fade)),
        if v.unlocked { p.success } else { p.accent }.gamma_multiply(fade),
    );

    // Texts: shown only when the teacher wrote them.
    let mut y = c.y + 92.0;
    if !title.trim().is_empty() {
        let g = painter.layout(
            title.to_string(),
            text_font(38.0),
            p.text.gamma_multiply(fade),
            rect.width() * 0.8,
        );
        painter.galley(
            pos2(rect.center().x - g.size().x / 2.0, y),
            g.clone(),
            p.text,
        );
        y += g.size().y + 14.0;
    }
    if !message.trim().is_empty() {
        let g = painter.layout(
            message.to_string(),
            text_font(21.0),
            p.muted.gamma_multiply(fade),
            rect.width() * 0.65,
        );
        painter.galley(
            pos2(rect.center().x - g.size().x / 2.0, y),
            g.clone(),
            p.muted,
        );
        y += g.size().y + 14.0;
    }

    // The code boxes: like a phone's PIN screen.
    if let Some(n) = v.digits {
        y += 26.0;
        let cell = vec2(56.0, 56.0);
        let gap = 12.0;
        let total = n as f32 * cell.x + (n as f32 - 1.0) * gap;
        let shake = v
            .wrong_age
            .filter(|a| *a < 0.5)
            .map(|a| (a * 46.0).sin() * 14.0 * (1.0 - a / 0.5))
            .unwrap_or(0.0);
        let x0 = rect.center().x - total / 2.0 + shake;
        let wrong = v.wrong_age.is_some_and(|a| a < 1.2);
        let edge = if v.unlocked {
            p.success
        } else if wrong || v.blocked_secs.is_some() {
            p.danger
        } else if v.typing {
            p.accent
        } else {
            p.line_strong
        };
        let idle = if v.typing || v.unlocked || wrong {
            1.0
        } else {
            0.55
        };
        if n == 0 {
            let r = Rect::from_min_size(
                pos2(rect.center().x - 240.0 + shake, y),
                vec2(480.0, cell.y),
            );
            painter.rect_filled(r, Rounding::ZERO, p.card);
            painter.rect_stroke(r, Rounding::ZERO, Stroke::new(1.0_f32, edge));
            painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                "•".repeat(v.filled.min(32)),
                FontId::proportional(22.0),
                edge,
            );
        }
        for i in 0..n as usize {
            let r = Rect::from_min_size(pos2(x0 + i as f32 * (cell.x + gap), y), cell);
            let filled = i < v.filled || v.unlocked;
            painter.rect_filled(
                r,
                Rounding::ZERO,
                if filled {
                    p.sunken
                } else {
                    p.card.gamma_multiply(0.7)
                }
                .gamma_multiply(idle),
            );
            painter.rect_stroke(
                r,
                Rounding::ZERO,
                Stroke::new(
                    if i == v.filled && v.typing && !v.unlocked {
                        2.0_f32
                    } else {
                        1.0_f32
                    },
                    edge.gamma_multiply(idle),
                ),
            );
            if filled {
                // A typed digit shows as a dot, like a password field.
                painter.circle_filled(
                    r.center(),
                    8.5,
                    if v.unlocked {
                        p.success
                    } else if wrong {
                        p.danger
                    } else {
                        p.accent
                    },
                );
            } else if i == v.filled && v.typing && !v.unlocked && (v.time * 2.2).sin() > 0.0 {
                // Blinking caret in the active cell.
                painter.line_segment(
                    [r.center() - vec2(9.0, -14.0), r.center() + vec2(9.0, 14.0)],
                    Stroke::new(2.0_f32, p.accent),
                );
            }
        }
        let status = if v.unlocked {
            Some((crate::layout::text("Unlocked", "Разблокировано"), p.success))
        } else if let Some(s) = v.blocked_secs {
            return_blocked(painter, rect.center().x, y + cell.y + 26.0, s, p.danger);
            None
        } else if wrong {
            Some((
                crate::layout::text("Incorrect code", "Неверный код"),
                p.danger,
            ))
        } else if n == 0 {
            Some((
                crate::layout::text(
                    "Enter password, then press Enter",
                    "Введите пароль и нажмите Enter",
                ),
                p.faint,
            ))
        } else {
            Some((
                crate::layout::text("Enter the unlock code", "Введите код разблокировки"),
                p.faint,
            ))
        };
        if let Some((t, col)) = status {
            painter.text(
                pos2(rect.center().x, y + cell.y + 26.0),
                Align2::CENTER_CENTER,
                t,
                FontId::new(13.0, vimora_ui::mono()),
                col.gamma_multiply(if col == p.faint { idle } else { 1.0 }),
            );
        }
    }

    let _ = Color32::WHITE;
    // Enter from black / leave to black: one veil over everything.
    if fade < 1.0 {
        painter.rect_filled(
            rect,
            Rounding::ZERO,
            Color32::from_black_alpha(((1.0 - fade) * 255.0) as u8),
        );
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn return_blocked(painter: &egui::Painter, x: f32, y: f32, secs: u64, col: egui::Color32) {
    painter.text(
        egui::pos2(x, y),
        egui::Align2::CENTER_CENTER,
        crate::layout::text(
            "Too many attempts. Try again in {} seconds",
            "Слишком много попыток. Повторите через {} сек.",
        )
        .replace("{}", &secs.to_string()),
        egui::FontId::new(13.0, vimora_ui::mono()),
        col,
    );
}

/// Windows: swallow all physical keyboard and mouse input while the overlay is alive, and keep
/// the overlay above everything (the taskbar / Start menu must not climb over the lock screen).
/// (Ctrl+Alt+Del is handled by the OS and can never be blocked.)
///
/// The hooks live on their own thread with its own message loop: a low-level hook whose thread
/// does not answer within the system timeout is silently dropped by Windows, which is exactly
/// how keys such as Ctrl+Shift+Esc used to slip through while the overlay was busy drawing.
#[cfg(windows)]
mod input_block {
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, GetKeyboardLayout, SendInput, ToUnicodeEx, INPUT, INPUT_0, INPUT_KEYBOARD,
        KEYBDINPUT, KEYEVENTF_KEYUP, VK_ESCAPE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// Marks input we inject ourselves (Esc to close the Start menu, Alt to take focus):
    /// the hooks let exactly these through.
    const MAGIC: usize = 0x5649_4D52;
    /// A virtual key that is assigned to nothing.
    const NOOP_KEY: u16 = 0xE8;

    /// Keys the lock screen's code box may use, collected by the keyboard hook.
    static KEYS: std::sync::Mutex<Vec<char>> = std::sync::Mutex::new(Vec::new());
    /// Our full-screen window (found once it exists).
    static OURS: AtomicIsize = AtomicIsize::new(0);

    /// Drains the typed digits / Backspace (`\u{8}`) / Escape (`\u{1b}`).
    pub fn take_keys() -> Vec<char> {
        std::mem::take(&mut *KEYS.lock().unwrap())
    }

    /// Mouse: everything is eaten — clicks, wheel and movement (the pointer stays still and
    /// hidden over us).
    unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 && l != 0 {
            let m = &*(l as *const MSLLHOOKSTRUCT);
            if m.dwExtraInfo != MAGIC {
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, w, l)
    }

    /// Keeps our window restored and covering the primary screen (plus one pixel, see `run`).
    unsafe fn keep_covering(ours: HWND) {
        if IsIconic(ours) != 0 || IsWindowVisible(ours) == 0 {
            ShowWindow(ours, SW_RESTORE);
            ShowWindow(ours, SW_SHOW);
        }
        let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(ours, &mut r);
        if r.left != 0 || r.top != 0 || r.right - r.left != cx || r.bottom - r.top != cy + 1 {
            SetWindowPos(
                ours,
                HWND_TOPMOST,
                0,
                0,
                cx,
                cy + 1,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
            );
        }
    }

    // Hooks swallow input before Windows updates keyboard state, so track modifier/toggle keys
    // ourselves. ToUnicodeEx respects the active OS layout and composes printable Unicode.
    std::thread_local! {
        static KEY_STATE: std::cell::RefCell<[u8; 256]> = std::cell::RefCell::new(unsafe {
            let mut state = [0; 256];
            state[0x14] = (GetKeyState(0x14) & 1) as u8;
            state[0x90] = (GetKeyState(0x90) & 1) as u8;
            state
        });
    }

    /// Keyboard: keep system shortcuts blocked, translating only text for masked credential input.
    unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 && l != 0 {
            let k = &*(l as *const KBDLLHOOKSTRUCT);
            if k.dwExtraInfo == MAGIC {
                return CallNextHookEx(null_mut(), code, w, l);
            }
            let down = w as u32 == WM_KEYDOWN || w as u32 == WM_SYSKEYDOWN;
            let up = w as u32 == WM_KEYUP || w as u32 == WM_SYSKEYUP;
            if (down || up) && k.vkCode < 256 {
                KEY_STATE.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return;
                    };
                    let vk = k.vkCode as usize;
                    if down && state[vk] & 0x80 == 0 && matches!(vk, 0x14 | 0x90) {
                        state[vk] ^= 1;
                    }
                    state[vk] = (state[vk] & 1) | if down { 0x80 } else { 0 };
                    state[0x10] = state[0xa0] | state[0xa1];
                    state[0x11] = state[0xa2] | state[0xa3];
                    state[0x12] = state[0xa4] | state[0xa5];
                    if !down {
                        return;
                    }
                    let chars = match vk {
                        0x08 => vec!['\u{8}'],
                        0x1b => vec!['\u{1b}'],
                        0x0d => vec!['\r'],
                        _ => {
                            let mut utf16 = [0u16; 8];
                            let thread =
                                GetWindowThreadProcessId(GetForegroundWindow(), null_mut());
                            let n = ToUnicodeEx(
                                k.vkCode,
                                k.scanCode,
                                state.as_ptr(),
                                utf16.as_mut_ptr(),
                                utf16.len() as i32,
                                0,
                                GetKeyboardLayout(thread),
                            );
                            if n > 0 {
                                String::from_utf16_lossy(&utf16[..(n as usize).min(utf16.len())])
                                    .chars()
                                    .filter(|c| !c.is_control())
                                    .collect()
                            } else {
                                vec![]
                            }
                        }
                    };
                    if let Ok(mut keys) = KEYS.lock() {
                        for c in chars {
                            if keys.len() < 512 {
                                keys.push(c);
                            }
                        }
                    }
                });
            }
            return 1;
        }
        CallNextHookEx(null_mut(), code, w, l)
    }

    unsafe fn hook_all() -> (HHOOK, HHOOK) {
        let module = GetModuleHandleW(null());
        (
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0),
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0),
        )
    }

    unsafe extern "system" fn find_ours(hwnd: HWND, _: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        // Visible or minimized (a minimized window is what must be brought back).
        if pid == GetCurrentProcessId() && (IsWindowVisible(hwnd) != 0 || IsIconic(hwnd) != 0) {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut r);
            if r.right - r.left > 400 || IsIconic(hwnd) != 0 {
                OURS.store(hwnd as isize, Ordering::Relaxed);
                return 0;
            }
        }
        1
    }

    unsafe fn key(vk: u16, up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: MAGIC,
                },
            },
        }
    }

    unsafe fn press(vk: u16) {
        let i = [key(vk, false), key(vk, true)];
        SendInput(2, i.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }

    /// Keeps the overlay in front without touching it while all is well (that touching was the
    /// once-a-second flashing): if something else got to the front — the Start menu, a window —
    /// close the Start menu and take the foreground back.
    unsafe fn guard() {
        let mut ours = OURS.load(Ordering::Relaxed) as HWND;
        if ours.is_null() || IsWindow(ours) == 0 {
            OURS.store(0, Ordering::Relaxed);
            EnumWindows(Some(find_ours), 0);
            ours = OURS.load(Ordering::Relaxed) as HWND;
            if ours.is_null() {
                return;
            }
        }
        keep_covering(ours);
        keep_covers();
        let fg = GetForegroundWindow();
        if fg == ours {
            return;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        if !fg.is_null() && pid != GetCurrentProcessId() {
            // Start / search / any shell popup closes on Esc.
            press(VK_ESCAPE);
        }
        // Windows only hands the foreground to a process that just got input. The injected key
        // is one no keyboard has (0xE8): it satisfies that rule and does nothing else. (An Alt
        // tap was used before — but Alt puts the front window into menu mode, which made the
        // title bar / system menu show up when this ran many times in a row.)
        press(NOOP_KEY);
        SetWindowPos(
            ours,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
        );
        SetForegroundWindow(ours);
    }

    /// Black windows over every monitor but the primary one (the lock screen covers that).
    static COVERS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

    unsafe extern "system" fn cover_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // Never let these be closed or activated by the student.
        if m == WM_CLOSE || m == WM_MOUSEACTIVATE {
            return if m == WM_MOUSEACTIVATE {
                MA_NOACTIVATE as LRESULT
            } else {
                0
            };
        }
        DefWindowProcW(h, m, w, l)
    }

    unsafe extern "system" fn each_monitor(
        mon: windows_sys::Win32::Graphics::Gdi::HMONITOR,
        _: windows_sys::Win32::Graphics::Gdi::HDC,
        _: *mut RECT,
        list: LPARAM,
    ) -> BOOL {
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 && mi.dwFlags & 1 == 0 {
            // Not the primary monitor (MONITORINFOF_PRIMARY = 1).
            (*(list as *mut Vec<RECT>)).push(mi.rcMonitor);
        }
        1
    }

    /// Creates the black covers (on the hook thread, which pumps their messages).
    unsafe fn create_covers() {
        use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetStockObject, BLACK_BRUSH};
        let mut rects: Vec<RECT> = vec![];
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(each_monitor),
            &mut rects as *mut Vec<RECT> as LPARAM,
        );
        if rects.is_empty() {
            return;
        }
        let class: Vec<u16> = "VimoraCover\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(cover_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(null()),
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: GetStockObject(BLACK_BRUSH) as _,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let mut covers = COVERS.lock().unwrap();
        for r in rects {
            let h = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if !h.is_null() {
                covers.push(h as isize);
            }
        }
    }

    /// Keeps the covers shown and on top.
    unsafe fn keep_covers() {
        for &h in COVERS.lock().unwrap().iter() {
            let h = h as HWND;
            if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
                ShowWindow(h, SW_SHOWNOACTIVATE);
            }
            SetWindowPos(
                h,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }

    pub fn install() {
        std::thread::spawn(|| unsafe {
            crate::desktop::join_thread();
            create_covers();
            let mut hooks = hook_all();
            if hooks.0.is_null() || hooks.1.is_null() {
                tracing::warn!("input hooks: keyboard {:?}, mouse {:?}", hooks.0, hooks.1);
            }
            let mut renewed = std::time::Instant::now();
            let mut msg: MSG = std::mem::zeroed();
            loop {
                MsgWaitForMultipleObjects(0, null(), 0, 200, QS_ALLINPUT);
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_QUIT {
                        return;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                // Windows silently drops a low-level hook that once answered too slowly, and a
                // hook installed later by another program runs before ours. Re-hook every few
                // seconds: new hooks first, then the old ones go, so there is never a gap.
                if renewed.elapsed() > std::time::Duration::from_secs(3) {
                    renewed = std::time::Instant::now();
                    let fresh = hook_all();
                    // Only swap a hook for one that was actually installed: a failed install
                    // must never leave the keyboard or mouse unguarded.
                    if !fresh.0.is_null() {
                        if !hooks.0.is_null() {
                            UnhookWindowsHookEx(hooks.0);
                        }
                        hooks.0 = fresh.0;
                    } else {
                        tracing::warn!("keyboard hook could not be renewed");
                    }
                    if !fresh.1.is_null() {
                        if !hooks.1.is_null() {
                            UnhookWindowsHookEx(hooks.1);
                        }
                        hooks.1 = fresh.1;
                    } else {
                        tracing::warn!("mouse hook could not be renewed");
                    }
                }
            }
        });
        std::thread::spawn(|| {
            crate::desktop::join_thread();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
                unsafe { guard() };
            }
        });
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn overlay_dev_screenshot(ctx: &egui::Context) {
    let Ok(path) = std::env::var("VIMORA_OVERLAY_SCREENSHOT") else {
        return;
    };
    if (2.0..2.05).contains(&ctx.input(|i| i.time)) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
    }
    let shot = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some(image.clone()),
            _ => None,
        })
    });
    if let Some(img) = shot {
        let rgb: Vec<u8> = img
            .pixels
            .iter()
            .flat_map(|c| [c.r(), c.g(), c.b()])
            .collect();
        if let Ok(f) = std::fs::File::create(path) {
            let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(f, 90).encode(
                &rgb,
                img.size[0] as u32,
                img.size[1] as u32,
                image::ExtendedColorType::Rgb8,
            );
        }
        std::process::exit(0);
    }
    ctx.request_repaint();
}
