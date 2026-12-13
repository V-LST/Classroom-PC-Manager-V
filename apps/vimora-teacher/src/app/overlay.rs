//! Modal / drawer framework with a blurred backdrop, and what confirming each dialog does.

use super::*;
#[allow(unused_imports)]
use vimora_ui::{tf, tr};

/// Open/close animation length for modals and drawers.
/// Drawer slide: quick, but long enough to be seen.
const OVERLAY_ANIM_SECS: f32 = 0.26;
/// Overlay header and footer bar heights.
/// Width of every right-side drawer.
pub(super) const DRAWER_W: f32 = 680.0;
/// The same space on every side of the header, the content and the footer of a modal.
const PAD: f32 = 16.0;
const HEADER_H: f32 = 24.0 + 2.0 * PAD;
const FOOTER_H: f32 = 34.0 + 2.0 * PAD;

/// Current system hostname of a connected computer.
fn all_hostname(hub: &SharedHub, id: u64) -> Option<String> {
    hub.lock()
        .unwrap()
        .students
        .get(&id)
        .map(|s| s.info.hostname.clone())
}

/// Cheap "frosted glass": downscale 8x by averaging, then a few box-blur passes.
/// Drawn stretched with linear filtering, it reads as a smooth blur.
pub(super) fn blur(img: &egui::ColorImage) -> egui::ColorImage {
    const F: usize = 8;
    let (w, h) = (img.size[0], img.size[1]);
    let (sw, sh) = ((w / F).max(1), (h / F).max(1));
    let mut px = vec![[0f32; 3]; sw * sh];
    for y in 0..sh {
        for x in 0..sw {
            let mut acc = [0f32; 3];
            for dy in 0..F {
                for dx in 0..F {
                    let c = img.pixels[((y * F + dy).min(h - 1)) * w + (x * F + dx).min(w - 1)];
                    acc[0] += c.r() as f32;
                    acc[1] += c.g() as f32;
                    acc[2] += c.b() as f32;
                }
            }
            let n = (F * F) as f32;
            px[y * sw + x] = [acc[0] / n, acc[1] / n, acc[2] / n];
        }
    }
    let r = 2i32;
    let pass = |px: &mut Vec<[f32; 3]>, horizontal: bool| {
        let src = px.clone();
        for y in 0..sh {
            for x in 0..sw {
                let mut acc = [0f32; 3];
                let mut n = 0.0;
                for d in -r..=r {
                    let (xx, yy) = if horizontal {
                        ((x as i32 + d).clamp(0, sw as i32 - 1) as usize, y)
                    } else {
                        (x, (y as i32 + d).clamp(0, sh as i32 - 1) as usize)
                    };
                    let c = src[yy * sw + xx];
                    acc = [acc[0] + c[0], acc[1] + c[1], acc[2] + c[2]];
                    n += 1.0;
                }
                px[y * sw + x] = [acc[0] / n, acc[1] / n, acc[2] / n];
            }
        }
    };
    for _ in 0..3 {
        pass(&mut px, true);
        pass(&mut px, false);
    }
    let pixels = px
        .iter()
        .map(|c| Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8))
        .collect();
    egui::ColorImage {
        size: [sw, sh],
        pixels,
    }
}

impl TeacherApp {
    /// Opens a modal/drawer after grabbing a snapshot of the teacher for the blurred backdrop.
    pub(super) fn open_dialog(&mut self, d: Dialog) {
        // A menu that led here is gone (it must not stay above the window).
        self.ctx_menu = None;
        if self.dialog.is_some() {
            let leaving_chat = matches!(self.dialog, Some(Dialog::Message { .. }))
                && !matches!(d, Dialog::Message { .. });
            if leaving_chat {
                self.hub.lock().unwrap().end_chat();
            }
            self.dialog = Some(d); // switching overlays: keep the current backdrop
            return;
        }
        self.pending = Some((d, Instant::now()));
        self.want_snapshot = true;
    }

    /// Closes the open overlay; it keeps being drawn while it animates out.
    pub(super) fn close_dialog(&mut self) {
        if matches!(self.dialog, Some(Dialog::Message { .. })) {
            // Closing the chat ends it on the students' screens too.
            self.hub.lock().unwrap().end_chat();
        }
        self.closing = self.dialog.take();
        self.pending_assign.clear();
    }

    /// Handles snapshots: dev screenshots and blurred backdrops.
    pub(super) fn snapshots(&mut self, ctx: &egui::Context) {
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = shot {
            if self.dev_shot {
                if let Some((path, _)) = &self.screenshot {
                    let rgb: Vec<u8> = img
                        .pixels
                        .iter()
                        .flat_map(|c| [c.r(), c.g(), c.b()])
                        .collect();
                    let (w, h) = (img.size[0] as u32, img.size[1] as u32);
                    if let Ok(f) = std::fs::File::create(path) {
                        let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(f, 90).encode(
                            &rgb,
                            w,
                            h,
                            image::ExtendedColorType::Rgb8,
                        );
                    }
                }
                self.quit_now(ctx);
            } else if let Some((d, _)) = self.pending.take() {
                self.backdrop =
                    Some(ctx.load_texture("backdrop", blur(&img), TextureOptions::LINEAR));
                self.dialog = Some(d);
            }
        }
        // Never wait long for the snapshot: open with a plain dim instead.
        if self
            .pending
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() > Duration::from_millis(350))
        {
            self.dialog = self.pending.take().map(|(d, _)| d);
        }
        if self.pending.is_some() {
            ctx.request_repaint();
        }
    }

    /// Result messages (command outcomes) stacked at the bottom right, above the status bar.
    pub(super) fn toasts(&mut self, ctx: &egui::Context, p: &Palette) {
        let now = Instant::now();
        let items: Vec<(bool, String, Duration)> = {
            let mut h = self.hub.lock().unwrap();
            h.toasts.retain(|t| {
                now.duration_since(t.at) < Duration::from_secs(if t.ok { 6 } else { 12 })
            });
            h.toasts
                .iter()
                .map(|t| (t.ok, t.text.clone(), now.duration_since(t.at)))
                .collect()
        };
        if items.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        let screen = ctx.screen_rect();
        let w = 380.0_f32.min(screen.width() - 24.0);
        let mut dismiss: Option<usize> = None;
        let mut y = screen.bottom() - super::navbar::STATUS_H - 12.0;
        // With a window open on the right, the notifications come up at the bottom left.
        let left = self.dialog.is_some() || self.closing.is_some();
        for (i, (ok, text, age)) in items.iter().enumerate().rev() {
            let col = if *ok { p.accent } else { p.danger };
            let fade = (age.as_secs_f32() / 0.18).min(1.0);
            let r = egui::Area::new(egui::Id::new(("toast", i)))
                .order(egui::Order::Tooltip)
                .pivot(if left {
                    Align2::LEFT_BOTTOM
                } else {
                    Align2::RIGHT_BOTTOM
                })
                .fixed_pos(if left {
                    pos2(screen.left() + 12.0, y)
                } else {
                    pos2(screen.right() - 12.0, y)
                })
                .show(ctx, |ui| {
                    ui.set_opacity(fade);
                    Frame::none()
                        .fill(p.card)
                        .stroke(Stroke::new(1.0_f32, p.line_strong))
                        .shadow(egui::epaint::Shadow {
                            offset: vec2(0.0, 6.0),
                            blur: 20.0,
                            spread: 0.0,
                            color: Color32::from_black_alpha(if p.dark { 110 } else { 35 }),
                        })
                        .show(ui, |ui| {
                            ui.set_width(w);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let (bar, _) =
                                    ui.allocate_exact_size(vec2(4.0, 44.0), Sense::hover());
                                ui.painter().rect_filled(bar, Rounding::ZERO, col);
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(if *ok {
                                        icons::CIRCLE_CHECK
                                    } else {
                                        icons::TRIANGLE_ALERT
                                    })
                                    .size(16.0)
                                    .color(col),
                                );
                                ui.add_space(10.0);
                                // Two lines at most, left-aligned, cut with "…".
                                let mut job = egui::text::LayoutJob::simple(
                                    text.clone(),
                                    FontId::proportional(13.0),
                                    p.text,
                                    w - 62.0,
                                );
                                job.wrap.max_rows = 2;
                                job.wrap.overflow_character = Some('…');
                                let g = ui.fonts(|f| f.layout_job(job));
                                let (r, _) =
                                    ui.allocate_exact_size(vec2(w - 58.0, 44.0), Sense::hover());
                                ui.painter().galley(
                                    pos2(r.left(), r.center().y - g.size().y / 2.0),
                                    g,
                                    p.text,
                                );
                            });
                        });
                })
                .response;
            y = r.rect.top() - 8.0;
            if r.interact(Sense::click()).clicked() {
                dismiss = Some(i);
            }
        }
        if let Some(i) = dismiss {
            self.hub.lock().unwrap().toasts.remove(i);
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context, p: &Palette, all_views: &[View]) {
        // Forms only deal with connected computers.
        let connected: Vec<View> = if self.dialog.is_some() || self.closing.is_some() {
            all_views.iter().filter(|v| v.online).cloned().collect()
        } else {
            vec![]
        };
        let all: &[View] = &connected;
        // 0 → 1 while opening, 1 → 0 while closing; eased below.
        let live = self.dialog.is_some();
        let t = ctx.animate_bool_with_time(egui::Id::new("overlay-anim"), live, OVERLAY_ANIM_SECS);
        if live {
            self.closing = None;
        } else if self.closing.is_none() || t <= 0.0 {
            self.closing = None;
            self.backdrop = None;
            return;
        }
        let ease = 1.0 - (1.0 - t).powi(3); // ease-out cubic
                                            // The Shadow drawer acts on the computers ticked in its own list.
        let targets = match self.dialog.as_ref().or(self.closing.as_ref()) {
            Some(Dialog::Freeze { chosen, .. }) => all
                .iter()
                .map(|v| v.id)
                .filter(|id| chosen.contains(id))
                .collect(),
            _ => self.targets(all),
        };
        let n = targets.len();
        // Power window "Yoqish": the offline computers it would wake (selected ones, else the
        // offline ones of the current tab), and how many of them have a known address.
        let wake_keys: Vec<String> = if matches!(
            self.dialog.as_ref().or(self.closing.as_ref()),
            Some(Dialog::Power(PowerChoice::Wake))
        ) {
            let sel: Vec<&View> = all_views
                .iter()
                .filter(|v| !v.online && self.selected.contains(&v.id))
                .collect();
            let list: Vec<&View> = if sel.is_empty() {
                all_views
                    .iter()
                    .filter(|v| !v.online && self.in_tab(v))
                    .collect()
            } else {
                sel
            };
            list.iter().map(|v| v.key.clone()).collect()
        } else {
            vec![]
        };
        let offline = wake_keys.len();
        let offline_with_mac = {
            let c = self.cfg.read().unwrap();
            wake_keys
                .iter()
                .filter(|k| wake_mac(&c, k).is_some())
                .count()
        };
        let hub = self.hub.clone();
        let cfg = self.cfg.clone();
        let screen = ctx.screen_rect();
        let settings_open = matches!(self.dialog, Some(Dialog::Settings(_)));
        let fingerprint = if settings_open {
            vimora_core::auth::fingerprint(&hub.lock().unwrap().identity.public())
        } else {
            String::new()
        };
        let scx = SettingsCtx {
            fingerprint: &fingerprint,
            phase: if settings_open {
                self.updater.phase()
            } else {
                Default::default()
            },
            latest: match self.updater.phase() {
                crate::update::Phase::Available(r) => r.version,
                _ => vimora_update::current().to_string(),
            },
            saved: self
                .saved_at
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2)),
            dirty: self.settings_dirty.is_some(),
        };
        let latest = scx.latest.clone();
        let policies = {
            let c = self.cfg.read().unwrap();
            (c.update_policies.clone(), c.update_policy)
        };
        let mut settings_out = SettingsOut::default();
        let mut settings_before: Option<TeacherConfig> = None;

        // Backdrop: blurred snapshot of the teacher (or a plain dim until it's ready).
        let backdrop_clicked = egui::Area::new(egui::Id::new("backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.set_opacity(ease);
                let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                if let Some(t) = &self.backdrop {
                    ui.painter().image(
                        t.id(),
                        r,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    ui.painter().rect_filled(
                        r,
                        Rounding::ZERO,
                        Color32::from_black_alpha(if p.dark { 70 } else { 25 }),
                    );
                } else {
                    ui.painter()
                        .rect_filled(r, Rounding::ZERO, Color32::from_black_alpha(130));
                }
                resp.clicked()
            })
            .inner;

        let Some(dialog) = (if live {
            self.dialog.as_mut()
        } else {
            self.closing.as_mut()
        }) else {
            return;
        };
        // Drawers on the right edge for everything except the two short questions
        // (new room, power), which stay small modals.
        let drawer = !matches!(dialog, Dialog::Room { .. } | Dialog::Power(_));
        let (title, width) = match dialog {
            Dialog::Message { .. } => (tr("Xabarlar"), 460.0),
            Dialog::Launch { .. } => (tr("Buyruq"), 520.0),
            Dialog::File(_) => (tr("Fayl yuborish"), 500.0),
            Dialog::Net { .. } => (tr("Bloklash"), 540.0),
            Dialog::Power(_) => (tr("Kompyuterlarni boshqarish"), 540.0),
            Dialog::Settings(_) => (tr("Sozlamalar"), SETTINGS_W),
            Dialog::Room { rename: None, .. } => (tr("Yangi xona"), 440.0),
            Dialog::Room { .. } => (tr("Xona nomini o'zgartirish"), 440.0),
            Dialog::Activity => (tr("Faollik"), 440.0),
            Dialog::Jobs => (tr("Jarayonlar"), 440.0),
            Dialog::Cast => (tr("Simsiz displeylar"), 440.0),
            Dialog::Freeze { .. } => (tr("Muzlatish"), 520.0),
            Dialog::Rename { .. } => (tr("Nomi va ochish kodi"), 560.0),
            Dialog::Updates { .. } => (tr("Yangilanishlar"), 600.0),
            Dialog::Machine { .. } => (tr("Kompyuter holati"), 600.0),
            Dialog::Lesson(_) => (tr("Dars"), 600.0),
            Dialog::FreePcs { .. } => (tr("Yangi kompyuterlar"), 600.0),
        };
        // Every drawer has the same width, wide enough for its widest content (four tabs),
        // so the frame never grows past the header and ✕ always sits on the right edge.
        let width = if drawer { DRAWER_W } else { width };

        let count_label: Option<String> = if let Dialog::Settings(t) = dialog {
            // "SOZLAMALAR | ASOSIY": the page's name sits in the title, not in the page.
            Some(t.label().to_uppercase())
        } else if matches!(
            dialog,
            Dialog::Freeze { .. }
                | Dialog::Room { .. }
                | Dialog::Activity
                | Dialog::Jobs
                | Dialog::Cast
                | Dialog::Rename { .. }
                | Dialog::Message { .. }
                | Dialog::Machine { .. }
                | Dialog::FreePcs { .. }
        ) {
            None
        } else {
            let shown = if matches!(dialog, Dialog::Power(PowerChoice::Wake)) {
                offline
            } else {
                n
            };
            Some(tf!("{n} ta kompyuterga", n = shown).to_uppercase())
        };
        let header_icon = match dialog {
            Dialog::Message { .. } => icons::MESSAGE_SQUARE_TEXT,
            Dialog::Launch { .. } => icons::ROCKET,
            Dialog::File(_) => icons::FILE_UP,
            Dialog::Net { .. } => icons::SHIELD_BAN,
            Dialog::Power(_) => icons::POWER,
            Dialog::Settings(_) => icons::SETTINGS,
            Dialog::Room { .. } => icons::LAYOUT_GRID,
            Dialog::Activity => icons::BELL,
            Dialog::Jobs => icons::REFRESH_CW,
            Dialog::Cast => icons::CAST,
            Dialog::Freeze { .. } => icons::SNOWFLAKE,
            Dialog::Rename { .. } => icons::SETTINGS,
            Dialog::Updates { .. } => icons::DOWNLOAD,
            Dialog::Machine { .. } => icons::GAUGE,
            Dialog::Lesson(_) => icons::GRADUATION_CAP,
            Dialog::FreePcs { .. } => icons::SEARCH,
        };
        // Drawers slide in from the right; modals fade in at the centre.
        // Drawers hang flush on the right edge of the window, full height; modals drop
        // from the top edge right under the navbar and tabs. Nothing floats free.
        let chrome_h = super::navbar::NAVBAR_H + super::navbar::TOOLBAR_H;
        let status_h = super::navbar::STATUS_H;
        let area = if drawer {
            let x = screen.right() - width + (1.0 - ease) * (width + 24.0);
            egui::Area::new(egui::Id::new("drawer"))
                .order(egui::Order::Foreground)
                // Allowed past the screen edge: that's where the slide starts.
                .constrain(false)
                .fixed_pos(pos2(x, screen.top()))
        } else {
            egui::Area::new(egui::Id::new("modal"))
                .order(egui::Order::Foreground)
                .anchor(Align2::CENTER_TOP, [0.0, chrome_h - (1.0 - ease) * 24.0])
        };

        let mut confirm = false;
        let mut cancel = false;
        let mut clear = false;
        let mut clear_help: Option<u64> = None;
        area.show(ctx, |ui| {
            // Opaque while sliding: the movement itself is the animation.
            ui.set_opacity(if drawer { ease.max(0.85) } else { ease });
            if !live {
                ui.disable();
            }
            let frame = Frame::none()
                .fill(p.card)
                .stroke(Stroke::new(1.0_f32, p.line))
                .rounding(Rounding::ZERO)
                .shadow(egui::epaint::Shadow {
                    offset: vec2(0.0, 16.0),
                    blur: 48.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(if p.dark { 120 } else { 40 }),
                });
            // A fixed rectangle: content can't widen it, so ✕ is always on the right edge and
            // switching tabs never changes the drawer's size.
            {
                // Drawers: full height. Modals: as tall as their content was last frame.
                let modal_h = egui::Id::new("modal-height");
                let h = if drawer {
                    screen.height()
                } else {
                    ctx.data(|d| d.get_temp::<f32>(modal_h)).unwrap_or(260.0)
                };
                let rect = Rect::from_min_size(ui.max_rect().min, vec2(width, h));
                // The shadow's own shape is soft-cornered (a square one leaves diagonal streaks
                // at its corners); the window above it stays square.
                ui.painter()
                    .add(frame.shadow.as_shape(rect, Rounding::same(14.0)));
                ui.painter()
                    .rect(rect, Rounding::ZERO, p.card, Stroke::new(1.0_f32, p.line));
                // Clicks on empty parts of the drawer stay in the drawer.
                ui.allocate_rect(rect, Sense::click());
                let mut inner = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(Layout::top_down(Align::Min)),
                );
                inner.set_clip_rect(rect.intersect(ui.clip_rect()));
                let ui = &mut inner;
                ui.set_width(width);
                ui.set_max_width(width);
                // Header: one title, fixed height, close cell flush right and flush with the
                // bottom line (like the navbar). No item spacing here, so nothing leaves a gap.
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let header = ui.allocate_ui_with_layout(
                    vec2(width, HEADER_H),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(PAD);
                        ui.label(RichText::new(header_icon).size(17.0).color(p.accent_ink));
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(title.to_uppercase())
                                .family(ui_kit::mono_bold())
                                .size(13.5)
                                .color(p.strong),
                        );
                        // How many computers it acts on, right after the title.
                        if let Some(c) = &count_label {
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(format!("·  {c}"))
                                    .family(ui_kit::mono())
                                    .size(11.5)
                                    .color(p.muted),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui_kit::icon_cell(ui, icons::X, HEADER_H, false)
                                .on_hover_text(tr("Yopish (Esc)"))
                                .clicked()
                            {
                                cancel = true;
                            }
                            ui_kit::rule(ui, HEADER_H);
                        });
                    },
                );
                let hr = header.response.rect;
                ui.painter().hline(
                    hr.x_range(),
                    hr.bottom() - 0.5,
                    Stroke::new(1.0_f32, p.line),
                );
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);

                // Body
                let has_footer = !matches!(
                    dialog,
                    Dialog::Activity
                        | Dialog::Jobs
                        | Dialog::Cast
                        | Dialog::Message { .. }
                        | Dialog::Settings(_)
                        | Dialog::Freeze { .. }
                        | Dialog::Updates { .. }
                        | Dialog::Machine { .. }
                        | Dialog::Lesson(_)
                        | Dialog::FreePcs { .. }
                        | Dialog::Launch { terminal: true, .. }
                );
                let body_max = if drawer {
                    // Full window height: the drawer hangs on the right edge, top to bottom.
                    screen.height() - HEADER_H - 2.0 - if has_footer { FOOTER_H } else { 0.0 }
                } else {
                    (screen.height()
                        - chrome_h
                        - status_h
                        - HEADER_H
                        - 24.0
                        - if has_footer { FOOTER_H } else { 0.0 })
                    .max(160.0)
                };
                let body = |ui: &mut egui::Ui,
                            dialog: &mut Dialog,
                            confirm: &mut bool,
                            clear_help: &mut Option<u64>| {
                    // The same space on the left and the right: the width actually left inside
                    // (the scroll bar's strip is not taken from the right margin).
                    Frame::none()
                        .inner_margin(Margin::same(PAD))
                        .show(ui, |ui| {
                            let w = ui.available_width().min(width - 2.0 * PAD - 8.0);
                            ui.set_width(w);
                            dialog_body(
                                ui,
                                p,
                                dialog,
                                confirm,
                                clear_help,
                                &FormCtx {
                                    latest: &latest,
                                    offline,
                                    offline_with_mac,
                                    hub: &hub,
                                    all,
                                    targets: &targets,
                                    policies: &policies,
                                },
                            );
                        });
                };
                if let Dialog::Settings(tab) = dialog {
                    // Edits go straight into the live config; the app reacts after the frame.
                    let mut c = cfg.write().unwrap();
                    let before = c.clone();
                    settings_page(
                        ui,
                        p,
                        tab,
                        &mut c,
                        &scx,
                        &mut settings_out,
                        screen.height() - HEADER_H - 2.0,
                    );
                    if *c != before {
                        settings_before = Some(before);
                    }
                } else if let Dialog::Message { text, send } = dialog {
                    // The chat lays itself out: messages scroll, the composer stays at the bottom.
                    let size = vec2(width, body_max);
                    ui.allocate_ui(size, |ui| {
                        ui.set_min_size(size);
                        chat_form(
                            ui,
                            p,
                            text,
                            send,
                            &FormCtx {
                                latest: &latest,
                                offline,
                                offline_with_mac,
                                hub: &hub,
                                all,
                                targets: &targets,
                                policies: &policies,
                            },
                        );
                    });
                } else if drawer {
                    // Rows that scroll away are cut a little under the header, not on its line.
                    let gap = if matches!(dialog, Dialog::Activity) {
                        8.0
                    } else {
                        0.0
                    };
                    ui.add_space(gap);
                    let mut area = egui::ScrollArea::vertical()
                        .min_scrolled_height(body_max - gap)
                        .max_height(body_max - gap);
                    // Dev aid: VIMORA_SCROLL=<points> starts scrolled (screenshots).
                    if let Some(off) = std::env::var("VIMORA_SCROLL")
                        .ok()
                        .and_then(|v| v.parse::<f32>().ok())
                    {
                        area = area.vertical_scroll_offset(off);
                    }
                    area.auto_shrink([false, false]).show(ui, |ui| {
                        body(ui, dialog, &mut confirm, &mut clear_help);
                    });
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(body_max)
                        .show(ui, |ui| body(ui, dialog, &mut confirm, &mut clear_help));
                }

                // Footer
                if has_footer {
                    let top = ui.cursor().top();
                    let footer_rect = Rect::from_min_max(
                        pos2(ui.min_rect().left(), top),
                        pos2(ui.min_rect().right(), top + FOOTER_H),
                    );
                    ui.painter().rect_filled(footer_rect, Rounding::ZERO, p.bg);
                    ui.painter()
                        .hline(footer_rect.x_range(), top, Stroke::new(1.0_f32, p.line));
                    ui.allocate_rect(footer_rect, Sense::hover());
                    let mut fui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(footer_rect.shrink(PAD))
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    fui.spacing_mut().item_spacing.x = 8.0;
                    let (pi, pl) = match dialog {
                        Dialog::Message { .. } | Dialog::File(_) => (icons::SEND, tr("Yuborish")),
                        Dialog::Launch { web: true, .. } => (icons::GLOBE, tr("Ochish")),
                        Dialog::Launch { .. } => (icons::PLAY, tr("Ishga tushirish")),
                        Dialog::Net { .. } => (icons::SHIELD_CHECK, tr("Qo'llash")),
                        Dialog::Power(_) => (icons::POWER, tr("Tasdiqlash")),
                        _ => (icons::CHECK, tr("Saqlash")),
                    };
                    let kind = if matches!(dialog, Dialog::Power(_)) {
                        Kind::Danger
                    } else {
                        Kind::Primary
                    };
                    // Every button the same width: one fills the footer, two share it, three
                    // share it in thirds.
                    let with_clear = matches!(dialog, Dialog::Net { .. });
                    let n = if with_clear { 3.0 } else { 2.0 };
                    let bw = ((footer_rect.width() - 2.0 * PAD - 8.0 * (n - 1.0)) / n).floor();
                    if with_clear
                        && ui_kit::button_w(
                            &mut fui,
                            Some(icons::TRASH_2),
                            tr("Tozalash"),
                            Kind::Outline,
                            bw,
                        )
                        .on_hover_text(tr("Barcha cheklovlarni olib tashlash"))
                        .clicked()
                    {
                        clear = true;
                    }
                    if ui_kit::button_w(
                        &mut fui,
                        Some(icons::X),
                        tr("Bekor qilish"),
                        Kind::Cancel,
                        bw,
                    )
                    .clicked()
                    {
                        cancel = true;
                    }
                    if ui_kit::button_w(&mut fui, Some(pi), pl, kind, bw).clicked() {
                        confirm = true;
                    }
                }
                if !drawer {
                    let used = ui.min_rect().height();
                    ctx.data_mut(|d| d.insert_temp(modal_h, used));
                }
            };
        });

        if let Some(before) = settings_before {
            self.settings_applied(ctx, before);
        }
        self.settings_actions(ctx, settings_out);
        if let Some(Dialog::Launch {
            bookmarks, recent, ..
        }) = &self.dialog
        {
            let mut c = self.cfg.write().unwrap();
            if c.bookmarks != *bookmarks || c.recent_urls != *recent {
                c.bookmarks = bookmarks.clone();
                c.recent_urls = recent.clone();
                crate::config::save(&c);
            }
        }
        // Internet drawer: "import from a text file" opens a file dialog on its own thread.
        if let Some(Dialog::Net { import, .. }) = &mut self.dialog {
            if std::mem::take(import) && self.file_job.is_none() {
                self.file_job = Some(spawn_file_job(|| {
                    // Dev aid: VIMORA_IMPORT_FILE=<path> skips the file dialog (tests).
                    let picked = match std::env::var_os("VIMORA_IMPORT_FILE") {
                        Some(p) => std::path::PathBuf::from(p),
                        None => rfd::FileDialog::new()
                            .add_filter("Text", &["txt", "csv", "list"])
                            .pick_file()?,
                    };
                    let text = std::fs::read(&picked).ok()?;
                    // Refuse huge files; tolerate any encoding.
                    if text.len() > 2 * 1024 * 1024 {
                        return None;
                    }
                    let name = picked
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Some(FileResult::NetImport(
                        name,
                        String::from_utf8_lossy(&text).into_owned(),
                    ))
                }));
            }
        }
        self.file_results(ctx);
        let attach = ctx
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::new("chat-attach")))
            .unwrap_or(false);
        if attach
            && self.file_job.is_none()
            && !targets.is_empty()
            && matches!(self.dialog, Some(Dialog::Message { .. }))
        {
            let ids = targets.clone();
            let who = recipients_label(all, &ids);
            self.file_job = Some(spawn_file_job(move || {
                let path = rfd::FileDialog::new().pick_file()?;
                let file = vimora_core::fsutil::read_chat_file(&path)
                    .map(|(name, data)| (path, name, data))
                    .map_err(|e| e.to_string());
                Some(FileResult::ChatFile {
                    targets: ids,
                    who,
                    file,
                })
            }));
        }
        if let Some(Dialog::Message { text, send }) = &mut self.dialog {
            self.hub.lock().unwrap().unread = 0;
            if std::mem::take(send) && !text.trim().is_empty() && !targets.is_empty() {
                let body = std::mem::take(text).trim().to_string();
                let who = recipients_label(all, &targets);
                self.send(
                    &targets,
                    Command::Message {
                        title: tr("O'qituvchidan xabar").into(),
                        text: body.clone(),
                    },
                    "",
                );
                let mut h = self.hub.lock().unwrap();
                h.chat_members.extend(targets.iter().copied());
                h.chat_out(who, body, targets.clone());
            }
        }
        self.terminal_run(all, &targets);
        self.shadow_requests(&targets);
        self.machine_requests(ctx);
        self.lesson_requests(&targets);
        self.free_requests(ctx);
        if let Some(Dialog::Updates { request, .. }) = &mut self.dialog {
            if let Some(r) = request.take() {
                self.update_request(r);
            }
        }
        if !live {
            ctx.request_repaint();
            return;
        }
        if self.confirm.is_none() && (backdrop_clicked || ctx.input(|i| i.key_pressed(Key::Escape)))
        {
            cancel = true;
        }
        if let Some(id) = clear_help {
            self.apply(Action::ClearHelp(id), all);
        }
        if cancel {
            self.close_dialog();
        } else if confirm && matches!(self.dialog, Some(Dialog::Power(PowerChoice::Wake))) {
            self.wake(&wake_keys);
            self.close_dialog();
        } else if confirm || clear {
            let d = self.dialog.take().unwrap();
            self.closing = Some(d.clone());
            self.run_dialog(d, &targets, clear);
        }
    }

    /// Does the computer's Vimora know commands added in `min`? If not, the teacher is told to
    /// update it first (instead of the computer answering with a decoding error).
    pub(super) fn new_enough(&self, id: u64, min: &str) -> bool {
        let mut h = self.hub.lock().unwrap();
        let Some(s) = h.students.get(&id) else {
            return false;
        };
        if !s.version.is_empty() && !vimora_update::is_newer(min, &s.version) {
            return true;
        }
        let label = s.info.label().to_string();
        h.toast(
            false,
            tf!(
                "{name}: VIMORA eski versiyada — avval uni yangilang",
                name = label
            ),
        );
        false
    }

    /// What the Updates drawer asked for.
    fn update_request(&mut self, r: UpdateRequest) {
        match r {
            UpdateRequest::Auto { id, kind, on } => {
                let Some(key) = self
                    .hub
                    .lock()
                    .unwrap()
                    .students
                    .get(&id)
                    .map(|s| s.info.key())
                else {
                    return;
                };
                let policy = {
                    let mut c = self.cfg.write().unwrap();
                    let mut policy = c.policy_of(&key);
                    match kind {
                        UpdateTab::Apps => policy.apps_auto = on,
                        UpdateTab::System => {
                            policy.os = if on {
                                OsUpdateMode::Auto
                            } else {
                                OsUpdateMode::Manual
                            }
                        }
                        UpdateTab::Vimora => policy.vimora = on,
                    }
                    c.update_policies.insert(key, policy);
                    config::save(&c);
                    policy
                };
                self.send_priv(&[id], PrivCommand::SetUpdatePolicy(policy), "");
            }
            UpdateRequest::InstallIds { id, ids } => {
                if self.new_enough(id, "0.3.31") {
                    self.send_priv(
                        &[id],
                        PrivCommand::InstallUpdateIds(ids),
                        tr("Yangilanishlarni o'rnatish"),
                    )
                }
            }
            UpdateRequest::UpgradeApps { id, ids } => {
                if self.new_enough(id, "0.3.31") {
                    self.send_priv(
                        &[id],
                        PrivCommand::UpgradeApps(ids),
                        tr("Dasturlarni yangilash"),
                    )
                }
            }
            UpdateRequest::AppAuto { id, app, on } => {
                self.send_priv(
                    &[id],
                    PrivCommand::SetAppUpdates(vec![(app, on)]),
                    tr("Dastur yangilanishi"),
                );
                // The list shows the new state.
                self.send_priv(&[id], PrivCommand::ListApps, "");
            }
            UpdateRequest::Vimora(ids) => {
                // Remembered per computer: the drawer follows it to "o'rnatildi" or an error.
                {
                    let mut h = self.hub.lock().unwrap();
                    let keys: Vec<String> = ids
                        .iter()
                        .filter_map(|id| h.students.get(id).map(|s| s.info.key()))
                        .collect();
                    for k in keys {
                        h.vimora_jobs.insert(
                            k,
                            crate::net::VimoraJob {
                                at: std::time::Instant::now(),
                                failed: None,
                            },
                        );
                    }
                }
                self.send_priv(&ids, PrivCommand::UpdateVimora, tr("VIMORA yangilanishi"));
                // Not done in a minute and a half (no internet there, or it failed): the file
                // goes over the classroom network.
                crate::lanupdate::push_after(
                    self.hub.clone(),
                    ids.clone(),
                    std::time::Duration::from_secs(90),
                );
            }
            UpdateRequest::Check(ids) => self.send_priv(
                &ids,
                PrivCommand::CheckUpdates,
                tr("Yangilanishlarni tekshirish"),
            ),
            UpdateRequest::ListApps(ids) => self.send_priv(&ids, PrivCommand::ListApps, ""),
            UpdateRequest::Restart(id) => self.ask_restart(vec![id]),
        }
    }

    /// "Are you sure?" — a small window in the middle, above everything. Enter = yes,
    /// Esc / a click outside = no.
    pub(super) fn confirm_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(c) = self.confirm.clone() else {
            return;
        };
        let screen = ctx.screen_rect();
        let mut answer: Option<bool> = None;
        egui::Area::new(egui::Id::new("confirm-dim"))
            // Above everything, popups and menus included.
            .order(egui::Order::Debug)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(r, Rounding::ZERO, Color32::from_black_alpha(150));
                if resp.clicked() {
                    answer = Some(false);
                }
            });
        let w = 420.0_f32.min(screen.width() - 32.0);
        egui::Area::new(egui::Id::new("confirm"))
            // Above everything, popups and menus included.
            .order(egui::Order::Debug)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.line_strong))
                    .show(ui, |ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        // Header: icon, title, close; the same as every window.
                        let (hr, _) = ui.allocate_exact_size(vec2(w, HEADER_H), Sense::hover());
                        ui.painter().hline(
                            hr.x_range(),
                            hr.bottom() - 0.5,
                            Stroke::new(1.0_f32, p.line),
                        );
                        let mut head = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(hr)
                                .layout(Layout::left_to_right(Align::Center)),
                        );
                        head.add_space(PAD);
                        head.label(
                            RichText::new(icons::TRIANGLE_ALERT)
                                .size(17.0)
                                .color(p.danger),
                        );
                        head.add_space(10.0);
                        head.label(
                            RichText::new(c.title.to_uppercase())
                                .family(ui_kit::mono_bold())
                                .size(13.5)
                                .color(p.strong),
                        );
                        head.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui_kit::icon_cell(ui, icons::X, HEADER_H, false).clicked() {
                                answer = Some(false);
                            }
                        });
                        // Content.
                        Frame::none()
                            .inner_margin(Margin::same(PAD))
                            .show(ui, |ui| {
                                ui.set_width(w - 2.0 * PAD);
                                ui.label(RichText::new(&c.text).size(13.5).color(p.text));
                            });
                        // Footer: two buttons of the same width.
                        let (fr, _) = ui.allocate_exact_size(vec2(w, FOOTER_H), Sense::hover());
                        ui.painter().rect_filled(fr, Rounding::ZERO, p.bg);
                        ui.painter()
                            .hline(fr.x_range(), fr.top(), Stroke::new(1.0_f32, p.line));
                        let mut foot = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(fr.shrink(PAD))
                                .layout(Layout::left_to_right(Align::Center)),
                        );
                        foot.spacing_mut().item_spacing.x = 8.0;
                        let bw = ((w - 2.0 * PAD - 8.0) / 2.0).floor();
                        if ui_kit::button_w(&mut foot, Some(icons::X), &c.no, Kind::Cancel, bw)
                            .clicked()
                        {
                            answer = Some(false);
                        }
                        if ui_kit::button_w(&mut foot, Some(icons::CHECK), &c.yes, Kind::Danger, bw)
                            .clicked()
                        {
                            answer = Some(true);
                        }
                    });
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) {
            answer = Some(true);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            answer = Some(false);
        }
        match answer {
            Some(true) => {
                self.confirm = None;
                self.confirmed(c.action);
            }
            Some(false) => self.confirm = None,
            None => {}
        }
    }

    /// Takes what a finished file dialog returned (import, backup save / restore).
    fn file_results(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.file_job else { return };
        let res = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(200));
                return;
            }
            Err(_) => {
                self.file_job = None; // cancelled
                return;
            }
        };
        self.file_job = None;
        match res {
            FileResult::ChatFile { targets, who, file } => {
                let mut h = self.hub.lock().unwrap();
                match file {
                    Ok((path, name, data)) => {
                        let n = h.send(
                            &targets,
                            &TeacherMsg::Command(Command::ChatFile {
                                name: name.clone(),
                                data,
                            }),
                        );
                        if n > 0 {
                            h.chat_members.extend(targets.iter().copied());
                            h.chat_out(who, tf!("Fayl: {name}", name = name), targets);
                            if let Some(m) = h.chat.back_mut() {
                                m.attachment = Some(path);
                            }
                        } else {
                            h.toast(false, tr("O'qituvchi bilan aloqa yo'q"));
                        }
                    }
                    Err(e) => h.toast(false, tf!("Faylni yuborib bo'lmadi: {e}", e = e)),
                }
            }
            FileResult::NetImport(name, text) => {
                if let Some(Dialog::Net {
                    tab,
                    site_cats,
                    app_cats,
                    word_cats,
                    open_cat,
                    ..
                }) = &mut self.dialog
                {
                    // Sites, programs and words: the file becomes a category of its own
                    // (fully on).
                    let cats = match tab {
                        NetTab::Keywords => word_cats,
                        NetTab::Apps => app_cats,
                        _ => site_cats,
                    };
                    let msg = match crate::blockcat::import(cats, &name, &text) {
                        Some(c) => {
                            let n = c.items.len();
                            *open_cat = Some(c.id.clone());
                            // At the top, open: it is seen at once.
                            cats.insert(0, c);
                            tf!("\"{name}\" toifasi qo'shildi: {n} ta", name = name, n = n)
                        }
                        None => tr("Faylda yaroqli qator topilmadi.").to_string(),
                    };
                    self.hub.lock().unwrap().toast(true, msg);
                }
            }
            FileResult::LessonImported(result) => match result {
                Ok(definition) => {
                    if let Some(Dialog::Lesson(l)) = &mut self.dialog {
                        l.pending_import = Some(definition);
                    }
                }
                Err(error) => self
                    .hub
                    .lock()
                    .unwrap()
                    .toast(false, format!("{}: {error}", tr("Topshiriq import xatosi"))),
            },
            FileResult::LessonExported(result) => match result {
                Ok(()) => self
                    .hub
                    .lock()
                    .unwrap()
                    .toast(true, tr("Topshiriq saqlandi")),
                Err(error) => self.hub.lock().unwrap().toast(
                    false,
                    format!("{}: {error}", tr("Topshiriq eksport xatosi")),
                ),
            },
            FileResult::LessonPath(path) => {
                if let Some(Dialog::Lesson(l)) = &mut self.dialog {
                    l.path = path;
                }
            }
            FileResult::BackupSaved(Ok(path)) => {
                self.hub
                    .lock()
                    .unwrap()
                    .toast(true, tf!("Zaxira saqlandi: {path}", path = path));
            }
            FileResult::BackupSaved(Err(_)) => {
                self.hub
                    .lock()
                    .unwrap()
                    .toast(false, tr("Zaxirani saqlab bo'lmadi."));
            }
            FileResult::BackupLoaded(text) => {
                let parsed = text
                    .ok()
                    .and_then(|t| serde_json::from_str::<TeacherConfig>(&t).ok());
                match parsed {
                    Some(mut new) => {
                        new.normalize_language();
                        let before = {
                            let mut c = self.cfg.write().unwrap();
                            let before = c.clone();
                            *c = new;
                            config::save(&c);
                            before
                        };
                        self.settings_applied(ctx, before);
                        self.hub
                            .lock()
                            .unwrap()
                            .toast(true, tr("Sozlamalar zaxiradan tiklandi."));
                    }
                    None => self
                        .hub
                        .lock()
                        .unwrap()
                        .toast(false, tr("Bu VIMORA zaxira fayli emas.")),
                }
            }
        }
    }

    /// Wake-on-LAN for the given (offline) computers.
    pub(super) fn wake(&mut self, keys: &[String]) {
        let macs: Vec<[u8; 6]> = {
            let c = self.cfg.read().unwrap();
            keys.iter().filter_map(|k| wake_mac(&c, k)).collect()
        };
        let mut h = self.hub.lock().unwrap();
        if macs.is_empty() {
            h.toast(
                false,
                tr("Yoqish uchun manzil yo'q: kompyuter yangi agent bilan bir marta ulangan bo'lishi kerak."),
            );
            return;
        }
        let sent = macs
            .iter()
            .filter(|m| crate::net::wake_on_lan(**m).is_ok())
            .count();
        h.log(
            crate::net::Level::Info,
            tf!("Yoqish signali → {n} ta kompyuter", n = sent),
        );
        h.toast(
            sent > 0,
            if sent == 0 {
                tr("Yoqish signalini yuborib bo'lmadi (tarmoq?).").to_string()
            } else if sent < keys.len() {
                tf!(
                    "{n} ta kompyuterga yoqish signali yuborildi, {m} tasining manzili noma'lum.",
                    n = sent,
                    m = keys.len() - sent
                )
            } else {
                tf!("{n} ta kompyuterga yoqish signali yuborildi.", n = sent)
            },
        );
    }

    /// Inline actions of the Shadow drawer: they run at once and the drawer stays open.
    /// "Bo'sh kompyuterlar": tells the chosen free computers to join this teacher.
    fn free_requests(&mut self, ctx: &egui::Context) {
        let Some(Dialog::FreePcs {
            add,
            started,
            sent,
            rescan,
        }) = &mut self.dialog
        else {
            return;
        };
        let port = self.cfg.read().unwrap().port;
        if std::mem::take(rescan) {
            *started = std::time::Instant::now();
            *sent = None;
        }
        // Scan again every few seconds while the drawer is open: computers switched on later
        // show up too.
        if sent.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(3)) {
            *sent = Some(std::time::Instant::now());
            std::thread::spawn(move || crate::net::scan(port));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        let keys = std::mem::take(add);
        if keys.is_empty() {
            return;
        }
        let mut h = self.hub.lock().unwrap();
        for key in keys {
            // The computer stays in the list as "joining" until it connects (or a while passes).
            if let Some((info, ip, _, _)) = h.free.get(&key).cloned() {
                h.claiming.insert(key.clone(), Instant::now());
                crate::net::claim_retry(h.rt.clone(), self.hub.clone(), ip, key.clone(), port);
                h.unpaired.remove(&key);
                // Removed here before: welcome back.
                self.cfg.write().unwrap().removed.remove(&key);
                h.log(
                    Level::Ok,
                    tf!("{name} qo'shilmoqda", name = info.label().to_string()),
                );
            }
        }
        h.repaint();
    }

    /// "Kompyuter holati": ask for a fresh report every few seconds while it is open, and
    /// confirm "end task".
    fn machine_requests(&mut self, ctx: &egui::Context) {
        let Some(Dialog::Machine { id, request, .. }) = &mut self.dialog else {
            return;
        };
        let id = *id;
        match request.take() {
            Some(MachineRequest::RefreshSecurity) => {
                self.send(&[id], Command::GetSecurityInfo, "");
            }
            Some(MachineRequest::Service(name, start)) => {
                let text = if start {
                    tf!("\"{name}\" xizmati ishga tushiriladi.", name = name.clone())
                } else {
                    tf!(
                        "\"{name}\" xizmati to'xtatiladi. Unga bog'liq dasturlar ishlamay qolishi mumkin.",
                        name = name.clone()
                    )
                };
                self.ask(
                    tr("Xizmat o'zgartirilsinmi?"),
                    text,
                    if start {
                        tr("Ishga tushirish")
                    } else {
                        tr("To'xtatish")
                    },
                    ConfirmAction::ServiceControl { id, name, start },
                );
                return;
            }
            Some(MachineRequest::Uac(on)) => {
                self.ask(
                    if on {
                        tr("UAC yoqilsinmi?")
                    } else {
                        tr("UAC o'chirilsinmi?")
                    },
                    if on {
                        tr("Administrator so'rovi yana chiqadi. Kompyuter qayta yuklangach kuchga kiradi.")
                            .to_string()
                    } else {
                        tr("Administrator so'rovi chiqmaydi. Kompyuter qayta yuklangach kuchga kiradi.")
                            .to_string()
                    },
                    if on { tr("Yoqish") } else { tr("O'chirish") },
                    ConfirmAction::SetUac { id, on },
                );
                return;
            }
            Some(MachineRequest::RefreshApps) => {
                self.send_priv(&[id], PrivCommand::ListApps, "");
            }
            Some(MachineRequest::Uninstall(app, name)) => {
                self.ask(
                    tr("Dastur o'chirilsinmi?"),
                    tf!("\"{name}\" shu kompyuterdan o'chiriladi.", name = name),
                    tr("O'chirish"),
                    ConfirmAction::UninstallApp { id, app },
                );
                return;
            }
            None => {}
        }
        let Some(Dialog::Machine { kill, .. }) = &mut self.dialog else {
            return;
        };
        if let Some((pid, name)) = kill.take() {
            self.ask(
                tr("Jarayon yopilsinmi?"),
                tf!(
                    "\"{name}\" (PID {pid}) yopiladi. Saqlanmagan ish yo'qolishi mumkin.",
                    name = name.clone(),
                    pid = pid
                ),
                tr("Yopish"),
                ConfirmAction::KillProcess { id, pid, name },
            );
        }
        let poll = egui::Id::new("machine-poll");
        let now = ctx.input(|i| i.time);
        let last: f64 = ctx.data(|d| d.get_temp(poll)).unwrap_or(-100.0);
        if now - last >= POLL.as_secs_f64() {
            ctx.data_mut(|d| d.insert_temp(poll, now));
            let mut h = self.hub.lock().unwrap();
            let sent = h.send(&[id], &TeacherMsg::Command(Command::GetSystemInfo));
            if sent == 0 {
                // Demo computers have no agent: keep their made-up report fresh.
                if let Some((_, t)) = h.students.get_mut(&id).and_then(|s| s.sysinfo.as_mut()) {
                    *t = Instant::now();
                }
            }
        }
        ctx.request_repaint_after(POLL);
    }

    fn shadow_requests(&mut self, targets: &[u64]) {
        let Some(Dialog::Freeze {
            tab,
            folders,
            request,
            picked,
            password,
            ..
        }) = &mut self.dialog
        else {
            return;
        };
        let engine: u8 = if *tab == ShadowTab::Uwf { 2 } else { 1 };
        let Some(r) = request.take() else {
            return;
        };
        let pw = password.clone();
        let folders = folders.clone();
        picked.clear();
        // "Hozirgi o'zgarishlarni commit qilish": the listed files and folders, now.
        let paths: Vec<String> = folders
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        self.cfg.write().unwrap().shadow_password = pw.clone();
        self.send_priv(targets, PrivCommand::SetShadowPassword(pw), "");
        match r {
            ShadowRequest::Set { id, on } => {
                let (action, what) = if on {
                    (FreezeAction::Freeze, tr("Muzlatishni yoqish"))
                } else {
                    (FreezeAction::Thaw, tr("Muzlatishni o'chirish"))
                };
                // Switching on picks the filter of the tab (Windows; Ubuntu ignores it).
                if on {
                    self.send_priv(&[id], PrivCommand::SetShieldEngine(engine), "");
                }
                self.send_priv(
                    &[id],
                    PrivCommand::Freeze {
                        action,
                        restart: false,
                    },
                    what,
                );
                // It takes effect after a restart: now, or the next time.
                self.ask_restart(vec![id]);
            }
            ShadowRequest::Commit => {
                self.send_priv(targets, PrivCommand::CommitPaths(paths), tr("Commit"));
            }
            ShadowRequest::SaveFolders => {
                // One list: kept from now on (exclusions / periodic commits on the PC) and
                // committed right away.
                self.cfg.write().unwrap().persistent_folders = folders.clone();
                let list: Vec<String> = folders
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
                self.send_priv(
                    targets,
                    PrivCommand::SetPersistentFolders(list.clone()),
                    tr("Saqlanadigan papkalar"),
                );
                if !list.is_empty() {
                    self.send_priv(targets, PrivCommand::CommitPaths(list), "");
                }
            }
        }
    }

    /// The "Terminal" tab's run button: the command goes to the chosen computers whose system
    /// has that shell (PowerShell and CMD: Windows; Bash: Ubuntu). The window stays open and the
    /// answers show in it.
    fn terminal_run(&mut self, all: &[View], targets: &[u64]) {
        let Some(Dialog::Launch {
            terminal: true,
            shell,
            code,
            run,
            ..
        }) = &mut self.dialog
        else {
            return;
        };
        if !std::mem::take(run) || code.trim().is_empty() {
            return;
        }
        let (shell, code) = (*shell, code.trim().to_string());
        let is_win = |id: &u64| {
            all.iter()
                .find(|v| v.id == *id)
                .is_some_and(|v| v.os.to_lowercase().contains("windows"))
        };
        let ids: Vec<u64> = targets
            .iter()
            .copied()
            .filter(|id| is_win(id) == (shell != 2))
            .collect();
        self.send_terminal(&ids, shell, &code);
    }

    pub(super) fn send_terminal(&mut self, ids: &[u64], shell: u8, code: &str) {
        let script = if shell == 1 {
            // Through PowerShell (the one way the student runs things) into cmd.exe.
            format!("cmd.exe /d /c '{}'", code.replace('\'', "''"))
        } else {
            code.to_string()
        };
        {
            let mut h = self.hub.lock().unwrap();
            for id in ids {
                if let Some(s) = h.students.get_mut(id) {
                    s.last_result = None;
                }
            }
        }
        self.send_priv(
            ids,
            PrivCommand::RunScript(script),
            &tf!(
                "Buyruq: {code}",
                code = code.chars().take(80).collect::<String>()
            ),
        );
    }

    pub(super) fn run_dialog(&mut self, d: Dialog, t: &[u64], clear: bool) {
        match d {
            Dialog::Message { text, .. } => {
                if !text.trim().is_empty() {
                    self.send(
                        t,
                        Command::Message {
                            title: tr("O'qituvchidan xabar").into(),
                            text,
                        },
                        tr("Xabar"),
                    );
                }
            }
            Dialog::Launch { web: true, url, .. } => {
                let Some(url) = normalize_url(&url) else {
                    return;
                };
                {
                    let mut c = self.cfg.write().unwrap();
                    c.recent_urls.retain(|u| *u != url);
                    c.recent_urls.insert(0, url.clone());
                    c.recent_urls.truncate(8);
                    crate::config::save(&c);
                }
                self.send(t, Command::OpenUrl(url), tr("Sayt ochish"))
            }
            Dialog::Launch { program, args, .. } => {
                let args = args.split_whitespace().map(String::from).collect();
                self.send(
                    t,
                    Command::Run {
                        program: program.trim().into(),
                        args,
                    },
                    tr("Dastur ishga tushirish"),
                );
            }
            Dialog::File(path) => {
                let path = path.trim().trim_matches('"').to_string();
                match std::fs::read(&path) {
                    Ok(data) if data.len() <= 100 * 1024 * 1024 => {
                        let name = std::path::Path::new(&path)
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        self.send(
                            t,
                            Command::SendFile {
                                name: name.clone(),
                                data,
                            },
                            &tf!("Fayl: {name}", name = name),
                        );
                    }
                    Ok(_) => self
                        .hub
                        .lock()
                        .unwrap()
                        .log(Level::Warn, tr("Fayl 100 MB dan katta")),
                    Err(e) => self
                        .hub
                        .lock()
                        .unwrap()
                        .log(Level::Warn, tf!("Faylni o'qib bo'lmadi: {e}", e = e)),
                }
            }
            Dialog::Net {
                domains,
                keywords,
                apps,
                site_cats,
                app_cats,
                word_cats,
                devices,
                extra,
                safe,
                ..
            } => {
                // One list per kind; the mode says what it means: blocked (0) or the only
                // ones allowed (1).
                let sites = crate::blockcat::effective(&domains, &site_cats);
                let programs = crate::blockcat::effective(&apps, &app_cats);
                let access = if clear {
                    vimora_core::AccessPolicy::default()
                } else {
                    let mut c = self.cfg.write().unwrap();
                    c.web_mode = extra.web_mode;
                    c.app_mode = extra.app_mode;
                    c.blocked_ports = extra.ports.clone();
                    vimora_core::AccessPolicy {
                        internet_off: extra.web_mode == 2,
                        allow_sites: if extra.web_mode == 1 {
                            sites.clone()
                        } else {
                            vec![]
                        },
                        ports: parse_ports(&extra.ports),
                    }
                };
                self.send_priv(t, PrivCommand::SetAccessPolicy(access), "");
                let allow_apps = if !clear && extra.app_mode == 1 {
                    programs.clone()
                } else {
                    vec![]
                };
                self.send(t, Command::SetAppAllowlist(allow_apps), "");
                let devices = if clear { Default::default() } else { devices };
                self.cfg.write().unwrap().device_policy = devices;
                self.send_priv(t, PrivCommand::SetDevicePolicy(devices), "");
                // Programs go to the agent (it closes them), the rest to the service.
                let blocked_programs = if clear || extra.app_mode == 1 {
                    vec![]
                } else {
                    programs
                };
                if !clear {
                    let mut c = self.cfg.write().unwrap();
                    c.app_blocklist = apps.clone();
                    c.app_categories = crate::blockcat::to_config(&app_cats);
                }
                let n_programs = blocked_programs.len();
                self.send(t, Command::SetAppBlocklist(blocked_programs), "");
                let policy = if clear {
                    NetPolicy::default()
                } else {
                    let mut c = self.cfg.write().unwrap();
                    c.web_blocklist = domains.clone();
                    c.keyword_blocklist = keywords.clone();
                    c.site_categories = crate::blockcat::to_config(&site_cats);
                    c.word_categories = crate::blockcat::to_config(&word_cats);
                    c.safe_search = safe;
                    NetPolicy {
                        // In "only allowed" mode the list opens sites; nothing is blocked by it.
                        domains: if extra.web_mode == 0 { sites } else { vec![] },
                        keywords: crate::blockcat::effective(&keywords, &word_cats),
                        safe_search: safe,
                    }
                };
                let what = if clear {
                    tr("Barcha bloklar olib tashlandi").to_string()
                } else {
                    tf!(
                        "Bloklash: {v0} sayt, {v1} kalit so'z, {v3} dastur{v2}",
                        v0 = policy.domains.len(),
                        v1 = policy.keywords.len(),
                        v3 = n_programs,
                        v2 = if safe { ", SafeSearch" } else { "" }
                    )
                };
                self.send_priv(t, PrivCommand::SetNetPolicy(policy), &what);
            }
            Dialog::Power(a) => {
                let (act, what) = match a {
                    PowerChoice::Shutdown => (PowerAction::Shutdown, tr("O'chirish")),
                    PowerChoice::Restart => (PowerAction::Restart, tr("Qayta yuklash")),
                    PowerChoice::Logoff => (PowerAction::Logoff, tr("Seansdan chiqarish")),
                    PowerChoice::Wake => return, // handled before (offline computers)
                };
                self.send_priv(t, PrivCommand::Power(act), what);
            }
            Dialog::Room { name, rename } => {
                self.save_room(name, rename);
                return;
            }
            Dialog::Activity | Dialog::Jobs | Dialog::Cast => return,
            Dialog::Freeze { .. }
            | Dialog::Machine { .. }
            | Dialog::Lesson(_)
            | Dialog::FreePcs { .. } => return,
            Dialog::Rename {
                id,
                key,
                alias,
                system,
                system_name,
                unlock_pin,
            } => {
                let alias = alias.trim().to_string();
                {
                    let mut c = self.cfg.write().unwrap();
                    if let Some(pin) = unlock_pin.filter(config::StudentUnlockPin::valid) {
                        if c.student_unlock_pins.get(&key) != Some(&pin) {
                            c.student_lock_passwords.remove(&key);
                        }
                        c.student_unlock_pins.insert(key.clone(), pin);
                    } else {
                        c.student_unlock_pins.remove(&key);
                    }
                    if alias.is_empty() {
                        c.aliases.remove(&key);
                    } else {
                        c.aliases.insert(key.clone(), alias);
                    }
                }
                self.apply_student_lock_policies();
                let new = system_name.trim().to_string();
                let current = all_hostname(&self.hub, id);
                if system && Some(&new) != current.as_ref() {
                    if !vimora_core::valid_computer_name(&new) {
                        self.hub.lock().unwrap().log(
                            Level::Warn,
                            tf!("Noto'g'ri kompyuter nomi: {new}", new = new),
                        );
                    } else {
                        // Rooms and aliases are keyed by hardware id, so they survive the rename.
                        self.send_priv(
                            &[id],
                            PrivCommand::RenameComputer {
                                name: new,
                                restart: false,
                            },
                            tr("Kompyuter nomi"),
                        );
                        // The new name takes effect after a restart: now, or the next time.
                        self.ask_restart(vec![id]);
                    }
                }
            }
            Dialog::Updates { .. } => {}
            Dialog::Settings(_) => {}
        }
        config::save(&self.cfg.read().unwrap());
    }

    /// Side effects of a live settings change (the config itself is already updated).
    fn settings_applied(&mut self, ctx: &egui::Context, before: TeacherConfig) {
        let mut c = self.cfg.write().unwrap();
        if c.language != before.language {
            vimora_ui::i18n::set_lang(c.language);
            // Untouched lock-screen texts follow the language.
            let (old_t, old_m) = config::default_lock(before.language);
            let (new_t, new_m) = config::default_lock(c.language);
            if c.lock_title == old_t {
                c.lock_title = new_t.into();
            }
            if c.lock_message == old_m {
                c.lock_message = new_m.into();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                vimora_ui::tr("VIMORA — O'qituvchi").into(),
            ));
        }
        c.grid_columns = c.grid_columns.clamp(MIN_COLUMNS, MAX_COLUMNS);
        let stream = (c.thumb_interval_ms != before.thumb_interval_ms).then(|| thumb_stream(&c));
        drop(c);
        if let Some(s) = stream {
            let ids: Vec<u64> = self.hub.lock().unwrap().students.keys().copied().collect();
            self.send(&ids, Command::SetStream(s), "");
        }
        self.settings_dirty = Some(Instant::now());
    }

    fn settings_actions(&mut self, ctx: &egui::Context, out: SettingsOut) {
        if out.report.is_some() {
            self.pending_report = out.report;
        }
        if out.revert || out.cancel {
            *self.cfg.write().unwrap() = config::load();
            self.settings_dirty = None;
            if out.cancel {
                self.dialog = None;
            }
        }
        if out.save_now || out.apply_lock_policies {
            self.apply_student_lock_policies();
            self.settings_dirty = None;
            config::save(&self.cfg.read().unwrap());
            self.saved_at = Some(Instant::now());
        }
        if out.check_update {
            self.updater.check();
        }
        if out.install_update {
            self.updater.install();
        }
        if out.backup_save && self.file_job.is_none() {
            // Everything the teacher configured, in one file (the teacher identity is not in it).
            let json = serde_json::to_string_pretty(&*self.cfg.read().unwrap()).unwrap_or_default();
            let name = format!(
                "vimora_backup_{}.vbk",
                chrono::Local::now().format("%Y-%m-%d")
            );
            self.file_job = Some(spawn_file_job(move || {
                let path = rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter(tr("Zaxira fayli"), &["vbk"])
                    .save_file()?;
                Some(FileResult::BackupSaved(
                    std::fs::write(&path, json)
                        .map(|_| path.display().to_string())
                        .map_err(|e| e.to_string()),
                ))
            }));
        }
        if out.backup_load && self.file_job.is_none() {
            self.file_job = Some(spawn_file_job(|| {
                let path = rfd::FileDialog::new()
                    .add_filter(tr("Zaxira fayli"), &["vbk", "json"])
                    .pick_file()?;
                Some(FileResult::BackupLoaded(
                    std::fs::read_to_string(&path).map_err(|e| e.to_string()),
                ))
            }));
        }
        if out.restart {
            config::save(&self.cfg.read().unwrap());
            crate::update::relaunch();
            self.quit_now(ctx);
        }
    }
}

/// The address to wake a computer at: what it reported when it last connected, else the
/// hardware id the teacher already uses as its key.
fn wake_mac(c: &crate::config::TeacherConfig, key: &str) -> Option<[u8; 6]> {
    c.known_pcs
        .get(key)
        .and_then(|k| crate::net::parse_mac(&k.mac))
        .or_else(|| crate::net::parse_mac(key.split('/').next().unwrap_or("")))
}

/// What the teacher typed → a URL the students' browsers can open: adds `https://`, and turns
/// plain words into a web search. `None` for an empty box.
pub(super) fn normalize_url(input: &str) -> Option<String> {
    let t = input.trim().trim_matches('"').trim();
    if t.is_empty() {
        return None;
    }
    let lower = t.to_lowercase();
    if lower.contains("://") || lower.starts_with("mailto:") {
        return Some(t.to_string());
    }
    let looks_like_site = !t.contains(' ')
        && (t.contains('.') || lower.starts_with("localhost"))
        && !t.ends_with('.');
    if looks_like_site {
        return Some(format!("https://{t}"));
    }
    let q: String = t
        .chars()
        .map(|c| match c {
            ' ' => "+".to_string(),
            c if c.is_ascii_alphanumeric() || "-_.~".contains(c) => c.to_string(),
            c => c
                .to_string()
                .bytes()
                .map(|b| format!("%{b:02X}"))
                .collect::<String>(),
        })
        .collect();
    Some(format!("https://www.google.com/search?q={q}"))
}

#[cfg(test)]
mod url_tests {
    use super::normalize_url;

    #[test]
    fn urls() {
        assert_eq!(normalize_url("  "), None);
        assert_eq!(normalize_url("youtube.com").unwrap(), "https://youtube.com");
        assert_eq!(normalize_url("http://a.uz/x").unwrap(), "http://a.uz/x");
        assert_eq!(
            normalize_url("o'zbek tili").unwrap(),
            "https://www.google.com/search?q=o%27zbek+tili"
        );
        assert_eq!(
            normalize_url("localhost:8080").unwrap(),
            "https://localhost:8080"
        );
    }
}

/// Runs a (blocking) file dialog on its own thread; a dropped sender means "cancelled".
pub(super) fn spawn_file_job(
    job: impl FnOnce() -> Option<FileResult> + Send + 'static,
) -> std::sync::mpsc::Receiver<FileResult> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(r) = job() {
            let _ = tx.send(r);
        }
    });
    rx
}
