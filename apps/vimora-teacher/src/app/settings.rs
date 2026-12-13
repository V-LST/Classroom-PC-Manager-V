//! Settings: a two-pane modal (sections on the left, rows on the right). Every change is applied
//! at once and saved automatically — there is no "Save" button.

use super::*;
use crate::update::Phase;
use vimora_ui::{tf, tr, Lang};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SettingsTab {
    General,
    LockScreen,
    /// "Dastur haqida": version, teacher updates and where things are.
    Updates,
    Schedule,
    Reports,
    Access,
    Favorites,
}

impl SettingsTab {
    const ALL: [SettingsTab; 7] = [
        SettingsTab::Favorites,
        SettingsTab::General,
        SettingsTab::Access,
        SettingsTab::LockScreen,
        SettingsTab::Schedule,
        SettingsTab::Reports,
        SettingsTab::Updates,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            SettingsTab::Favorites => tr("Sevimli buyruqlar"),
            SettingsTab::General => tr("Asosiy"),
            SettingsTab::LockScreen => tr("Qulf ekrani"),
            SettingsTab::Updates => tr("Dastur haqida"),
            SettingsTab::Schedule => tr("Jadval"),
            SettingsTab::Reports => tr("Hisobotlar"),
            SettingsTab::Access => tr("Kirish"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            SettingsTab::Favorites => icons::ROCKET,
            SettingsTab::General => icons::SLIDERS_HORIZONTAL,
            SettingsTab::LockScreen => icons::LOCK,
            SettingsTab::Updates => icons::BADGE_INFO,
            SettingsTab::Schedule => icons::TIMER,
            SettingsTab::Reports => icons::FILE_TEXT,
            SettingsTab::Access => icons::SHIELD,
        }
    }
}

/// Things the settings page asks the app to do (it only edits the config itself).
#[derive(Default)]
pub(super) struct SettingsOut {
    pub(super) check_update: bool,
    /// The "Saqlash" button (autosave off): write the settings now.
    pub(super) save_now: bool,
    /// Autosave off: put back what is on disk (stay open) / put it back and close.
    pub(super) revert: bool,
    pub(super) cancel: bool,
    pub(super) install_update: bool,
    pub(super) restart: bool,
    /// Export a report: 0 computers, 1 activity log, 2 attendance.
    pub(super) report: Option<u8>,
    pub(super) backup_save: bool,
    pub(super) backup_load: bool,
    /// Explicit password save/reset or boot-policy apply, never a restart hook.
    pub(super) apply_lock_policies: bool,
}

/// Settings live in a drawer like everything else: same width as the others.
pub(super) const SETTINGS_W: f32 = super::overlay::DRAWER_W;
const NAV_W: f32 = 176.0;
const ROW_H: f32 = 46.0;
const NAV_ITEM_H: f32 = 40.0;

pub(super) struct SettingsCtx<'a> {
    pub(super) fingerprint: &'a str,
    pub(super) phase: Phase,
    /// Last automatic save, for the "saved" hint.
    pub(super) saved: bool,
    /// Changes not on disk yet (autosave is off).
    pub(super) dirty: bool,
    /// Newest version known (an available release, else this teacher's own).
    pub(super) latest: String,
}

pub(super) fn settings_page(
    ui: &mut egui::Ui,
    p: &Palette,
    tab: &mut SettingsTab,
    c: &mut TeacherConfig,
    cx: &SettingsCtx<'_>,
    out: &mut SettingsOut,
    body_h: f32,
) {
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    ui.horizontal_top(|ui| {
        // --- section list ------------------------------------------------------------------
        let (nav, _) = ui.allocate_exact_size(vec2(NAV_W, body_h), Sense::hover());
        ui.painter().rect_filled(nav, Rounding::ZERO, p.bg);
        ui.painter().vline(
            nav.right() - 0.5,
            nav.y_range(),
            Stroke::new(1.0_f32, p.line),
        );
        let mut nav_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(nav)
                .layout(Layout::top_down(Align::Min)),
        );
        for t in SettingsTab::ALL {
            let on = *tab == t;
            let (r, resp) =
                nav_ui.allocate_exact_size(vec2(NAV_W - 1.0, NAV_ITEM_H), Sense::click());
            if on || resp.hovered() {
                nav_ui
                    .painter()
                    .rect_filled(r, Rounding::ZERO, if on { p.card } else { p.hover });
            }
            if on {
                nav_ui.painter().rect_filled(
                    Rect::from_min_size(r.min, vec2(3.0, r.height())),
                    Rounding::ZERO,
                    p.accent,
                );
            }
            let col = if on { p.strong } else { p.text };
            nav_ui.painter().text(
                pos2(r.left() + 28.0, r.center().y),
                Align2::CENTER_CENTER,
                t.icon(),
                FontId::proportional(17.0),
                if on { p.accent_ink } else { p.muted },
            );
            let g = ui_kit::truncated(
                &nav_ui,
                t.label(),
                FontId::new(13.0, ui_kit::medium()),
                col,
                NAV_W - 54.0 - 34.0,
            );
            nav_ui.painter().galley(
                pos2(r.left() + 54.0, r.center().y - g.size().y / 2.0),
                g,
                col,
            );
            // Arrow at the right edge: shows where the item leads, brighter when selected.
            nav_ui.painter().text(
                pos2(r.right() - 22.0, r.center().y),
                Align2::CENTER_CENTER,
                icons::CHEVRON_RIGHT,
                FontId::proportional(15.0),
                if on {
                    p.accent_ink
                } else if resp.hovered() {
                    p.muted
                } else {
                    p.faint
                },
            );
            if resp.hovered() {
                nav_ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                *tab = t;
            }
        }
        // The bottom of the list: "Avto-saqlash" with its "?", the switch at the right end of
        // the same line. With autosave off, a "Saqlash" button above it saves what changed.
        {
            // A footer of its own: a line on top, the label and the switch centred in the
            // space under it (the same room above and below).
            const FOOT_H: f32 = 56.0;
            let line = Rect::from_min_size(
                pos2(nav.left() + 18.0, nav.bottom() - FOOT_H),
                vec2(NAV_W - 36.0, FOOT_H),
            );
            ui.painter().hline(
                nav.x_range(),
                nav.bottom() - FOOT_H,
                Stroke::new(1.0_f32, p.line),
            );
            let mut f = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(line)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            f.spacing_mut().item_spacing.x = 4.0;
            f.label(
                RichText::new(tr("Avto-saqlash"))
                    .size(12.5)
                    .color(if cx.saved { p.success } else { p.text }),
            );
            ui_kit::info(
                &mut f,
                tr("O'zgarishlar darhol saqlanadi. O'chirsangiz, \"Saqlash\" tugmasini bosing."),
            );
            f.with_layout(Layout::right_to_left(Align::Center), |f| {
                ui_kit::toggle(f, &mut c.autosave);
            });
        }

        // --- rows ----------------------------------------------------------------------------
        ui.allocate_ui_with_layout(
            vec2(SETTINGS_W - NAV_W, body_h),
            Layout::top_down(Align::Min),
            |ui| {
                // With autosave off a bar sits fixed at the bottom of this column.
                let bar_h = if c.autosave { 0.0 } else { SAVE_BAR_H };
                let scroll_h = body_h - bar_h;
                egui::ScrollArea::vertical()
                    .id_salt(("settings", *tab as u8))
                    .max_height(scroll_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        Frame::none()
                            .inner_margin(Margin::symmetric(20.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(SETTINGS_W - NAV_W - 40.0);
                                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                                match tab {
                                    SettingsTab::Favorites => {
                                        super::favorites::editor(ui, &mut c.favorite_commands)
                                    }
                                    SettingsTab::General => general(ui, p, c, out),
                                    SettingsTab::LockScreen => lock_screen(ui, p, c, out),
                                    SettingsTab::Schedule => super::admin::schedule_page(ui, p, c),
                                    SettingsTab::Reports => super::admin::reports_page(ui, p, out),
                                    SettingsTab::Access => super::admin::access_page(ui, p, c),
                                    SettingsTab::Updates => {
                                        about(ui, p);
                                        updates(ui, p, c, cx, out);
                                        about_rows(ui, p, cx);
                                    }
                                }
                            });
                    });
                if bar_h > 0.0 {
                    save_bar(ui, p, cx.dirty, out);
                }
            },
        );
    });
}

const SAVE_BAR_H: f32 = 60.0;

/// Revert / cancel / save, fixed at the bottom of the content column while autosave is off.
fn save_bar(ui: &mut egui::Ui, p: &Palette, dirty: bool, out: &mut SettingsOut) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, SAVE_BAR_H), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::ZERO, p.card);
    ui.painter()
        .hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, p.line));
    let mut b = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(26.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    b.spacing_mut().item_spacing.x = 8.0;
    if ui_kit::button(
        &mut b,
        Some(icons::ROTATE_CCW),
        tr("Asl holiga"),
        Kind::Ghost,
    )
    .tip(tr("Saqlangan sozlamalarga qaytarish"))
    .clicked()
    {
        out.revert = true;
    }
    b.with_layout(Layout::right_to_left(Align::Center), |r| {
        r.spacing_mut().item_spacing.x = 8.0;
        let kind = if dirty { Kind::Primary } else { Kind::Outline };
        if ui_kit::button(r, Some(icons::CHECK), tr("Saqlash"), kind).clicked() {
            out.save_now = true;
        }
        if ui_kit::button(r, Some(icons::X), tr("Bekor qilish"), Kind::Cancel).clicked() {
            out.cancel = true;
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Building blocks

/// Title (+ optional ⓘ tooltip) on the left, the control on the right, hairline below.
pub(super) fn row(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    info: Option<&str>,
    control: impl FnOnce(&mut egui::Ui),
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0_f32, p.line),
    );
    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(rect.min, vec2(w * 0.5, ROW_H)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    left.spacing_mut().item_spacing.x = 6.0;
    left.label(RichText::new(title).size(13.5).color(p.text));
    if let Some(i) = info {
        ui_kit::info(&mut left, i);
    }
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            // One control height, centred: segmented frames and fields don't stretch to the row.
            .max_rect(Rect::from_min_max(
                pos2(
                    rect.left() + w * 0.42,
                    rect.center().y - ui_kit::CONTROL_H / 2.0 - 1.0,
                ),
                pos2(
                    rect.right(),
                    rect.center().y + ui_kit::CONTROL_H / 2.0 + 1.0,
                ),
            ))
            .layout(Layout::right_to_left(Align::Center)),
    );
    right.spacing_mut().item_spacing.x = 0.0;
    control(&mut right);
}

/// Segmented choice; returns true when the value changed.
fn choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    p: &Palette,
    value: &mut T,
    items: &[(T, &str)],
) -> bool {
    let _ = p;
    let cells: Vec<(Option<&str>, &str)> = items.iter().map(|(_, l)| (None, *l)).collect();
    let current = items.iter().position(|(v, _)| v == value).unwrap_or(0);
    match ui_kit::choices(ui, &cells, current) {
        Some(i) if items[i].0 != *value => {
            *value = items[i].0;
            true
        }
        _ => false,
    }
}

/// Dropdown list: the current value with a chevron; the popup lists every option with a check mark.
pub(super) fn dropdown<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    p: &Palette,
    id: &str,
    value: &mut T,
    items: &[(T, &str)],
) -> bool {
    const W: f32 = 220.0;
    const ITEM_H: f32 = 38.0;
    let popup_id = egui::Id::new(("dropdown", id));
    let open = ui.memory(|m| m.is_popup_open(popup_id));
    let (r, resp) = ui.allocate_exact_size(vec2(W, ui_kit::CONTROL_H), Sense::click());
    let hov = resp.hovered();
    ui.painter().rect(
        r,
        Rounding::ZERO,
        if hov || open { p.hover } else { p.sunken },
        Stroke::new(1.0_f32, if open { p.accent } else { p.line_strong }),
    );
    let label = items
        .iter()
        .find(|(v, _)| *v == *value)
        .map(|(_, l)| *l)
        .unwrap_or("");
    ui_kit::marquee(
        ui,
        Rect::from_min_max(
            pos2(r.left() + 12.0, r.top()),
            pos2(r.right() - 34.0, r.bottom()),
        ),
        label,
        FontId::new(14.0, egui::FontFamily::Proportional),
        p.strong,
    );
    ui.painter().text(
        pos2(r.right() - 18.0, r.center().y),
        Align2::CENTER_CENTER,
        if open {
            icons::CHEVRON_UP
        } else {
            icons::CHEVRON_DOWN
        },
        FontId::proportional(15.0),
        if open { p.accent_ink } else { p.muted },
    );
    if hov {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    let mut changed = false;
    if open {
        let area_id = egui::Id::new(("dropdown-area", id));
        let wide = resp.rect.width();
        let rect = ui_kit::arrow_popup_at(
            ui.ctx(),
            area_id,
            resp.rect,
            resp.rect.center().x,
            true,
            true,
            |ui| {
                ui.set_min_width(wide - 12.0);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                for (v, label) in items {
                    let (ir, iresp) =
                        ui.allocate_exact_size(vec2(wide - 12.0, ITEM_H), Sense::click());
                    let on = *value == *v;
                    if iresp.hovered() {
                        ui.painter().rect_filled(ir, Rounding::ZERO, p.hover);
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    ui_kit::marquee(
                        ui,
                        Rect::from_min_max(
                            pos2(ir.left() + 10.0, ir.top()),
                            pos2(ir.right() - 30.0, ir.bottom()),
                        ),
                        label,
                        FontId::new(14.0, egui::FontFamily::Proportional),
                        if on { p.accent_ink } else { p.text },
                    );
                    if on {
                        ui.painter().text(
                            pos2(ir.right() - 14.0, ir.center().y),
                            Align2::CENTER_CENTER,
                            icons::CHECK,
                            FontId::proportional(15.0),
                            p.accent_ink,
                        );
                    }
                    if iresp.clicked() {
                        if !on {
                            *value = *v;
                            changed = true;
                        }
                        ui.memory_mut(|m| m.close_popup());
                    }
                }
            },
        );
        // A click anywhere else, or Escape, closes it.
        let clicked_out = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|pos| !rect.contains(pos) && !resp.rect.contains(pos))
        });
        if clicked_out || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            ui.memory_mut(|m| m.close_popup());
        }
    }
    changed
}

// ---------------------------------------------------------------------------------------------
// Sections

fn general(ui: &mut egui::Ui, p: &Palette, c: &mut TeacherConfig, out: &mut SettingsOut) {
    ui.add_space(4.0);
    row(ui, p, tr("Til"), None, |ui| {
        let items: Vec<(Lang, &str)> = Lang::ALL.iter().map(|l| (*l, l.native_name())).collect();
        dropdown(ui, p, "language", &mut c.language, &items);
    });
    row(
        ui,
        p,
        tr("O'qituvchi nomi"),
        Some(tr("O'qituvchi tarmoqda shu nom bilan e'lon qilinadi. O'quvchi kompyuterlari jurnalida ham shu nom ko'rinadi.")),
        |ui| {
            ui.add(ui_kit::text_field(&mut c.server_name).desired_width(240.0));
        },
    );
    row(
        ui,
        p,
        tr("Ovozli signallar"),
        Some(tr(
            "Natija, xato va o'quvchi ogohlantirishlarida qisqa ovoz chiqadi.",
        )),
        |ui| {
            if ui_kit::toggle(ui, &mut c.sounds).changed() && c.sounds {
                crate::sound::play(crate::sound::Sound::Ok);
            }
        },
    );
    appearance(ui, p, c);
    let mut every = c.history_minutes;
    row(
        ui,
        p,
        tr("Ekran tarixi"),
        Some(tr("Har bir kompyuter ekrani shu oraliqda rasm qilib saqlanadi (Rasmlar/Vimora/Tarix). Bir haftadan eskilari o'chadi.")),
        |ui| {
            if ui_kit::icon_cell(ui, icons::FOLDER, ui_kit::CONTROL_H, false)
                .tip(tr("Papkani ochish"))
                .clicked()
            {
                let dir = super::media_dir(dirs::picture_dir()).join("Tarix");
                let _ = std::fs::create_dir_all(&dir);
                config::open(&dir.to_string_lossy());
            }
            ui.add_space(6.0);
            if choice(
                ui,
                p,
                &mut every,
                &[(0, tr("O'chiq")), (5, "5 min"), (15, "15 min"), (30, "30 min")],
            ) {
                c.history_minutes = every;
            }
        },
    );
    row(
        ui,
        p,
        tr("Sozlamalar fayli"),
        Some(tr(
            "Barcha sozlamalar, xonalar va ro'yxatlar bitta faylga saqlanadi yoki undan tiklanadi.",
        )),
        |ui| {
            if ui_kit::button(ui, Some(icons::FILE_UP), tr("Tiklash"), Kind::Outline).clicked() {
                out.backup_load = true;
            }
            ui.add_space(6.0);
            if ui_kit::button(ui, Some(icons::DOWNLOAD), tr("Saqlash"), Kind::Outline).clicked() {
                out.backup_save = true;
            }
        },
    );
}

fn appearance(ui: &mut egui::Ui, p: &Palette, c: &mut TeacherConfig) {
    #[derive(Clone, Copy, PartialEq)]
    enum Theme {
        Dark,
        Light,
        System,
    }
    let mut t = if c.theme_system {
        Theme::System
    } else if c.dark_mode {
        Theme::Dark
    } else {
        Theme::Light
    };
    row(
        ui,
        p,
        tr("Mavzu"),
        Some(tr(
            "Tizim — kompyuteringizdagi qorong'i yoki yorug' sozlamaga ergashadi.",
        )),
        |ui| {
            if choice(
                ui,
                p,
                &mut t,
                &[
                    (Theme::System, tr("Tizim")),
                    (Theme::Light, tr("Yorug'")),
                    (Theme::Dark, tr("Qorong'i")),
                ],
            ) {
                c.theme_system = t == Theme::System;
                if t != Theme::System {
                    c.dark_mode = t == Theme::Dark;
                }
            }
        },
    );
    color_settings(ui, p, &mut c.theme_colors);
    row(
        ui,
        p,
        tr("Ochiq ekran FPS"),
        Some(tr("Ochiq ekran sozlamalari izohi")),
        |ui| {
            choice(
                ui,
                p,
                &mut c.live_fps,
                &[(5, "5"), (10, "10"), (15, "15"), (20, "20"), (30, "30")],
            );
        },
    );
    row(ui, p, tr("Ochiq ekran kengligi"), None, |ui| {
        choice(
            ui,
            p,
            &mut c.live_width,
            &[
                (1280, "1280"),
                (1600, "1600"),
                (1920, "1920"),
                (2560, "2560"),
            ],
        );
    });
    row(ui, p, tr("Ochiq ekran sifati"), None, |ui| {
        ui.add(egui::DragValue::new(&mut c.live_quality).range(30..=95));
    });
    let mut ms = c.thumb_interval_ms;
    let sec: Vec<String> = [1, 2, 5, 10].iter().map(|n| tf!("{n} s", n = n)).collect();
    row(
        ui,
        p,
        tr("Ekran rasmlarini yangilash"),
        Some(tr("Kompyuterlar sahifasidagi kichik ekran rasmlari qanchalik tez-tez yangilanadi. Tezroq — tarmoqqa ko'proq yuk.")),
        |ui| {
            if choice(ui, p, &mut ms, &[(1000, sec[0].as_str()), (2000, sec[1].as_str()), (5000, sec[2].as_str()), (10000, sec[3].as_str())]) {
                c.thumb_interval_ms = ms;
            }
        },
    );
}

/// Colours use the same settings/backup lifecycle as every other appearance option.
fn color_settings(ui: &mut egui::Ui, p: &Palette, colors: &mut ui_kit::ThemeColors) {
    use ui_kit::ColorPreset;
    // Keep older saved variants readable without offering separate accent-only presets.
    let mut selected = match colors.preset {
        ColorPreset::Green => ColorPreset::Vimora,
        ColorPreset::Red => ColorPreset::Graphite,
        ColorPreset::Purple => ColorPreset::Slate,
        preset => preset,
    };
    row(
        ui,
        p,
        tr("Rang to'plami"),
        Some(tr(
            "Ranglar faqat o'qituvchi dasturida o'zgaradi. Shrift va tugmalar uslubi saqlanadi.",
        )),
        |ui| {
            if dropdown(
                ui,
                p,
                "theme-colors",
                &mut selected,
                &[
                    (ColorPreset::Cyan, tr("Cyan accent")),
                    (ColorPreset::Vimora, tr("Asl yashil")),
                    (ColorPreset::Graphite, tr("Grafit")),
                    (ColorPreset::Slate, tr("Sovuq kulrang")),
                    (ColorPreset::Custom, tr("Maxsus")),
                ],
            ) {
                colors.preset = selected;
                ui.ctx().request_repaint();
            }
        },
    );
    if colors.preset != ColorPreset::Custom {
        return;
    }
    for (label, value) in [
        (tr("Qorong'i fon"), &mut colors.dark_bg),
        (tr("Qorong'i sirt"), &mut colors.dark_surface),
        (tr("Yorug' fon"), &mut colors.light_bg),
        (tr("Yorug' sirt"), &mut colors.light_surface),
        (tr("Aksent rangi"), &mut colors.accent),
        (tr("Ikkinchi rang"), &mut colors.secondary),
    ] {
        row(ui, p, label, None, |ui| {
            let hex = format!("#{:02X}{:02X}{:02X}", value[0], value[1], value[2]);
            ui.label(
                RichText::new(hex)
                    .font(FontId::new(12.0, ui_kit::mono()))
                    .color(p.text),
            );
            ui.add_space(8.0);
            if ui.color_edit_button_srgb(value).changed() {
                ui.ctx().request_repaint();
            }
        });
    }
    if colors.surface_adjusted(ThemeMode::Dark) || colors.surface_adjusted(ThemeMode::Light) {
        ui.add_space(8.0);
        ui.label(RichText::new(tr("Matn o'qilishi uchun mos kelmagan sirt rangi fon rangiga almashtirib ko'rsatiladi.")).size(12.0).color(p.warning));
    }
    row(ui, p, tr("Maxsus ranglarni tiklash"), None, |ui| {
        if ui_kit::button(ui, None, tr("Tiklash"), Kind::Outline).clicked() {
            *colors = ui_kit::ThemeColors {
                preset: ColorPreset::Custom,
                ..Default::default()
            };
            ui.ctx().request_repaint();
        }
    });
}

/// Icons the teacher can put in the middle of the lock screen (glyph, name).
const LOCK_ICONS: &[(&str, &str)] = &[
    ("\u{e10f}", "Qulf"),
    ("\u{e15c}", "Qalqon"),
    ("\u{e234}", "Bitiruv qalpoqchasi"),
    ("\u{e063}", "Kitob"),
    ("\u{e4b3}", "Taqdimot"),
    ("\u{e235}", "Karnay"),
    ("\u{e1d7}", "Qo'l"),
    ("\u{e132}", "Pauza"),
    ("\u{e09a}", "Tanaffus"),
    ("\u{e3ca}", "Miya"),
];

fn lock_screen(ui: &mut egui::Ui, p: &Palette, c: &mut TeacherConfig, out: &mut SettingsOut) {
    ui.add_space(4.0);
    let current = if c.lock_icon.is_empty() {
        LOCK_ICONS[0].0
    } else {
        c.lock_icon.as_str()
    }
    .to_string();
    // What the student will see, first: every change below shows here at once.
    // Live preview: what the student sees with these texts and this code.
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 230.0), Sense::hover());
    let d = ui_kit::DARK;
    let painter = ui.painter().with_clip_rect(r);
    let has_code = vimora_core::pin::valid(&c.unlock_pin);
    let has_text = !c.lock_title.trim().is_empty() || !c.lock_message.trim().is_empty();
    let mut y = r.top() + if has_code || has_text { 30.0 } else { 80.0 };
    let acc = d.accent;
    // The same background as the real lock screen (and the program's code screen).
    ui_kit::lock_background_ex(&painter, r, pos2(r.center().x, y + 24.0), acc, 1.0, false);
    let font = |size: f32| FontId::proportional(size);
    // The top bar of the real screen: the logo and the clock, the same height.
    let lr = Rect::from_min_size(r.left_top() + vec2(14.0, 12.0), vec2(18.0, 18.0));
    ui_kit::logo(&painter, lr);
    painter.text(
        pos2(lr.right() + 7.0, lr.center().y),
        Align2::LEFT_CENTER,
        if c.lock_brand.trim().is_empty() {
            vimora_ui::PRODUCT_NAME_UPPER
        } else {
            c.lock_brand.as_str()
        },
        FontId::new(11.0, ui_kit::brand()),
        d.muted,
    );
    painter.text(
        pos2(r.right() - 14.0, lr.center().y),
        Align2::RIGHT_CENTER,
        "09:41",
        FontId::new(15.0, ui_kit::mono_bold()),
        Color32::WHITE,
    );
    let centre = pos2(r.center().x, y + 24.0);
    // The icon on its own (no tile), as on the real lock screen.
    painter.text(
        centre,
        Align2::CENTER_CENTER,
        current.as_str(),
        FontId::proportional(40.0),
        acc,
    );
    y += 62.0;
    if !c.lock_title.trim().is_empty() {
        let t = ui_kit::truncated(
            ui,
            &c.lock_title,
            FontId::new(18.0, ui_kit::bold()),
            Color32::WHITE,
            w - 40.0,
        );
        painter.galley(pos2(r.center().x - t.size().x / 2.0, y), t, Color32::WHITE);
        y += 28.0;
    }
    if !c.lock_message.trim().is_empty() {
        let m = ui_kit::truncated(ui, &c.lock_message, font(13.0), d.muted, w - 40.0);
        painter.galley(pos2(r.center().x - m.size().x / 2.0, y), m, d.muted);
        y += 24.0;
    }
    if has_code {
        y += 10.0;
        let n = c.unlock_pin.len() as f32;
        let (cell, gap) = (26.0, 6.0);
        let x0 = r.center().x - (n * cell + (n - 1.0) * gap) / 2.0;
        for i in 0..c.unlock_pin.len() {
            let cr = Rect::from_min_size(pos2(x0 + i as f32 * (cell + gap), y), vec2(cell, cell));
            painter.rect_filled(cr, Rounding::ZERO, d.sunken);
            painter.rect_stroke(cr, Rounding::ZERO, Stroke::new(1.0_f32, d.line_strong));
            if i < 2 {
                painter.circle_filled(cr.center(), 4.0, acc);
            }
        }
    }
    row(
        ui,
        p,
        tr("Sarlavha"),
        Some(tr(
            "Bo'sh qoldirsangiz, qulf ekranida sarlavha ko'rinmaydi.",
        )),
        |ui| {
            ui.add(ui_kit::text_field(&mut c.lock_title).desired_width(300.0));
        },
    );
    row(
        ui,
        p,
        tr("Matn"),
        Some(tr("Qulflanganda o'quvchi ekranining o'rtasida chiqadi. Bo'sh qoldirsangiz ko'rinmaydi. O'zgarish keyingi qulflashda ko'rinadi.")),
        |ui| {
            ui.add(ui_kit::text_field(&mut c.lock_message).desired_width(300.0));
        },
    );
    // The unlock code is set like the program code: a button, then a hidden field with save.
    match super::admin::secret_row(
        ui,
        p,
        "unlock",
        icons::LOCK,
        tr("Ochish kodi"),
        Some(tr("4–8 raqam. Internet uzilib qolsa, o'quvchi ekrandagi qulfni shu kod bilan ochadi. Bo'sh qoldirsangiz kod so'ralmaydi. Keyingi qulflashdan boshlab kuchga kiradi.")),
        vimora_core::pin::valid(&c.unlock_pin),
        true,
        vimora_core::pin::valid,
    ) {
        super::admin::Secret::Save(v) => {
            c.unlock_pin = v;
            out.apply_lock_policies = true;
        }
        super::admin::Secret::Remove => {
            c.unlock_pin.clear();
            out.apply_lock_policies = true;
        }
        super::admin::Secret::None => {}
    }
    row(
        ui,
        p,
        tr("Ikonka"),
        Some(tr("Qulflanganda o'quvchi ekranining o'rtasida chiqadigan belgi. Keyingi qulflashda ko'rinadi.")),
        |ui| {
            icon_picker(ui, p, c, &current);
        },
    );
    persistent_lock_settings(ui, p, c, out);
}

/// Password text lives only in a masked temporary edit buffer, never in TeacherConfig.
fn lock_password_row(
    ui: &mut egui::Ui,
    p: &Palette,
    key: &str,
    password: &mut Option<vimora_core::PasswordVerifier>,
) -> bool {
    let id = egui::Id::new(("persistent-lock-password", key));
    let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add(
            ui_kit::password_field(&mut text)
                .hint_text(tr("Parol: 1–256 UTF-8 bayt"))
                .desired_width(220.0),
        );
        ui.add_enabled_ui((1..=256).contains(&text.len()), |ui| {
            if ui_kit::button(ui, None, tr("Saqlash"), Kind::Primary).clicked() {
                match vimora_core::PasswordVerifier::new(&text) {
                    Ok(verifier) => {
                        *password = Some(verifier);
                        changed = true;
                        text.clear();
                    }
                    Err(_) => {
                        ui.label(RichText::new(tr("Parolni saqlab bo'lmadi.")).color(p.warning));
                    }
                }
            }
        });
        if ui_kit::button(ui, None, tr("Bekor qilish"), Kind::Ghost).clicked() {
            text.clear();
        }
    });
    if password.is_some() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Parol o'rnatilgan")).color(p.success));
            if ui_kit::button(ui, None, tr("Parolni tiklash"), Kind::Outline).clicked() {
                *password = None;
                text.clear();
                changed = true;
            }
        });
    }
    ui.data_mut(|d| d.insert_temp(id, text));
    changed
}

fn persistent_lock_settings(
    ui: &mut egui::Ui,
    p: &Palette,
    c: &mut TeacherConfig,
    out: &mut SettingsOut,
) {
    ui.add_space(16.0);
    ui.label(RichText::new(tr("Doimiy qulf paroli")).color(p.strong));
    ui.label(RichText::new(tr("Parol faqat doimiy qulf uchun. Shaxsiy parol yoki eski shaxsiy PIN umumiy paroldan ustun. Tiklash umumiy parol yoki eski PINga qaytaradi.")).size(12.0).color(p.muted));
    if lock_password_row(ui, p, "global", &mut c.lock_password) {
        out.apply_lock_policies = true;
    }
    ui.add_space(12.0);
    ui.label(RichText::new(tr("Kompyuterning yuklanish qulfi")).color(p.strong));
    ui.label(RichText::new(tr("Faqat operatsion tizim qayta yuklanganda qulflaydi; dastur yoki xizmat qayta ishga tushishi emas. O'chirish joriy qulfni ochmaydi. Saqlangan siyosatni yuborish uchun QO'LLASH tugmasini bosing.")).size(12.0).color(p.muted));
    let mut keys: std::collections::BTreeSet<String> = c.known.keys().cloned().collect();
    keys.extend(c.known_pcs.keys().cloned());
    keys.extend(c.student_lock_on_boot.keys().cloned());
    keys.extend(c.student_lock_passwords.keys().cloned());
    let keys: Vec<_> = keys.into_iter().collect();
    if !keys.is_empty() {
        let selected_id = egui::Id::new("lock-policy-pc");
        let mut selected: String = ui
            .data(|d| d.get_temp(selected_id))
            .unwrap_or_else(|| keys[0].clone());
        if !keys.contains(&selected) {
            selected = keys[0].clone();
        }
        let labels: Vec<_> = keys
            .iter()
            .map(|key| {
                let name = c
                    .aliases
                    .get(key)
                    .or_else(|| c.known.get(key))
                    .unwrap_or(key);
                (key.clone(), format!("{name} ({key})"))
            })
            .collect();
        let items: Vec<_> = labels
            .iter()
            .enumerate()
            .map(|(index, (_, label))| (index, label.as_str()))
            .collect();
        let mut index = keys.iter().position(|key| key == &selected).unwrap_or(0);
        dropdown(ui, p, "lock-policy-computer", &mut index, &items);
        selected = keys[index].clone();
        ui.data_mut(|d| d.insert_temp(selected_id, selected.clone()));
        ui.label(tr("Shaxsiy doimiy qulf paroli"));
        let mut password = c.student_lock_passwords.get(&selected).cloned();
        if lock_password_row(ui, p, &selected, &mut password) {
            if let Some(password) = password {
                c.student_lock_passwords.insert(selected.clone(), password);
                // Saving a new password replaces, rather than hides, the old PIN override.
                c.student_unlock_pins.remove(&selected);
            } else {
                c.student_lock_passwords.remove(&selected);
            }
            out.apply_lock_policies = true;
        }
        let mut enabled = c
            .student_lock_on_boot
            .get(&selected)
            .copied()
            .unwrap_or(false);
        let usable = c.persistent_lock_of(&selected).is_some();
        row(ui, p, tr("Har bir OS yuklanishida qulflash"), None, |ui| {
            ui.add_enabled_ui(usable || enabled, |ui| {
                if ui_kit::toggle(ui, &mut enabled).changed() {
                    c.student_lock_on_boot.insert(selected.clone(), enabled);
                }
            });
        });
        if !usable {
            ui.label(
                RichText::new(tr(
                    "Yuklanish qulfini yoqish uchun yaroqli parol yoki PIN kerak.",
                ))
                .size(12.0)
                .color(p.warning),
            );
        }
    }
    if ui_kit::button(
        ui,
        Some(icons::CHECK),
        tr("Qulflash siyosatini qo'llash"),
        Kind::Primary,
    )
    .clicked()
    {
        out.apply_lock_policies = true;
    }
    ui.label(RichText::new(tr("Ulanmagan kompyuterlarga qo'llanmaydi: ulangach qayta qo'llang. Yuborilgan so'rov qo'llab-quvvatlash yoki bajarilish tasdig'i emas.")).size(12.0).color(p.warning));
}

/// A field showing the chosen icon; a click opens the gallery (like a colour picker).
fn icon_picker(ui: &mut egui::Ui, p: &Palette, c: &mut TeacherConfig, current: &str) {
    const W: f32 = 220.0;
    let popup_id = egui::Id::new("lock-icon-picker");
    let open = ui.memory(|m| m.is_popup_open(popup_id));
    let (r, resp) = ui.allocate_exact_size(vec2(W, ui_kit::CONTROL_H), Sense::click());
    ui.painter().rect(
        r,
        Rounding::ZERO,
        if resp.hovered() || open {
            p.hover
        } else {
            p.sunken
        },
        Stroke::new(1.0_f32, if open { p.accent } else { p.line_strong }),
    );
    let name = LOCK_ICONS
        .iter()
        .find(|(g, _)| *g == current)
        .map_or("", |(_, n)| *n);
    ui.painter().text(
        pos2(r.left() + 20.0, r.center().y),
        Align2::CENTER_CENTER,
        current,
        FontId::proportional(18.0),
        p.accent_ink,
    );
    ui.painter().text(
        pos2(r.left() + 40.0, r.center().y),
        Align2::LEFT_CENTER,
        tr(name),
        FontId::new(13.5, ui_kit::medium()),
        p.strong,
    );
    ui.painter().text(
        pos2(r.right() - 18.0, r.center().y),
        Align2::CENTER_CENTER,
        if open {
            icons::CHEVRON_UP
        } else {
            icons::CHEVRON_DOWN
        },
        FontId::proportional(15.0),
        if open { p.accent_ink } else { p.muted },
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    if !open {
        return;
    }
    let rect = ui_kit::arrow_popup_at(
        ui.ctx(),
        egui::Id::new("lock-icon-gallery"),
        resp.rect,
        resp.rect.center().x,
        true,
        true,
        |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for row in LOCK_ICONS.chunks(5) {
                ui.horizontal(|ui| {
                    for (glyph, name) in row {
                        let on = current == *glyph;
                        let (ir, iresp) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::click());
                        ui.painter().rect(
                            ir,
                            Rounding::ZERO,
                            if on {
                                p.card
                            } else if iresp.hovered() {
                                p.hover
                            } else {
                                p.sunken
                            },
                            Stroke::new(
                                1.0_f32,
                                if on {
                                    p.accent
                                } else if iresp.hovered() {
                                    p.line_strong
                                } else {
                                    p.line
                                },
                            ),
                        );
                        ui.painter().text(
                            ir.center(),
                            Align2::CENTER_CENTER,
                            *glyph,
                            FontId::proportional(20.0),
                            if on { p.accent_ink } else { p.muted },
                        );
                        if iresp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if iresp.tip(tr(name)).clicked() {
                            c.lock_icon = if *glyph == LOCK_ICONS[0].0 {
                                String::new()
                            } else {
                                glyph.to_string()
                            };
                            ui.memory_mut(|m| m.close_popup());
                        }
                    }
                });
            }
        },
    );
    let out = ui.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|pos| !rect.contains(pos) && !resp.rect.contains(pos))
    });
    if out || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        ui.memory_mut(|m| m.close_popup());
    }
}

fn updates(
    ui: &mut egui::Ui,
    p: &Palette,
    c: &mut TeacherConfig,
    cx: &SettingsCtx<'_>,
    out: &mut SettingsOut,
) {
    // Status card: what's installed, what's available, one action.
    let w = ui.available_width();
    ui_kit::card(p, false, false).fill(p.bg).show(ui, |ui| {
        ui.set_width(w - 26.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        ui.horizontal(|ui| {
            let (ic, col, line) = match &cx.phase {
                Phase::Idle => (
                    icons::CLOUD_DOWNLOAD,
                    p.muted,
                    tr("Hali tekshirilmagan").to_string(),
                ),
                Phase::Checking => (
                    icons::REFRESH_CW,
                    p.muted,
                    tr("Tekshirilmoqda…").to_string(),
                ),
                Phase::UpToDate => (
                    icons::BADGE_CHECK,
                    p.success,
                    tr("Eng so'nggi versiya o'rnatilgan").to_string(),
                ),
                Phase::Available(r) => (
                    icons::CIRCLE_ARROW_UP,
                    p.accent_ink,
                    tf!("Yangi versiya mavjud: {v}", v = format!("v{}", r.version)),
                ),
                Phase::Downloading {
                    version,
                    done,
                    total,
                    speed,
                } => (
                    icons::CLOUD_DOWNLOAD,
                    p.accent_ink,
                    download_line(version, *done, *total, *speed),
                ),
                Phase::Verifying(v) => (
                    icons::SHIELD_CHECK,
                    p.accent_ink,
                    tf!("{v} yuklab olindi, fayl tekshirilmoqda (SHA-256)…", v = v),
                ),
                Phase::Installing(v) => (
                    icons::PACKAGE_CHECK,
                    p.accent_ink,
                    if cfg!(windows) {
                        tf!("{v} o'rnatilmoqda: dastur yopiladi va o'zi qayta ochiladi", v = v)
                    } else {
                        tf!("{v} o'rnatilmoqda: parol oynasi chiqsa, parolingizni kiriting", v = v)
                    },
                ),
                Phase::Installed(v) => (
                    icons::BADGE_CHECK,
                    p.success,
                    tf!("{v} o'rnatildi — qayta ishga tushiring", v = v),
                ),
                Phase::Failed(e) => (
                    icons::TRIANGLE_ALERT,
                    p.warning,
                    {
                        // Plain words, not the raw network error.
                        let why = if e.contains("403") || e.contains("429") {
                            tr("GitHub hozir so'rovni qabul qilmadi. Birozdan keyin qayta urinib ko'ring.")
                        } else {
                            tr("Internet bilan aloqa yo'q yoki GitHub javob bermadi.")
                        };
                        format!("{}. {why}", tr("Tekshirib bo'lmadi"))
                    },
                ),
            };
            ui.add_space(2.0);
            ui.label(RichText::new(ic).size(34.0).color(col));
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(tf!("VIMORA {v}", v = format!("v{}", vimora_update::current())))
                        .family(ui_kit::bold())
                        .size(15.0)
                        .color(p.strong),
                );
                ui.label(RichText::new(line).size(12.5).color(col));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| match &cx.phase {
                Phase::Available(r) => {
                    if ui_kit::primary_button(
                        ui,
                        icons::DOWNLOAD,
                        &tf!("{v} ni o'rnatish", v = format!("v{}", r.version)),
                    )
                    .clicked()
                    {
                        out.install_update = true;
                    }
                }
                Phase::Installed(_) => {
                    if ui_kit::primary_button(ui, icons::ROTATE_CCW, tr("Qayta ishga tushirish"))
                        .clicked()
                    {
                        out.restart = true;
                    }
                }
                Phase::Checking
                | Phase::Downloading { .. }
                | Phase::Verifying(_)
                | Phase::Installing(_) => {
                    ui.spinner();
                }
                _ => {
                    if ui_kit::button(ui, Some(icons::REFRESH_CW), tr("Tekshirish"), Kind::Outline)
                        .clicked()
                    {
                        out.check_update = true;
                    }
                }
            });
        });
        // Three steps, so it is always clear what happens now and what comes next.
        let step = match &cx.phase {
            Phase::Downloading { .. } => Some(0),
            Phase::Verifying(_) => Some(1),
            Phase::Installing(_) => Some(2),
            Phase::Installed(_) => Some(3),
            _ => None,
        };
        if let Some(step) = step {
            ui.add_space(4.0);
            let frac = match &cx.phase {
                Phase::Downloading { done, total, .. } if *total > 0 => {
                    *done as f32 / *total as f32 * 0.8
                }
                Phase::Downloading { .. } => 0.0,
                Phase::Verifying(_) => 0.85,
                Phase::Installing(_) => 0.92,
                _ => 1.0,
            };
            ui.add(
                egui::ProgressBar::new(frac)
                    .desired_height(6.0)
                    .fill(p.accent)
                    .animate(step < 3),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                for (i, name) in [tr("step|Yuklab olish"), tr("step|Tekshirish"), tr("step|O'rnatish")]
                    .into_iter()
                    .enumerate()
                {
                    let (ic, col) = if i < step {
                        (icons::CIRCLE_CHECK, p.success)
                    } else if i == step {
                        (icons::REFRESH_CW, p.accent_ink)
                    } else {
                        (icons::CIRCLE_DOT, p.faint)
                    };
                    ui.label(RichText::new(with_icon(ic, name)).size(12.0).color(col));
                }
            });
        }
    });
    ui.add_space(8.0);
    row(
        ui,
        p,
        tr("Avtomatik tekshirish"),
        Some(tr("O'qituvchi ishga tushganda va har 6 soatda GitHub'dan yangi versiyani tekshiradi. Yangilanish faqat siz \"O'rnatish\" tugmasini bosganingizda o'rnatiladi.")),
        |ui| {
            ui_kit::toggle(ui, &mut c.check_updates);
        },
    );
    row(ui, p, tr("Relizlar sahifasi"), None, |ui| {
        if ui_kit::button(ui, Some(icons::EXTERNAL_LINK), "GitHub", Kind::Outline).clicked() {
            config::open(vimora_update::RELEASES_PAGE);
        }
    });
}

fn about(ui: &mut egui::Ui, p: &Palette) {
    ui.add_space(6.0);
    // The mark and the name, the version under it, the source on the right.
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 84.0), Sense::hover());
    let logo = Rect::from_min_size(r.min, vec2(84.0, 84.0));
    ui_kit::logo(ui.painter(), logo);
    ui.painter().text(
        pos2(logo.right() + 18.0, r.top() + 22.0),
        Align2::LEFT_CENTER,
        vimora_ui::PRODUCT_NAME_UPPER,
        FontId::new(18.0, ui_kit::brand()),
        p.strong,
    );
    ui.painter().text(
        pos2(logo.right() + 18.0, r.top() + 52.0),
        Align2::LEFT_CENTER,
        tf!("Versiya {v}", v = format!("v{}", vimora_update::current())),
        FontId::new(13.0, ui_kit::mono()),
        p.accent_ink,
    );
    ui.painter().text(
        pos2(logo.right() + 18.0, r.top() + 72.0),
        Align2::LEFT_CENTER,
        tr("Ochiq manbali sinf boshqaruvi · MIT"),
        FontId::proportional(12.5),
        p.muted,
    );
    ui.add_space(8.0);
}

fn about_rows(ui: &mut egui::Ui, p: &Palette, cx: &SettingsCtx<'_>) {
    row(ui, p, tr("O'qituvchi identifikatori"), Some(tr("VIMORA o'rnatilgan kompyuterlar tarmoqda o'zi paydo bo'ladi. Har bir kompyuter birinchi ulangan o'qituvchini eslab qoladi va faqat unga bo'ysunadi. Kompyuterni o'qituvchidan olib tashlasangiz, uni boshqa o'qituvchi ulab olishi mumkin.")), |ui| {
        ui.label(
            RichText::new(cx.fingerprint)
                .family(ui_kit::mono())
                .size(14.0)
                .color(p.strong),
        );
    });
    row(
        ui,
        p,
        tr("Sozlamalar papkasi"),
        Some(tr("server.json (sozlamalar) va identity.key (o'qituvchi kaliti) shu yerda. identity.key yo'qolsa, kompyuterlarni qaytadan bog'lash kerak bo'ladi.")),
        |ui| {
            if ui_kit::button(ui, Some(icons::FOLDER), tr("Ochish"), Kind::Outline).clicked() {
                if let Some(d) = config::dir() {
                    config::open(&d.to_string_lossy());
                }
            }
        },
    );
    row(ui, p, tr("Open log folder"), None, |ui| {
        if ui_kit::button(ui, Some(icons::FOLDER), tr("Ochish"), Kind::Outline).clicked() {
            if let Some(path) = crate::logfile::path() {
                if let Some(dir) = path.parent() {
                    config::open(&dir.to_string_lossy());
                }
            }
        }
    });
    row(ui, p, tr("Manba kodi"), None, |ui| {
        if ui_kit::button(ui, Some(icons::GITHUB), "GitHub", Kind::Outline).clicked() {
            config::open(vimora_update::PROJECT_PAGE);
        }
    });
}

/// "3.2 / 9.1 MB · 1.4 MB/s · 5 s left".
pub(super) fn download_line(version: &str, done: u64, total: u64, speed: u64) -> String {
    let mb = |b: u64| b as f64 / 1_048_576.0;
    let mut s = tf!(
        "{v} yuklab olinmoqda: {d} / {t} MB",
        v = version,
        d = format!("{:.1}", mb(done)),
        t = format!("{:.1}", mb(total))
    );
    if speed > 0 {
        s += &format!(" · {:.1} MB/s", mb(speed));
        if total > done {
            let left = (total - done) / speed.max(1);
            s += &format!(" · {}", tf!("{n} s qoldi", n = left + 1));
        }
    }
    s
}
