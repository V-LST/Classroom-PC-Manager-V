//! `vimora-student setup-wizard <installer>`: Vimora's own setup window, started by the
//! Windows installer instead of its plain pages.
//!
//! Language (with flags) → teacher or student → it runs the installer silently with those
//! choices and shows the progress. Nothing else is asked: the program starts by itself.
//!
//! Exit code: 0 installed, 1 closed by the user, 2 no window could be opened (the installer then
//! shows its own pages). A window is tried with OpenGL first, then Direct3D / Vulkan, each in a
//! process of its own (a failed graphics start can't be retried inside one process).

use crate::smallwin;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke};
use std::process::{Child, Command};
use vimora_ui::{icons, Kind, Lang};

const SIZE: [f32; 2] = [640.0, 380.0];
/// Exit code of a window process whose graphics could not start.
const NO_WINDOW: i32 = 3;

pub fn run(installer: String) -> anyhow::Result<()> {
    // The window process itself.
    if std::env::var_os("VIMORA_WIZARD_WINDOW").is_some() {
        let code = match window(installer) {
            Ok(code) => code,
            Err(_) => NO_WINDOW,
        };
        std::process::exit(code);
    }
    let me = std::env::current_exe()?;
    for renderer in ["glow", "wgpu"] {
        let code = Command::new(&me)
            .args(["setup-wizard", &installer])
            .env("VIMORA_WIZARD_WINDOW", "1")
            .env("VIMORA_RENDERER", renderer)
            .status()
            .ok()
            .and_then(|s| s.code())
            .unwrap_or(NO_WINDOW);
        if code != NO_WINDOW {
            std::process::exit(code);
        }
    }
    std::process::exit(2);
}

/// The window's few texts in the two supported languages.
fn t(l: Lang, key: &str) -> &'static str {
    match (key, l.supported()) {
        ("lang", _) => "Language · Язык",
        ("who", Lang::Ru) => "Какую программу установить?",
        ("who", _) => "Which program?",
        ("teacher", Lang::Ru) => "Учитель",
        ("teacher", _) => "Teacher",
        ("teacher_d", Lang::Ru) => "Управление классом",
        ("teacher_d", _) => "Runs the classroom",
        ("student", Lang::Ru) => "Ученик",
        ("student", _) => "Student",
        ("student_d", Lang::Ru) => "Компьютер в классе",
        ("student_d", _) => "A classroom computer",
        ("back", Lang::Ru) => "Назад",
        ("back", _) => "Back",
        ("installing", Lang::Ru) => "Установка…",
        ("installing", _) => "Installing…",
        ("step_start", Lang::Ru) => "Подготовка…",
        ("step_start", _) => "Preparing…",
        ("step_files", Lang::Ru) => "Установка файлов…",
        ("step_files", _) => "Installing files…",
        ("step_setup", Lang::Ru) => "Настройка…",
        ("step_setup", _) => "Setting up…",
        ("step_done", Lang::Ru) => "Завершение…",
        ("step_done", _) => "Finishing…",
        ("done", Lang::Ru) => "Готово",
        ("done", _) => "Done",
        ("done_d", Lang::Ru) => "Classroom PC manager установлен и запущен.",
        ("done_d", _) => "Classroom PC manager is installed and running.",
        ("close", Lang::Ru) => "Закрыть",
        ("close", _) => "Close",
        ("failed", Lang::Ru) => "Не удалось установить",
        ("failed", _) => "Could not install",
        ("retry", Lang::Ru) => "Повторить",
        ("retry", _) => "Try again",
        ("next", Lang::Ru) => "Далее",
        ("next", _) => "Next",
        ("install", Lang::Ru) => "Установить",
        ("install", _) => "Install",
        ("s_lang", Lang::Ru) => "Язык",
        ("s_lang", _) => "Language",
        ("s_role", Lang::Ru) => "Программа",
        ("s_role", _) => "Program",
        ("s_install", Lang::Ru) => "Установка",
        ("s_install", _) => "Install",
        _ => "",
    }
}

enum Step {
    Language,
    Role,
    Installing(Child, bool),
    Done,
    Failed(bool),
}

struct Wizard {
    installer: String,
    lang: Lang,
    /// Chosen program: Some(true) teacher, Some(false) student.
    role: Option<bool>,
    step: Step,
    exit: i32,
}

fn window(installer: String) -> anyhow::Result<i32> {
    let code = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(1));
    let code2 = code.clone();
    eframe::run_native(
        "vimora-setup",
        smallwin::options("vimora-setup", SIZE, None),
        Box::new(move |cc| {
            smallwin::style(&cc.egui_ctx);
            let mut w = Wizard {
                installer,
                lang: Lang::Ru,
                role: Some(false),
                step: Step::Language,
                exit: 1,
            };
            // Dev aid (screenshots): VIMORA_WIZARD_STEP=role|done.
            match std::env::var("VIMORA_WIZARD_STEP").as_deref() {
                Ok("role") => {
                    w.step = Step::Role;
                    w.role = Some(false);
                }
                Ok("done") => w.step = Step::Done,
                _ => {}
            }
            Ok(Box::new(Exit(w, code2)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(code.load(std::sync::atomic::Ordering::Relaxed))
}

/// Hands the exit code out of the window when it closes.
struct Exit(Wizard, std::sync::Arc<std::sync::atomic::AtomicI32>);

impl eframe::App for Exit {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.0.update(ctx, frame);
        self.1
            .store(self.0.exit, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Wizard {
    fn start(&mut self, teacher: bool) {
        // The last install's step file must not pass for this one.
        if let Some(dir) = std::env::var_os("ProgramData") {
            let _ = std::fs::remove_file(
                std::path::Path::new(&dir)
                    .join("Vimora")
                    .join("updates")
                    .join("install-step.txt"),
            );
        }
        let role = if teacher { "teacher" } else { "student" };
        let comp = if teacher { "teacher" } else { "agent" };
        let child = Command::new(&self.installer)
            .args([
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                &format!("/TYPE={role}"),
                &format!("/COMPONENTS={comp}"),
                &format!("/LANG={}", self.lang.code()),
                "/LAUNCH",
            ])
            .spawn();
        self.step = match child {
            Ok(c) => Step::Installing(c, teacher),
            Err(_) => Step::Failed(teacher),
        };
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        smallwin::screenshot(ctx);
        let busy = matches!(self.step, Step::Installing(..));
        if smallwin::title_bar(ctx, vimora_ui::PRODUCT_NAME) && !busy {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // The installer finished?
        if let Step::Installing(child, teacher) = &mut self.step {
            let teacher = *teacher;
            match child.try_wait() {
                Ok(Some(st)) if st.success() => {
                    self.exit = 0;
                    self.step = Step::Done;
                }
                Ok(Some(_)) | Err(_) => self.step = Step::Failed(teacher),
                Ok(None) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            }
        }
        let p = vimora_ui::palette(ctx);
        let l = self.lang;
        let step_no = match self.step {
            Step::Language => 0,
            Step::Role => 1,
            _ => 2,
        };

        // Left: the steps.
        egui::SidePanel::left("steps")
            .exact_width(170.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::same(20.0)),
            )
            .show(ctx, |ui| {
                ui.add_space(4.0);
                for (i, key) in ["s_lang", "s_role", "s_install"].into_iter().enumerate() {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
                    let (ink, num_fill, num_ink) = match i.cmp(&step_no) {
                        std::cmp::Ordering::Less => (p.muted, p.accent, p.invert_fg),
                        std::cmp::Ordering::Equal => (p.strong, p.accent, p.invert_fg),
                        std::cmp::Ordering::Greater => (p.faint, p.sunken, p.faint),
                    };
                    let dot = Rect::from_center_size(
                        pos2(r.left() + 11.0, r.center().y),
                        vec2(22.0, 22.0),
                    );
                    ui.painter().rect_filled(dot, 0.0, num_fill);
                    ui.painter().text(
                        dot.center(),
                        Align2::CENTER_CENTER,
                        if i < step_no {
                            icons::CHECK.to_string()
                        } else {
                            (i + 1).to_string()
                        },
                        if i < step_no {
                            FontId::proportional(12.0)
                        } else {
                            FontId::new(12.0, vimora_ui::mono_bold())
                        },
                        num_ink,
                    );
                    ui.painter().text(
                        pos2(dot.right() + 12.0, r.center().y),
                        Align2::LEFT_CENTER,
                        t(l, key),
                        FontId::new(13.5, vimora_ui::bold()),
                        ink,
                    );
                    ui.add_space(6.0);
                }
            });

        // Bottom: back / next.
        egui::TopBottomPanel::bottom("nav")
            .exact_height(56.0)
            .frame(
                egui::Frame::none()
                    .fill(p.bg)
                    .inner_margin(egui::Margin::symmetric(20.0, 11.0)),
            )
            .show(ctx, |ui| {
                let r = ui.max_rect();
                ui.painter()
                    .hline(r.x_range(), r.top() - 11.0, Stroke::new(1.0_f32, p.line));
                ui.horizontal(|ui| match &self.step {
                    Step::Language => {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if vimora_ui::button(
                                ui,
                                Some(icons::CHEVRON_RIGHT),
                                t(l, "next"),
                                Kind::Primary,
                            )
                            .clicked()
                            {
                                self.step = Step::Role;
                            }
                        });
                    }
                    Step::Role => {
                        if vimora_ui::button(
                            ui,
                            Some(icons::CHEVRON_LEFT),
                            t(l, "back"),
                            Kind::Outline,
                        )
                        .clicked()
                        {
                            self.step = Step::Language;
                        }
                        let role = self.role;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_enabled_ui(role.is_some(), |ui| {
                                if vimora_ui::button(
                                    ui,
                                    Some(icons::DOWNLOAD),
                                    t(l, "install"),
                                    Kind::Primary,
                                )
                                .clicked()
                                {
                                    if let Some(teacher) = role {
                                        self.start(teacher);
                                    }
                                }
                            });
                        });
                    }
                    Step::Installing(..) => {}
                    Step::Done => {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if vimora_ui::button(
                                ui,
                                Some(icons::CHECK),
                                t(l, "close"),
                                Kind::Primary,
                            )
                            .clicked()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    }
                    Step::Failed(teacher) => {
                        let teacher = *teacher;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if vimora_ui::button(
                                ui,
                                Some(icons::REFRESH_CW),
                                t(l, "retry"),
                                Kind::Primary,
                            )
                            .clicked()
                            {
                                self.start(teacher);
                            }
                        });
                    }
                });
            });

        // The step itself.
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.bg)
                    .inner_margin(egui::Margin::symmetric(26.0, 22.0)),
            )
            .show(ctx, |ui| match &self.step {
                Step::Language => {
                    heading(ui, &p, t(l, "lang"));
                    for lang in Lang::ALL {
                        let name = lang.native_name();
                        let picked = self.lang == lang;
                        if choice(
                            ui,
                            &p,
                            picked,
                            |painter, r| flag(painter, r, lang),
                            name,
                            None,
                            44.0,
                        ) {
                            self.lang = lang;
                        }
                        ui.add_space(6.0);
                    }
                }
                Step::Role => {
                    heading(ui, &p, t(l, "who"));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let w = (ui.available_width() - 10.0) / 2.0;
                        for (teacher, icon) in
                            [(true, icons::GRADUATION_CAP), (false, icons::MONITOR)]
                        {
                            let (name, desc) = if teacher {
                                (t(l, "teacher"), t(l, "teacher_d"))
                            } else {
                                (t(l, "student"), t(l, "student_d"))
                            };
                            if role_card(ui, &p, w, self.role == Some(teacher), icon, name, desc) {
                                self.role = Some(teacher);
                            }
                        }
                    });
                }
                Step::Installing(..) => {
                    ui.add_space(56.0);
                    ui.vertical_centered(|ui| {
                        ui.label(vimora_ui::icon(icons::DOWNLOAD, 34.0, p.accent));
                        ui.add_space(12.0);
                        ui.label(
                            egui::RichText::new(t(l, "installing"))
                                .family(vimora_ui::bold())
                                .size(15.0)
                                .color(p.strong),
                        );
                    });
                    ui.add_space(22.0);
                    // Where the installer is (it writes its step into a small file): always a
                    // bar that moves, never a frozen window.
                    let (pct, key) = match install_step().as_deref() {
                        Some("files") => (0.35, "step_files"),
                        Some("restart") | Some("setup") => (0.7, "step_setup"),
                        Some("done") => (0.95, "step_done"),
                        _ => (0.12, "step_start"),
                    };
                    let (row, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                    // Creeps on between steps so the bar never stands still.
                    let t_s = ctx.input(|i| i.time) as f32;
                    let creep = (t_s * 0.02).fract() * 0.1;
                    let shown = (pct + creep).min(0.97) * 100.0;
                    let _ = key;
                    vimora_ui::progress(ui, row, vimora_ui::Progress::Percent(shown));
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(t(l, key)).size(12.5).color(p.muted));
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Step::Done => {
                    ui.add_space(50.0);
                    ui.vertical_centered(|ui| {
                        ui.label(vimora_ui::icon(icons::CIRCLE_CHECK, 40.0, p.accent));
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new(t(l, "done"))
                                .family(vimora_ui::bold())
                                .size(18.0)
                                .color(p.strong),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(t(l, "done_d"))
                                .size(12.5)
                                .color(p.muted),
                        );
                    });
                }
                Step::Failed(_) => {
                    ui.add_space(56.0);
                    ui.vertical_centered(|ui| {
                        ui.label(vimora_ui::icon(icons::TRIANGLE_ALERT, 38.0, p.danger));
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new(t(l, "failed"))
                                .family(vimora_ui::bold())
                                .size(16.0)
                                .color(p.strong),
                        );
                    });
                }
            });
    }
}

/// The step the installer wrote last (`install-step.txt` in the service's update folder).
fn install_step() -> Option<String> {
    let dir = std::env::var_os("ProgramData")?;
    std::fs::read_to_string(
        std::path::Path::new(&dir)
            .join("Vimora")
            .join("updates")
            .join("install-step.txt"),
    )
    .ok()
    .map(|s| s.trim().to_string())
}

fn heading(ui: &mut egui::Ui, p: &vimora_ui::Palette, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .family(vimora_ui::bold())
            .size(15.0)
            .color(p.strong),
    );
    ui.add_space(12.0);
}

/// One clickable row: a picture on the left (a flag), a title. The chosen one: accent border and
/// a check mark.
fn choice(
    ui: &mut egui::Ui,
    p: &vimora_ui::Palette,
    picked: bool,
    picture: impl FnOnce(&egui::Painter, Rect),
    title: &str,
    _desc: Option<&str>,
    h: f32,
) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let hover = resp.hovered();
    ui.painter().rect(
        r,
        0.0,
        if picked || hover { p.card } else { p.bg },
        Stroke::new(
            1.0_f32,
            if picked {
                p.accent
            } else if hover {
                p.line_strong
            } else {
                p.line
            },
        ),
    );
    let pic = Rect::from_center_size(pos2(r.left() + 30.0, r.center().y), vec2(30.0, 20.0));
    picture(ui.painter(), pic);
    ui.painter().text(
        pos2(r.left() + 58.0, r.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::new(13.5, vimora_ui::bold()),
        if picked { p.strong } else { p.text },
    );
    if picked {
        ui.painter().text(
            pos2(r.right() - 18.0, r.center().y),
            Align2::CENTER_CENTER,
            icons::CHECK,
            FontId::proportional(15.0),
            p.accent,
        );
    }
    if hover {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// One of the two programs: icon, name, a short line. The chosen one: accent border and a check.
fn role_card(
    ui: &mut egui::Ui,
    p: &vimora_ui::Palette,
    w: f32,
    picked: bool,
    icon: &str,
    name: &str,
    desc: &str,
) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 132.0), Sense::click());
    let hover = resp.hovered();
    ui.painter().rect(
        r,
        0.0,
        if picked || hover { p.card } else { p.bg },
        Stroke::new(
            1.0_f32,
            if picked {
                p.accent
            } else if hover {
                p.line_strong
            } else {
                p.line
            },
        ),
    );
    ui.painter().text(
        pos2(r.left() + 18.0, r.top() + 30.0),
        Align2::LEFT_CENTER,
        icon,
        FontId::proportional(24.0),
        if picked { p.accent } else { p.muted },
    );
    ui.painter().text(
        pos2(r.left() + 18.0, r.top() + 74.0),
        Align2::LEFT_CENTER,
        name,
        FontId::new(15.0, vimora_ui::bold()),
        p.strong,
    );
    ui.painter().text(
        pos2(r.left() + 18.0, r.top() + 98.0),
        Align2::LEFT_CENTER,
        desc,
        FontId::proportional(12.5),
        p.muted,
    );
    if picked {
        ui.painter().text(
            pos2(r.right() - 18.0, r.top() + 22.0),
            Align2::CENTER_CENTER,
            icons::CHECK,
            FontId::proportional(15.0),
            p.accent,
        );
    }
    if hover {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// The two flags, drawn (no image files): Russia and United Kingdom.
fn flag(painter: &egui::Painter, r: Rect, lang: Lang) {
    let painter = painter.with_clip_rect(r);
    let band = |a: f32, b: f32, c: Color32| {
        painter.rect_filled(
            Rect::from_min_max(
                pos2(r.left(), r.top() + r.height() * a),
                pos2(r.right(), r.top() + r.height() * b),
            ),
            0.0,
            c,
        );
    };
    match lang.supported() {
        Lang::Ru => {
            band(0.0, 1.0 / 3.0, Color32::WHITE);
            band(1.0 / 3.0, 2.0 / 3.0, Color32::from_rgb(0x00, 0x39, 0xA6));
            band(2.0 / 3.0, 1.0, Color32::from_rgb(0xD5, 0x2B, 0x1E));
        }
        Lang::En | Lang::Uz => {
            let red = Color32::from_rgb(0xC8, 0x10, 0x2E);
            painter.rect_filled(r, 0.0, Color32::from_rgb(0x01, 0x21, 0x69));
            let h = r.height();
            for (a, b) in [
                (r.left_top(), r.right_bottom()),
                (r.left_bottom(), r.right_top()),
            ] {
                painter.line_segment([a, b], Stroke::new(h * 0.2, Color32::WHITE));
                painter.line_segment([a, b], Stroke::new(h * 0.07, red));
            }
            painter.line_segment(
                [pos2(r.center().x, r.top()), pos2(r.center().x, r.bottom())],
                Stroke::new(h * 0.33, Color32::WHITE),
            );
            painter.line_segment(
                [pos2(r.left(), r.center().y), pos2(r.right(), r.center().y)],
                Stroke::new(h * 0.33, Color32::WHITE),
            );
            painter.line_segment(
                [pos2(r.center().x, r.top()), pos2(r.center().x, r.bottom())],
                Stroke::new(h * 0.2, red),
            );
            painter.line_segment(
                [pos2(r.left(), r.center().y), pos2(r.right(), r.center().y)],
                Stroke::new(h * 0.2, red),
            );
        }
    }
    painter.rect_stroke(r, 0.0, Stroke::new(1.0_f32, Color32::from_black_alpha(40)));
}
