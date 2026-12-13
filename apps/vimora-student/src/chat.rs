//! Student chat panel (`vimora-student chat`), docked to the right screen edge like AIMP's
//! docked mode.
//!
//! * A new teacher message slides the panel in once (**shown**), as if pushed in from beyond the
//!   right screen edge: the window keeps its size and only moves (resizing it every frame
//!   flickered). If the student doesn't touch it (pointer or typing) within a few seconds, it
//!   slides back out (**collapsed**).
//! * The collapsed panel is an invisible strip on the screen edge. Hovering it slides the panel
//!   out (**peek**) — unless a full-screen program is in front; the pointer leaving hides it.
//! * Once the panel has been on screen for a moment, the agent is told it was read ("READ" on
//!   stdout), which the teacher sees as the second tick.
//! * When the teacher ends the chat the agent closes stdin / sends `End` and the process exits,
//!   so it can't be reopened until the teacher writes again.
//!
//! Driven by the agent over stdin (length-prefixed bincode [`ChatIn`]); the student's replies
//! go to stdout as one JSON string per line.

use eframe::egui;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vimora_ui::{icons, Palette, ResponseExt, ThemeMode};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChatIn {
    /// A message from the teacher.
    Teacher {
        text: String,
        time: String,
    },
    /// The teacher ended the chat.
    End,
    /// Open and focus the composer at the student's request.
    Show,
    File {
        name: String,
        path: std::path::PathBuf,
        time: String,
    },
    /// A reply queued successfully to the current teacher connection.
    Own {
        text: String,
        path: Option<std::path::PathBuf>,
        time: String,
    },
    Notice(String),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ChatOut {
    Text(String),
    File(std::path::PathBuf),
    QuickReply(vimora_core::StudentReply),
}

fn output(action: &ChatOut) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{}", serde_json::to_string(action)?)?;
    out.flush()
}

const OPEN_W: f32 = 380.0;
/// The collapsed panel: thin and fully transparent, only there to be hovered.
const STRIP_W: f32 = 6.0;
const PEEK_LINGER: Duration = Duration::from_millis(700);
/// A message that pops the panel out hides it again after this, unless the student uses it.
const AUTO_HIDE: Duration = Duration::from_secs(6);
/// On screen this long = read.
const READ_AFTER: Duration = Duration::from_millis(1200);
const SLIDE_SECS: f32 = 0.18;
/// Composer row: the input and the send button share this height.
const CONTROL_H: f32 = 40.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Pinned,
    Peek,
    Collapsed,
}

struct Msg {
    mine: bool,
    text: String,
    time: String,
    path: Option<std::path::PathBuf>,
}

#[derive(Default)]
struct Inbox {
    messages: Vec<Msg>,
    /// Arrived while collapsed.
    unseen: usize,
    new_message: bool,
    show: bool,
    notice: String,
    picking_file: bool,
}

pub fn run() -> anyhow::Result<()> {
    let inbox: Arc<Mutex<Inbox>> = Arc::default();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!(
                "{} — {}",
                vimora_ui::PRODUCT_NAME,
                crate::layout::text("Messages", "Сообщения")
            ))
            .with_icon(crate::smallwin::icon())
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_min_inner_size([OPEN_W, 200.0])
            .with_inner_size([OPEN_W, 640.0])
            // Hidden until it has been moved to the right screen edge (no jump on start).
            .with_visible(false),
        renderer: crate::ui_renderer(),
        ..Default::default()
    };
    let i2 = inbox.clone();
    eframe::run_native(
        "vimora-chat",
        opts,
        Box::new(move |cc| {
            vimora_ui::install_fonts(&cc.egui_ctx);
            let mode = if cc.egui_ctx.style().visuals.dark_mode {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            };
            vimora_ui::apply_theme(&cc.egui_ctx, mode);
            spawn_stdin_reader(i2.clone(), cc.egui_ctx.clone());
            Ok(Box::new(ChatApp {
                inbox: i2,
                mode: Mode::Pinned,
                width: STRIP_W,
                last_geometry: None,
                left_at: None,
                draft: String::new(),
                shown_at: Instant::now(),
                touched: false,
                read: 0,
                scroll_down: true,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("chat: {e}"))
}

fn spawn_stdin_reader(inbox: Arc<Mutex<Inbox>>, ctx: egui::Context) {
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut len = [0u8; 4];
            if stdin.read_exact(&mut len).is_err() {
                break;
            }
            let size = u32::from_be_bytes(len) as usize;
            if size > 64 * 1024 {
                break;
            }
            let mut buf = vec![0u8; size];
            if stdin.read_exact(&mut buf).is_err() {
                break;
            }
            match bincode::deserialize::<ChatIn>(&buf) {
                Ok(ChatIn::Teacher { text, time }) => {
                    let mut i = inbox.lock().unwrap();
                    i.messages.push(Msg {
                        mine: false,
                        text,
                        time,
                        path: None,
                    });
                    i.new_message = true;
                    i.unseen += 1;
                }
                Ok(ChatIn::Show) => inbox.lock().unwrap().show = true,
                Ok(ChatIn::File { name, path, time }) => {
                    let mut i = inbox.lock().unwrap();
                    i.messages.push(Msg {
                        mine: false,
                        text: format!("{}: {name}", crate::layout::text("File", "Файл")),
                        time,
                        path: Some(path),
                    });
                    i.new_message = true;
                    i.unseen += 1;
                }
                Ok(ChatIn::Own { text, path, time }) => {
                    let mut i = inbox.lock().unwrap();
                    i.messages.push(Msg {
                        mine: true,
                        text,
                        time,
                        path,
                    });
                    i.new_message = true;
                    i.notice.clear();
                }
                Ok(ChatIn::Notice(text)) => inbox.lock().unwrap().notice = text,
                Ok(ChatIn::End) => break,
                Err(_) => continue,
            }
            ctx.request_repaint();
        }
        // Teacher ended the chat or the agent went away.
        std::process::exit(0);
    });
}

struct ChatApp {
    inbox: Arc<Mutex<Inbox>>,
    mode: Mode,
    /// How much of the panel is on screen right now (animated): the rest is beyond the right
    /// screen edge.
    width: f32,
    last_geometry: Option<(f32, f32, f32)>,
    /// When the pointer left the panel while peeking.
    left_at: Option<Instant>,
    draft: String,
    /// When it last slid out on its own (new message).
    shown_at: Instant,
    /// The student used it since then (pointer or typing): it stays.
    touched: bool,
    /// Teacher messages already reported as read.
    read: usize,
    /// Jump to the newest message on the next frame.
    scroll_down: bool,
}

impl ChatApp {
    fn send(&mut self) {
        let t = self.draft.trim().to_string();
        if t.is_empty() {
            return;
        }
        if output(&ChatOut::Text(t)).is_ok() {
            self.draft.clear();
            self.inbox.lock().unwrap().notice = crate::layout::text("Sending…", "Отправка…").into();
        }
    }

    fn pick_file(&self, ctx: &egui::Context) {
        let inbox = self.inbox.clone();
        {
            let mut i = inbox.lock().unwrap();
            if i.picking_file {
                return;
            }
            i.picking_file = true;
        }
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new().pick_file() {
                let result = output(&ChatOut::File(path));
                inbox.lock().unwrap().notice = match result {
                    Ok(()) => crate::layout::text("Sending…", "Отправка…").into(),
                    Err(e) => format!("{}: {e}", crate::layout::text("Not sent", "Не отправлено")),
                };
            }
            inbox.lock().unwrap().picking_file = false;
            ctx.request_repaint();
        });
    }

    /// The window is always the whole panel (`OPEN_W` wide, as tall as the usable screen); it
    /// sits so that `width` of it is on screen and the rest beyond the right edge.
    fn place(&mut self, ctx: &egui::Context) {
        // The usable screen without the taskbar (Windows reports the work area; elsewhere the
        // whole monitor is used).
        let monitor = ctx
            .input(|i| i.viewport().monitor_size)
            .unwrap_or(egui::vec2(1920.0, 1080.0));
        let ppp = ctx.pixels_per_point().max(0.5);
        let (_, top, right, bottom) = work_area()
            .map(|(l, t, r, b)| (l / ppp, t / ppp, r / ppp, b / ppp))
            .unwrap_or((0.0, 0.0, monitor.x, monitor.y));
        let h = (bottom - top).round();
        let x = (right - self.width).round();
        let y = top.round();
        let geo = (x, y, h);
        if self.last_geometry != Some(geo) {
            let first = self.last_geometry.is_none();
            if self.last_geometry.is_none_or(|g| g.2 != h) {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(OPEN_W, h)));
            }
            self.last_geometry = Some(geo);
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
            if first {
                // Placed beyond the edge (only an unseen strip on screen): show it, then it
                // slides in.
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            }
        }
    }
}

/// The part of the primary screen not taken by the taskbar, in physical pixels
/// (left, top, right, bottom). Windows only.
#[cfg(windows)]
pub(crate) fn work_area() -> Option<(f32, f32, f32, f32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut _, 0) };
    (ok != 0 && r.right > r.left && r.bottom > r.top).then_some((
        r.left as f32,
        r.top as f32,
        r.right as f32,
        r.bottom as f32,
    ))
}

#[cfg(not(windows))]
pub(crate) fn work_area() -> Option<(f32, f32, f32, f32)> {
    None
}

/// HH:MM local time for chat stamps.
pub fn now_hhmm() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

impl eframe::App for ChatApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        dev_screenshot(ctx);
        let p = vimora_ui::palette(ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            // Alt+F4 & co. only hide it; the teacher decides when the chat ends.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.mode = Mode::Collapsed;
        }

        // State machine.
        let hovered = ctx.input(|i| i.pointer.hover_pos().is_some());
        let typing = ctx.input(|i| i.viewport().focused.unwrap_or(false))
            || self.inbox.lock().unwrap().picking_file;
        {
            let mut inbox = self.inbox.lock().unwrap();
            if std::mem::take(&mut inbox.show) {
                self.mode = Mode::Pinned;
                self.shown_at = Instant::now();
                self.touched = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.memory_mut(|m| m.request_focus(egui::Id::new("chat-input")));
            }
            if std::mem::take(&mut inbox.new_message) {
                // Pops out once for a new message.
                if self.mode == Mode::Collapsed {
                    self.mode = Mode::Pinned;
                    self.shown_at = Instant::now();
                    self.touched = false;
                }
                self.scroll_down = true;
            }
            if self.mode != Mode::Collapsed {
                inbox.unseen = 0;
            }
        }
        if self.mode == Mode::Pinned {
            if hovered || typing {
                self.touched = true;
                self.shown_at = Instant::now();
            } else if self.shown_at.elapsed() > if self.touched { PEEK_LINGER } else { AUTO_HIDE } {
                self.mode = Mode::Collapsed;
            }
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        match self.mode {
            Mode::Collapsed if hovered && !fullscreen_app_active() => {
                self.mode = Mode::Peek;
                self.left_at = None;
                self.scroll_down = true;
            }
            Mode::Peek if !hovered => {
                let t = *self.left_at.get_or_insert_with(Instant::now);
                if t.elapsed() > PEEK_LINGER {
                    self.mode = Mode::Collapsed;
                    self.left_at = None;
                }
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Mode::Peek if typing => self.left_at = None,
            Mode::Peek => self.left_at = None,
            _ => {}
        }
        // Read receipt: open and on screen for a moment.
        if self.mode != Mode::Collapsed && self.width >= OPEN_W - 1.0 {
            let teacher = self
                .inbox
                .lock()
                .unwrap()
                .messages
                .iter()
                .filter(|m| !m.mine)
                .count();
            if teacher > self.read
                && (hovered || self.shown_at.elapsed() > READ_AFTER || self.mode == Mode::Peek)
            {
                self.read = teacher;
                let mut out = std::io::stdout().lock();
                let _ = writeln!(out, "READ").and_then(|_| out.flush());
            }
            ctx.request_repaint_after(Duration::from_millis(300));
        }

        // Slide.
        let target = if self.mode == Mode::Collapsed {
            STRIP_W
        } else {
            OPEN_W
        };
        // Eased: quick at first, settling softly (like a panel pushed in by hand).
        let dt = ctx.input(|i| i.stable_dt).min(0.05);
        if (self.width - target).abs() > 0.5 {
            let k = 1.0 - (-dt / SLIDE_SECS * 3.2).exp();
            self.width += (target - self.width) * k;
            if (self.width - target).abs() <= 0.5 {
                self.width = target;
            }
            ctx.request_repaint();
        }
        self.place(ctx);

        // Fully out: the strip left on screen is see-through and only reacts to the pointer.
        let hidden = self.width <= STRIP_W + 0.5;
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(if hidden {
                egui::Color32::TRANSPARENT
            } else {
                p.panel
            }))
            .show(ctx, |ui| {
                if !hidden {
                    self.panel(ui, &p);
                }
            });
    }
}

/// Dev aid: `VIMORA_CHAT_SCREENSHOT=out.jpg` saves the panel after 3 s and exits.
fn dev_screenshot(ctx: &egui::Context) {
    let Ok(path) = std::env::var("VIMORA_CHAT_SCREENSHOT") else {
        return;
    };
    let t = ctx.input(|i| i.time);
    if (3.0..3.05).contains(&t) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
    }
    let shot = ctx.input(|i| {
        i.events.iter().find_map(|e| {
            if let egui::Event::Screenshot { image, .. } = e {
                Some(image.clone())
            } else {
                None
            }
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

/// Is a full-screen program in front (a video, a game, a presentation)? Then hovering the
/// screen edge must not pull the chat over it.
#[cfg(windows)]
fn fullscreen_app_active() -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowRect,
    };
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
        let class = String::from_utf16_lossy(&cls[..n]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return false; // the desktop itself
        }
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(fg, &mut r);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return false;
        }
        let m = mi.rcMonitor;
        // A maximised window leaves the taskbar free; full screen covers the whole monitor.
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn fullscreen_app_active() -> bool {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let Ok((c, screen)) = x11rb::connect(None) else {
        return false;
    };
    let root = c.setup().roots[screen].root;
    let atom = |n: &str| {
        c.intern_atom(false, n.as_bytes())
            .ok()?
            .reply()
            .ok()
            .map(|r| r.atom)
    };
    (|| -> Option<bool> {
        let (active, state, full) = (
            atom("_NET_ACTIVE_WINDOW")?,
            atom("_NET_WM_STATE")?,
            atom("_NET_WM_STATE_FULLSCREEN")?,
        );
        let r = c
            .get_property(false, root, active, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        let win = r.value32()?.next()?;
        if win == 0 {
            return Some(false);
        }
        let s = c
            .get_property(false, win, state, AtomEnum::ATOM, 0, 32)
            .ok()?
            .reply()
            .ok()?;
        let fullscreen = s.value32()?.any(|a| a == full);
        Some(fullscreen)
    })()
    .unwrap_or(false)
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
fn fullscreen_app_active() -> bool {
    false
}

impl ChatApp {
    fn panel(&mut self, ui: &mut egui::Ui, p: &Palette) {
        const HEADER_H: f32 = 48.0;
        const COMPOSER_H: f32 = 160.0;
        let full = ui.max_rect();
        ui.painter().rect_stroke(
            full.shrink(0.5),
            egui::Rounding::ZERO,
            egui::Stroke::new(1.0_f32, p.line),
        );

        // Header
        let head = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), HEADER_H));
        ui.painter().hline(
            head.x_range(),
            head.bottom() - 0.5,
            egui::Stroke::new(1.0_f32, p.line),
        );
        ui.painter().text(
            egui::pos2(head.left() + 18.0, head.center().y),
            egui::Align2::LEFT_CENTER,
            icons::GRADUATION_CAP,
            egui::FontId::proportional(16.0),
            p.accent,
        );
        ui.painter().text(
            egui::pos2(head.left() + 42.0, head.center().y),
            egui::Align2::LEFT_CENTER,
            crate::layout::text("Teacher", "Учитель"),
            egui::FontId::new(15.0, vimora_ui::bold()),
            p.strong,
        );
        let hide = egui::Rect::from_min_size(
            egui::pos2(head.right() - 42.0, head.top() + 8.0),
            egui::vec2(32.0, 32.0),
        );
        if ui
            .put(hide, egui::Button::new(icons::CHEVRON_RIGHT))
            .tip(format!(
                "{} · {}",
                crate::layout::text("Hide", "Скрыть"),
                crate::config::chat_hotkey_label()
            ))
            .clicked()
        {
            self.mode = Mode::Collapsed;
            ui.memory_mut(|m| m.surrender_focus(egui::Id::new("chat-input")));
        }
        // Messages
        let list = egui::Rect::from_min_max(
            egui::pos2(full.left(), head.bottom()),
            egui::pos2(full.right(), full.bottom() - COMPOSER_H),
        );
        ui.painter()
            .rect_filled(list.shrink(1.0), egui::Rounding::ZERO, p.bg);
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(list), |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false; 2])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    egui::Frame::none()
                        .inner_margin(egui::Margin::symmetric(14.0, 12.0))
                        .show(ui, |ui| {
                            ui.set_width(list.width() - 28.0);
                            let max_w = (list.width() - 28.0) * 0.8;
                            for m in &self.inbox.lock().unwrap().messages {
                                let side = if m.mine {
                                    egui::Layout::top_down(egui::Align::Max)
                                } else {
                                    egui::Layout::top_down(egui::Align::Min)
                                };
                                ui.with_layout(side, |ui| {
                                    let (fill, ink, meta) = if m.mine {
                                        (
                                            p.accent,
                                            egui::Color32::WHITE,
                                            egui::Color32::from_white_alpha(200),
                                        )
                                    } else {
                                        (p.card_hover, p.text, p.faint)
                                    };
                                    egui::Frame::none()
                                        .fill(fill)
                                        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.set_max_width(max_w);
                                            ui.with_layout(
                                                egui::Layout::top_down(egui::Align::Min),
                                                |ui| {
                                                    vimora_ui::chat_text(
                                                        ui,
                                                        &m.text,
                                                        ink,
                                                        crate::layout::text(
                                                            "Copy message",
                                                            "Копировать сообщение",
                                                        ),
                                                    );
                                                    if let Some(path) = &m.path {
                                                        if ui
                                                            .button(crate::layout::text(
                                                                "OPEN FOLDER",
                                                                "ОТКРЫТЬ ПАПКУ",
                                                            ))
                                                            .tip(crate::layout::text(
                                                                "Open the file's folder",
                                                                "Открыть папку с файлом",
                                                            ))
                                                            .clicked()
                                                        {
                                                            let parent = path
                                                                .parent()
                                                                .map(std::path::Path::to_path_buf);
                                                            std::thread::spawn(move || {
                                                                if let Some(dir) = parent {
                                                                    let _ =
                                                                        crate::system::open_path(
                                                                            &dir,
                                                                        );
                                                                }
                                                            });
                                                        }
                                                    }
                                                    ui.label(
                                                        egui::RichText::new(&m.time)
                                                            .size(10.5)
                                                            .color(meta),
                                                    );
                                                },
                                            );
                                        });
                                });
                                ui.add_space(8.0);
                            }
                            // Opening or a new message: show the newest one.
                            if std::mem::take(&mut self.scroll_down) {
                                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                            }
                        });
                });
        });

        // Composer
        let comp = egui::Rect::from_min_max(
            egui::pos2(full.left(), full.bottom() - COMPOSER_H),
            full.max,
        );
        ui.painter().hline(
            comp.x_range(),
            comp.top() + 0.5,
            egui::Stroke::new(1.0_f32, p.line),
        );
        // Input and send button: one height, centred in the composer.
        let quick = egui::Rect::from_min_size(
            egui::pos2(comp.left() + 14.0, comp.top() + 8.0),
            egui::vec2(comp.width() - 28.0, 48.0),
        );
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(quick), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let width = (ui.available_width() - 8.0) / 3.0;
                for (en, ru, reply, color) in [
                    (
                        "I'm done",
                        "Я сделал",
                        vimora_core::StudentReply::Done,
                        p.success,
                    ),
                    (
                        "I have a problem",
                        "У меня проблема",
                        vimora_core::StudentReply::Problem,
                        p.danger,
                    ),
                    (
                        "Need help",
                        "Нужна помощь",
                        vimora_core::StudentReply::NeedHelp,
                        egui::Color32::from_rgb(245, 202, 66),
                    ),
                ] {
                    let text = crate::layout::text(en, ru);
                    if ui
                        .add_sized(
                            [width, 40.0],
                            egui::Button::new(
                                egui::RichText::new(text.to_uppercase())
                                    .size(9.0)
                                    .color(egui::Color32::BLACK),
                            )
                            .fill(color)
                            .stroke(egui::Stroke::NONE),
                        )
                        .clicked()
                        && output(&ChatOut::QuickReply(reply)).is_ok()
                    {
                        self.inbox.lock().unwrap().notice =
                            crate::layout::text("Sending…", "Отправка…").into();
                    }
                }
            });
        });
        let notice = self.inbox.lock().unwrap().notice.clone();
        let hint = format!(
            "{} — {} · {}",
            crate::config::chat_hotkey_label(),
            crate::layout::text("chat", "чат"),
            crate::layout::text("Files: up to 20 MiB", "Файлы: до 20 МиБ")
        );
        ui.painter().text(
            egui::pos2(comp.left() + 14.0, comp.bottom() - 14.0),
            egui::Align2::LEFT_CENTER,
            if notice.is_empty() { &hint } else { &notice },
            egui::FontId::proportional(11.0),
            p.muted,
        );
        let inner = egui::Rect::from_min_size(
            egui::pos2(comp.left() + 14.0, comp.top() + 62.0),
            egui::vec2(comp.width() - 28.0, CONTROL_H),
        );
        let send_rect = egui::Rect::from_min_size(
            egui::pos2(inner.right() - CONTROL_H, inner.top()),
            egui::vec2(CONTROL_H, CONTROL_H),
        );
        let file_rect = egui::Rect::from_min_size(inner.min, egui::vec2(CONTROL_H, CONTROL_H));
        if ui
            .put(file_rect, egui::Button::new(icons::FILE_UP))
            .tip(crate::layout::text(
                "Send a file to the teacher · up to 20 MiB",
                "Отправить учителю файл · до 20 МиБ",
            ))
            .clicked()
        {
            self.pick_file(ui.ctx());
        }
        let edit_rect = egui::Rect::from_min_max(
            egui::pos2(file_rect.right() + 8.0, inner.top()),
            egui::pos2(send_rect.left() - 8.0, inner.bottom()),
        );
        let focused = ui.memory(|m| m.has_focus(egui::Id::new("chat-input")));
        ui.painter().rect(
            edit_rect,
            egui::Rounding::ZERO,
            p.sunken,
            egui::Stroke::new(1.0_f32, if focused { p.accent } else { p.line_strong }),
        );
        let field = edit_rect.shrink2(egui::vec2(10.0, 1.0));
        let edit = ui.put(
            field,
            egui::TextEdit::multiline(&mut self.draft)
                .id(egui::Id::new("chat-input"))
                .frame(false)
                .margin(egui::vec2(0.0, 0.0))
                .hint_text(crate::layout::text("Write a reply…", "Напишите ответ…"))
                .desired_rows(1)
                .vertical_align(egui::Align::Center)
                .desired_width(field.width())
                .min_size(field.size())
                .return_key(Some(egui::KeyboardShortcut::new(
                    egui::Modifiers::SHIFT,
                    egui::Key::Enter,
                ))),
        );
        let enter =
            edit.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
        let send = ui.interact(send_rect, egui::Id::new("chat-send"), egui::Sense::click());
        let ready = !self.draft.trim().is_empty();
        let fill = if !ready {
            p.hover
        } else if send.hovered() {
            p.accent_ink
        } else {
            p.accent
        };
        ui.painter()
            .rect_filled(send_rect, egui::Rounding::ZERO, fill);
        ui.painter().text(
            send_rect.center(),
            egui::Align2::CENTER_CENTER,
            icons::SEND,
            egui::FontId::proportional(17.0),
            if ready { egui::Color32::WHITE } else { p.faint },
        );
        if (send.clicked() || enter) && ready {
            self.send();
            edit.request_focus();
        }
    }
}
