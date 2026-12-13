//! Live view of one computer, shown full-size in the main area below the navbar, with
//! remote control.

use super::grid::status_badges;
use super::*;
#[allow(unused_imports)]
use vimora_ui::{tf, tr};

/// Height of the viewer's toolbar.
const BAR_H: f32 = 52.0;

pub(super) fn special_key(k: Key) -> Option<SpecialKey> {
    Some(match k {
        Key::Enter => SpecialKey::Enter,
        Key::Backspace => SpecialKey::Backspace,
        Key::Tab => SpecialKey::Tab,
        Key::Escape => SpecialKey::Escape,
        Key::Delete => SpecialKey::Delete,
        Key::ArrowLeft => SpecialKey::Left,
        Key::ArrowRight => SpecialKey::Right,
        Key::ArrowUp => SpecialKey::Up,
        Key::ArrowDown => SpecialKey::Down,
        Key::Home => SpecialKey::Home,
        Key::End => SpecialKey::End,
        Key::PageUp => SpecialKey::PageUp,
        Key::PageDown => SpecialKey::PageDown,
        _ => return None,
    })
}

/// What the toolbar asked for this frame.
#[derive(Default)]
struct ViewerActions {
    back: bool,
    screenshot: bool,
    record: bool,
    relay: bool,
    toggle_control: bool,
    lock: Option<Command>,
    message: bool,
    goto: Option<u64>,
}

impl TeacherApp {
    /// Replaces the computer list while a computer is being watched.
    pub(super) fn viewer_page(&mut self, ctx: &egui::Context, p: &Palette, all: &[View]) {
        let Some(v) = &self.viewer else { return };
        let control = v.control;
        let session = v.session_for(
            all.iter()
                .filter(|s| s.online)
                .map(|s| (s.id, s.key.as_str())),
        );
        let Some(info) = all.iter().find(|s| Some(s.id) == session && s.online) else {
            // A reconnect gets a new session id. Keep the selected machine, but never
            // replay input while it is absent or route it to a different machine.
            if let Some(v) = &mut self.viewer {
                v.last_move = None;
            }
            let mut back = ctx.input(|i| i.key_pressed(Key::Escape));
            egui::CentralPanel::default()
                .frame(Frame::none().fill(p.bg))
                .show(ctx, |ui| {
                    if ui.button(tr("Ro'yxatga qaytish").to_uppercase()).clicked() {
                        back = true;
                    }
                    ui.centered_and_justified(|ui| {
                        ui.label(tr("Ekran kutilmoqda"));
                    });
                });
            if back {
                self.close_viewer();
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        };
        let id = info.id;
        if id != v.id {
            self.hub.lock().unwrap().viewer = Some(id);
            if let Some(v) = &mut self.viewer {
                v.id = id;
                v.last_move = None;
            }
            let stream = crate::net::live_stream(&self.cfg.read().unwrap());
            self.send(&[id], Command::SetStream(stream), "");
        }
        let tex = self.textures.get(&id).map(|t| t.1.clone());
        let (prev, next) = neighbours(&self.visible_order, id);
        let mut act = ViewerActions::default();
        let mut inputs: Vec<InputEvent> = Vec::new();
        let mut last_move = self.viewer.as_ref().and_then(|v| v.last_move);

        egui::CentralPanel::default()
            .frame(Frame::none().fill(Color32::BLACK))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                // --- toolbar ------------------------------------------------------------------
                let (bar, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), BAR_H), Sense::hover());
                ui.painter().rect_filled(bar, Rounding::ZERO, p.panel);
                ui.painter().hline(
                    bar.x_range(),
                    bar.bottom() - 0.5,
                    Stroke::new(1.0_f32, p.line),
                );
                ui.allocate_new_ui(
                    egui::UiBuilder::new()
                        .max_rect(bar)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if ui_kit::icon_cell(ui, icons::ARROW_LEFT, BAR_H, false)
                            .on_hover_text(tr("Ro'yxatga qaytish"))
                            .clicked()
                        {
                            act.back = true;
                        }
                        ui_kit::rule(ui, BAR_H);
                        if ui_kit::icon_cell(ui, icons::CHEVRON_LEFT, BAR_H, false)
                            .on_hover_text(tr("Oldingi kompyuter"))
                            .clicked()
                        {
                            act.goto = prev;
                        }
                        if ui_kit::icon_cell(ui, icons::CHEVRON_RIGHT, BAR_H, false)
                            .on_hover_text(tr("Keyingi kompyuter"))
                            .clicked()
                        {
                            act.goto = next;
                        }
                        ui_kit::rule(ui, BAR_H);
                        ui.add_space(16.0);
                        ui_kit::tag(ui, &format!("{:02}", info.number), p.hover, p.text);
                        ui.add_space(10.0);
                        // The left side gets what the right group (last frame's width) leaves.
                        let right_w: f32 = ui
                            .data(|d| d.get_temp(egui::Id::new("viewer-right-w")))
                            .unwrap_or(620.0);
                        let room = (bar.width() - 4.0 * BAR_H - 80.0 - right_w).max(0.0);
                        let name = ui_kit::truncated(
                            ui,
                            &info.label,
                            FontId::new(16.0, ui_kit::bold()),
                            p.strong,
                            room,
                        );
                        let name_w = name.size().x;
                        ui.label(egui::WidgetText::from(name));
                        // The user / address line only when there is room left for it.
                        if room - name_w > 230.0 {
                            ui.add_space(14.0);
                            let res = if info.frame_size.0 > 0 {
                                format!(" · {}×{}", info.frame_size.0, info.frame_size.1)
                            } else {
                                String::new()
                            };
                            ui_kit::hud(ui, &format!("{} · {}{res}", info.user, info.ip), p.muted);
                        }

                        let right = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            // Far right: back to the list.
                            if ui_kit::icon_cell(ui, icons::X, BAR_H, false)
                                .tip(tr("Ro'yxatga qaytish (Esc)"))
                                .clicked()
                            {
                                act.back = true;
                            }
                            ui_kit::rule(ui, BAR_H);
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.add_space(10.0);
                            let recording = self.hub.lock().unwrap().recording.contains_key(&id);
                            let relaying = self.relaying == Some(id);
                            // Small square buttons only (their words are in the tooltips). Left
                            // to right: control, message, lock | screenshot, record | show to
                            // everyone. (This row is laid out from the right: added backwards.)
                            if square_button(
                                ui,
                                p,
                                icons::CAST,
                                if relaying { Sq::Danger } else { Sq::Off },
                            )
                            .tip(if relaying {
                                tr("To'xtatish")
                            } else {
                                tr("Hammaga ko'rsatish")
                            })
                            .clicked()
                            {
                                act.relay = true;
                            }
                            ui.add_space(8.0);
                            let rec_secs = self
                                .hub
                                .lock()
                                .unwrap()
                                .recording
                                .get(&id)
                                .map(|(w, _)| w.elapsed_secs());
                            if let Some(secs) = rec_secs {
                                ui.label(
                                    RichText::new(format!("{:02}:{:02}", secs / 60, secs % 60))
                                        .family(ui_kit::mono_bold())
                                        .size(13.0)
                                        .color(p.danger),
                                );
                                ctx.request_repaint_after(std::time::Duration::from_millis(500));
                            }
                            if square_button(
                                ui,
                                p,
                                icons::CIRCLE_DOT,
                                if recording { Sq::Danger } else { Sq::Off },
                            )
                            .tip(if recording {
                                tr("Yozuvni to'xtatish")
                            } else {
                                tr("Yozib olish")
                            })
                            .clicked()
                            {
                                act.record = true;
                            }
                            if square_button(ui, p, icons::CAMERA, Sq::Off)
                                .tip(tr("Skrinshot (Rasmlar/Vimora)"))
                                .clicked()
                            {
                                act.screenshot = true;
                            }
                            ui.add_space(8.0);
                            if info.status.locked {
                                if square_button(ui, p, icons::LOCK_OPEN, Sq::On)
                                    .tip(tr("unlock|Ochish"))
                                    .clicked()
                                {
                                    act.lock = Some(Command::Unlock);
                                }
                            } else if square_button(ui, p, icons::LOCK, Sq::Off)
                                .tip(tr("Qulflash"))
                                .clicked()
                            {
                                let c = self.cfg.read().unwrap();
                                act.lock = Some(Command::Lock {
                                    title: c.lock_title.clone(),
                                    message: c.lock_message.clone(),
                                });
                            }
                            if square_button(ui, p, icons::MESSAGE_SQUARE_TEXT, Sq::Off)
                                .tip(tr("Xabar"))
                                .clicked()
                            {
                                act.message = true;
                            }
                            // Green while it is ready, red while the teacher is in control.
                            if square_button(
                                ui,
                                p,
                                icons::MOUSE_POINTER_2,
                                if control { Sq::Danger } else { Sq::On },
                            )
                            .tip(tr(
                                "Boshqarish: sichqoncha va klaviatura shu kompyuterga yuboriladi",
                            ))
                            .clicked()
                            {
                                act.toggle_control = true;
                            }
                            ui.add_space(8.0);
                            // The status badges only in a wide window: in the usual one the
                            // name needs the room (decided by the window, not by what is left,
                            // so nothing flickers).
                            let badges = if bar.width() >= 1000.0 {
                                status_badges(ui, p, &info.status)
                            } else {
                                vec![]
                            };
                            for badge in badges {
                                let (r, _) =
                                    ui.allocate_exact_size(vec2(badge.width, 20.0), Sense::hover());
                                badge.paint(ui.painter(), r);
                                ui.add_space(4.0);
                            }
                        });
                        // Remembered for the next frame: how wide the right group is.
                        ui.data_mut(|d| {
                            d.insert_temp(
                                egui::Id::new("viewer-right-w"),
                                bar.right() - right.response.rect.left(),
                            )
                        });
                    },
                );

                // --- screen ---------------------------------------------------------------------
                let (area, resp) =
                    ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
                let Some(tex) = &tex else {
                    ui.painter().text(
                        area.center() - vec2(0.0, 14.0),
                        Align2::CENTER_CENTER,
                        icons::MONITOR,
                        FontId::proportional(36.0),
                        p.faint,
                    );
                    let g = ui_kit::caps(ui, tr("Ekran kutilmoqda"), 10.0, ui_kit::mono(), p.faint);
                    ui.painter().galley(
                        pos2(area.center().x - g.size().x / 2.0, area.center().y + 18.0),
                        g,
                        p.faint,
                    );
                    // Waiting: a spinner under the words.
                    egui::Spinner::new().size(18.0).color(p.accent).paint_at(
                        ui,
                        Rect::from_center_size(
                            pos2(area.center().x, area.center().y + 48.0),
                            vec2(18.0, 18.0),
                        ),
                    );
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(60));
                    return;
                };
                let s = tex.size_vec2();
                let scale = (area.width() / s.x).min(area.height() / s.y);
                let img = Rect::from_center_size(area.center(), s * scale);
                ui.painter().image(
                    tex.id(),
                    img,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );

                if !control {
                    return;
                }
                // Remote control: a red frame around the screen (nothing else), and the pointer
                // looks the way it does on the student's screen.
                ui.painter().rect_stroke(
                    img.expand(1.0),
                    Rounding::ZERO,
                    Stroke::new(3.0_f32, p.danger),
                );
                if resp.hovered() {
                    use vimora_core::cursor_kind as k;
                    ctx.set_cursor_icon(match info.cursor {
                        k::TEXT => egui::CursorIcon::Text,
                        k::HAND => egui::CursorIcon::PointingHand,
                        k::WAIT => egui::CursorIcon::Wait,
                        k::SIZE_WE => egui::CursorIcon::ResizeHorizontal,
                        k::SIZE_NS => egui::CursorIcon::ResizeVertical,
                        k::SIZE_NWSE => egui::CursorIcon::ResizeNwSe,
                        k::SIZE_NESW => egui::CursorIcon::ResizeNeSw,
                        k::MOVE => egui::CursorIcon::Move,
                        k::CROSS => egui::CursorIcon::Crosshair,
                        k::NO => egui::CursorIcon::NotAllowed,
                        k::PROGRESS => egui::CursorIcon::Progress,
                        _ => egui::CursorIcon::Default,
                    });
                }
                let norm = |pos: Pos2| {
                    (
                        (pos.x - img.left()) / img.width(),
                        (pos.y - img.top()) / img.height(),
                    )
                };
                for ev in ui.input(|i| i.events.clone()) {
                    match ev {
                        Event::PointerMoved(pos) if img.contains(pos) => {
                            let n = norm(pos);
                            if last_move != Some(n) {
                                last_move = Some(n);
                                inputs.push(InputEvent::MouseMove { x: n.0, y: n.1 });
                            }
                        }
                        Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            ..
                        } if img.contains(pos) => {
                            let b = match button {
                                egui::PointerButton::Primary => MouseButton::Left,
                                egui::PointerButton::Secondary => MouseButton::Right,
                                egui::PointerButton::Middle => MouseButton::Middle,
                                _ => continue,
                            };
                            let n = norm(pos);
                            inputs.push(InputEvent::MouseMove { x: n.0, y: n.1 });
                            inputs.push(InputEvent::MouseButton {
                                button: b,
                                down: pressed,
                            });
                        }
                        Event::MouseWheel { delta, .. } if resp.hovered() => {
                            inputs.push(InputEvent::Scroll {
                                dx: delta.x.signum(),
                                dy: delta.y.signum(),
                            });
                        }
                        Event::Text(t) => inputs.push(InputEvent::Text(t)),
                        Event::Key { key, pressed, .. } => {
                            if let Some(k) = special_key(key) {
                                inputs.push(InputEvent::Key {
                                    key: k,
                                    down: pressed,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            });

        if !control && self.dialog.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            act.back = true;
        }
        if let Some(v) = &mut self.viewer {
            v.last_move = last_move;
            if act.toggle_control {
                v.control = !v.control;
            }
        }
        if !inputs.is_empty() {
            let h = self.hub.lock().unwrap();
            for ev in inputs {
                h.send(&[id], &TeacherMsg::Input(ev));
            }
        }
        if let Some(c) = act.lock {
            if matches!(c, Command::Lock { .. }) {
                self.lock(&[id]); // also sends the unlock code
            } else if matches!(c, Command::Unlock) {
                self.unlock(&[id], "");
            } else {
                self.send(&[id], c, "");
            }
        }
        let label = info.label.clone();
        if act.screenshot {
            self.screenshot(id, &label);
        }
        if act.record {
            self.toggle_recording(id, &label);
        }
        if act.relay {
            let next = if self.relaying == Some(id) {
                None
            } else {
                Some(id)
            };
            self.set_relay(next, all);
        }
        if act.message {
            self.selected = [id].into();
            self.open_dialog(Dialog::Message {
                text: String::new(),
                send: false,
            });
        }
        if let Some(other) = act.goto {
            self.open_viewer(other, false);
        } else if act.back {
            self.close_viewer();
        }
    }
}

/// Temporary state: neither the saved view/filter nor live-screen settings are changed.
pub(super) struct ScreenOverview {
    was_fullscreen: bool,
    streams: BTreeSet<u64>,
}

impl ScreenOverview {
    fn sync_streams(&mut self, online: impl Iterator<Item = u64>) -> Vec<u64> {
        let online: BTreeSet<u64> = online.collect();
        let new = online.difference(&self.streams).copied().collect();
        self.streams = online;
        new
    }
}

/// Use the existing lightweight stream, even when normal card previews are disabled.
pub(super) fn overview_stream(cfg: &TeacherConfig) -> StreamConfig {
    StreamConfig {
        interval_ms: cfg.thumb_interval_ms.max(250),
        ..StreamConfig::THUMBNAIL
    }
}

/// Fit every screen without scrolling. Choose the grid with the largest 16:9 picture;
/// labels have their own strip and never cover a student's screen.
fn overview_layout(size: Vec2, count: usize) -> (usize, Vec2) {
    if count == 0 {
        return (1, Vec2::ZERO);
    }
    let gap = GAP.min(size.x / count as f32).min(size.y / count as f32);
    let mut best = (1, Vec2::ZERO);
    let mut best_width = -1.0;
    for cols in 1..=count {
        let rows = count.div_ceil(cols);
        let cell = vec2(
            ((size.x - gap * (cols - 1) as f32) / cols as f32).max(0.0),
            ((size.y - gap * (rows - 1) as f32) / rows as f32).max(0.0),
        );
        let picture_width = cell.x.min((cell.y - 24.0).max(0.0) * 16.0 / 9.0);
        if picture_width > best_width {
            best = (cols, cell);
            best_width = picture_width;
        }
    }
    best
}

impl TeacherApp {
    pub(super) fn open_overview(&mut self, ctx: &egui::Context) {
        if self.overview.is_some() {
            return;
        }
        self.close_viewer();
        self.ctx_menu = None;
        self.marquee = None;
        self.overview = Some(ScreenOverview {
            was_fullscreen: self.fullscreen,
            streams: BTreeSet::new(),
        });
        if !self.fullscreen {
            self.toggle_fullscreen(ctx);
        }
        ctx.request_repaint();
    }

    pub(super) fn close_overview(&mut self, ctx: &egui::Context) {
        if self.overview.is_some() {
            self.close_viewer();
        }
        let Some(state) = self.overview.take() else {
            return;
        };
        // A relayed screen still needs its full-quality stream.
        let ids: Vec<u64> = state
            .streams
            .into_iter()
            .filter(|id| Some(*id) != self.relaying)
            .collect();
        let stream = thumb_stream(&self.cfg.read().unwrap());
        self.send(&ids, Command::SetStream(stream), "");
        if self.fullscreen != state.was_fullscreen {
            self.toggle_fullscreen(ctx);
        }
        ctx.request_repaint();
    }

    pub(super) fn overview_page(&mut self, ctx: &egui::Context, p: &Palette, all: &[View]) {
        let online: Vec<&View> = all.iter().filter(|v| v.online).collect();
        // New connections appear automatically, including when normal previews are off.
        let Some(state) = &mut self.overview else {
            return;
        };
        let new: Vec<u64> = state
            .sync_streams(online.iter().map(|v| v.id))
            .into_iter()
            .filter(|id| Some(*id) != self.relaying)
            .collect();
        if !new.is_empty() {
            let stream = overview_stream(&self.cfg.read().unwrap());
            self.send(&new, Command::SetStream(stream), "");
        }
        let mut close = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        let mut enlarge = None;
        egui::CentralPanel::default()
            .frame(Frame::none().fill(p.bg))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let (bar, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), BAR_H), Sense::hover());
                ui.painter().rect_filled(bar, Rounding::ZERO, p.panel);
                ui.allocate_new_ui(
                    egui::UiBuilder::new()
                        .max_rect(bar)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        if ui_kit::icon_cell(ui, icons::ARROW_LEFT, BAR_H, false)
                            .tip(tr("Ro'yxatga qaytish (Esc)"))
                            .clicked()
                        {
                            close = true;
                        }
                        let title = ui_kit::caps(
                            ui,
                            tr("Barcha ekranlar"),
                            12.0,
                            ui_kit::medium(),
                            p.strong,
                        );
                        ui.label(egui::WidgetText::from(title));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui_kit::icon_cell(ui, icons::X, BAR_H, false)
                                .tip(tr("Ro'yxatga qaytish (Esc)"))
                                .clicked()
                            {
                                close = true;
                            }
                            ui_kit::hud(ui, &tf!("{n} ta onlayn", n = online.len()), p.muted);
                        });
                    },
                );
                let area = ui.available_rect_before_wrap().shrink(GAP);
                if online.is_empty() {
                    ui.painter().text(
                        area.center(),
                        Align2::CENTER_CENTER,
                        tr("Onlayn kompyuter yo'q"),
                        FontId::proportional(16.0),
                        p.muted,
                    );
                    return;
                }
                let (cols, cell) = overview_layout(area.size(), online.len());
                let gap = GAP
                    .min(area.width() / online.len() as f32)
                    .min(area.height() / online.len() as f32);
                for (i, v) in online.iter().enumerate() {
                    let rect = Rect::from_min_size(
                        area.min
                            + vec2(
                                (i % cols) as f32 * (cell.x + gap),
                                (i / cols) as f32 * (cell.y + gap),
                            ),
                        cell,
                    );
                    if ui
                        .interact(rect, ui.id().with(("overview", v.id)), Sense::click())
                        .clicked()
                    {
                        enlarge = Some(v.id);
                    }
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(rect, Rounding::ZERO, Color32::BLACK);
                    let label_h = 24.0_f32.min(rect.height());
                    let screen =
                        Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - label_h));
                    if let Some((_, tex)) = self.textures.get(&v.id) {
                        let size = tex.size_vec2();
                        let scale = (screen.width() / size.x).min(screen.height() / size.y);
                        painter.image(
                            tex.id(),
                            Rect::from_center_size(screen.center(), size * scale),
                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        painter.text(
                            screen.center(),
                            Align2::CENTER_CENTER,
                            tr("Ekran kutilmoqda"),
                            FontId::proportional(12.0),
                            p.muted,
                        );
                    }
                    let label = Rect::from_min_max(pos2(rect.left(), screen.bottom()), rect.max);
                    painter.rect_filled(
                        label,
                        Rounding::ZERO,
                        v.reply_color()
                            .map_or(p.panel, |color| p.panel.lerp_to_gamma(color, 0.35)),
                    );
                    let text = ui_kit::truncated(
                        ui,
                        &format!(
                            "{:02}  {}{}",
                            v.number,
                            v.label,
                            v.reply_label().map_or(String::new(), |s| format!(" · {s}"))
                        ),
                        FontId::new(11.0, ui_kit::medium()),
                        p.text,
                        (label.width() - 12.0).max(0.0),
                    );
                    painter.galley(
                        pos2(label.left() + 6.0, label.center().y - text.size().y / 2.0),
                        text,
                        p.text,
                    );
                    painter.rect_stroke(rect, Rounding::ZERO, Stroke::new(1.0_f32, p.line));
                }
            });
        if close {
            self.close_overview(ctx);
        } else if let Some(id) = enlarge {
            self.visible_order = online.iter().map(|v| v.id).collect();
            self.open_viewer(id, false);
        }
    }
}

/// Previous / next computer in the on-screen order (wrapping).
fn neighbours(order: &[u64], id: u64) -> (Option<u64>, Option<u64>) {
    let Some(i) = order.iter().position(|x| *x == id) else {
        return (None, None);
    };
    if order.len() < 2 {
        return (None, None);
    }
    let prev = order[(i + order.len() - 1) % order.len()];
    let next = order[(i + 1) % order.len()];
    (Some(prev), Some(next))
}

#[cfg(test)]
mod tests {
    use super::{neighbours, overview_layout, overview_stream, ScreenOverview};
    use crate::config::TeacherConfig;
    use egui::vec2;
    use vimora_core::StreamConfig;

    #[test]
    fn overview_updates_streams_only_for_new_connections() {
        let mut state = ScreenOverview {
            was_fullscreen: false,
            streams: Default::default(),
        };
        assert_eq!(state.sync_streams([1, 2].into_iter()), vec![1, 2]);
        assert!(state.sync_streams([1, 2].into_iter()).is_empty());
        assert_eq!(state.sync_streams([2, 3].into_iter()), vec![3]);
        assert_eq!(
            state.streams.iter().copied().collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(state.sync_streams([1, 2, 3].into_iter()), vec![1]);
        assert!(state.sync_streams(std::iter::empty()).is_empty());
        assert!(state.streams.is_empty());
    }

    #[test]
    fn overview_stream_temporarily_enables_disabled_previews() {
        let cfg = TeacherConfig {
            live_screens: false,
            thumb_interval_ms: 1,
            ..Default::default()
        };
        let stream = overview_stream(&cfg);
        assert_eq!(stream.interval_ms, 250);
        assert_eq!(stream.max_width, StreamConfig::THUMBNAIL.max_width);
        assert!(!cfg.live_screens);
        assert_eq!(crate::net::thumb_stream(&cfg).interval_ms, 0);
    }

    #[test]
    fn overview_stream_respects_configured_interval() {
        let cfg = TeacherConfig {
            thumb_interval_ms: 3000,
            ..Default::default()
        };
        assert_eq!(overview_stream(&cfg).interval_ms, 3000);
    }

    #[test]
    fn overview_fits_all_screens_without_scrolling() {
        for size in [
            vec2(1920.0, 1000.0),
            vec2(800.0, 1200.0),
            vec2(320.0, 200.0),
        ] {
            for count in 1..=200 {
                let (cols, cell) = overview_layout(size, count);
                let rows = count.div_ceil(cols);
                let gap = super::GAP
                    .min(size.x / count as f32)
                    .min(size.y / count as f32);
                assert!(cols >= 1 && cols <= count);
                assert!(cell.x > 0.0 && cell.y > 0.0);
                assert!(cell.x * cols as f32 + gap * (cols - 1) as f32 <= size.x + 0.01);
                assert!(cell.y * rows as f32 + gap * (rows - 1) as f32 <= size.y + 0.01);
            }
        }
    }

    #[test]
    fn overview_layout_handles_empty_and_four_screens() {
        assert_eq!(
            overview_layout(vec2(1920.0, 1080.0), 0),
            (1, egui::Vec2::ZERO)
        );
        assert_eq!(overview_layout(vec2(1920.0, 1080.0), 4).0, 2);
    }

    #[test]
    fn wraps_around() {
        assert_eq!(neighbours(&[1, 2, 3], 1), (Some(3), Some(2)));
        assert_eq!(neighbours(&[1, 2, 3], 3), (Some(2), Some(1)));
        assert_eq!(neighbours(&[1], 1), (None, None));
        assert_eq!(neighbours(&[1, 2], 9), (None, None));
    }
}

/// State of a [`square_button`].
#[derive(Clone, Copy, PartialEq)]
enum Sq {
    /// Plain.
    Off,
    /// On / ready: accent icon and border.
    On,
    /// Active in a way that needs attention (recording, in control): filled red.
    Danger,
}

/// A small square icon button, the same size as the rest of the controls' height.
fn square_button(ui: &mut egui::Ui, p: &Palette, icon: &str, state: Sq) -> egui::Response {
    let (r, resp) =
        ui.allocate_exact_size(vec2(ui_kit::CONTROL_H, ui_kit::CONTROL_H), Sense::click());
    let fill = match state {
        Sq::Danger => p.danger,
        _ if resp.hovered() => p.hover,
        _ => Color32::TRANSPARENT,
    };
    let border = if state == Sq::On {
        p.accent
    } else {
        p.line_strong
    };
    ui.painter()
        .rect(r, Rounding::ZERO, fill, Stroke::new(1.0_f32, border));
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        icon,
        FontId::proportional(16.0),
        match state {
            Sq::Danger => Color32::WHITE,
            Sq::On => p.accent,
            Sq::Off if resp.hovered() => p.strong,
            Sq::Off => p.muted,
        },
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}
