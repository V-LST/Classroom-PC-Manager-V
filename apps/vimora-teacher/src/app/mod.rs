//! Teacher UI.
//!
//! Layout: top navbar (logo · action strip · tools · status), room tabs row,
//! then a full-width grid of student cards. No sidebar.

mod admin;
mod applock;
mod explorer;
mod favorites;
mod forms;
mod grid;
mod lesson;
mod lesson_extra;
mod machine;
mod model;
mod navbar;
pub(super) mod overlay;
mod rooms;
mod selection;
mod settings;
mod viewer;

use crate::config::{self, split_list, TeacherConfig, ViewMode};
#[allow(unused_imports)]
use vimora_ui::{tf, tr};

use crate::net::{thumb_stream, Level, SharedConfig, SharedHub, Show};

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, Event, FontId, Frame, Key, Layout, Margin, Pos2,
    Rect, RichText, Rounding, Sense, Stroke, TextureHandle, TextureOptions, Vec2,
};

use std::collections::{BTreeSet, HashMap};

use std::sync::atomic::Ordering;

use std::sync::Arc;

use std::time::{Duration, Instant};

use vimora_core::{
    Command, FreezeAction, FreezeState, InputEvent, MouseButton, NetPolicy, OsUpdateMode,
    PowerAction, PrivCommand, SpecialKey, StreamConfig, StudentStatus, TeacherMsg, UpdatePolicy,
};

use forms::*;
use lesson::*;
use machine::*;
use model::*;
use selection::*;
use settings::*;
use vimora_ui::{self as ui_kit, icons, with_icon, Kind, Palette, ResponseExt, ThemeMode};

const DEFAULT_COLUMNS: u32 = 6;

/// 200%: three computers per row at most.
const MIN_COLUMNS: u32 = 3;

/// 100% (the default) is the smallest card size.
const MAX_COLUMNS: u32 = 6;

/// Card inner padding and the gap between cards.
const CARD_PAD: f32 = 6.0;

const GAP: f32 = 8.0;

pub struct TeacherApp {
    /// Notification-area icon (keeps the teacher reachable while its window is minimized).
    tray: Option<vimora_tray::Tray>,
    /// Set by the tray's "Quit": the only way to really close the teacher.
    quit: Arc<std::sync::atomic::AtomicBool>,
    tray_tip: (usize, Instant),
    hub: SharedHub,
    cfg: SharedConfig,
    show: Arc<Show>,
    updater: crate::update::Updater,
    theme: ThemeMode,
    theme_colors: ui_kit::ThemeColors,
    /// Settings changed and not written to disk yet (saved shortly after the last edit).
    settings_dirty: Option<Instant>,
    /// Last automatic save (for the "saved" hint in the settings window).
    saved_at: Option<Instant>,
    selected: BTreeSet<u64>,
    search: String,
    /// Column filters of the list view.
    list_filter: ListFilter,
    filter_counts: FilterCounts,
    room_tab: RoomTab,
    /// Rubber-band drag in progress.
    marquee: Option<Marquee>,
    /// Last clicked computer (Shift+click range start).
    anchor: Option<u64>,
    /// Previous click (for our own double-click detection).
    last_click: Option<(u64, Instant)>,
    /// Open right-click menu.
    ctx_menu: Option<CtxMenu>,
    /// egui frame number of the current frame.
    now_frame: u64,
    /// Computers in on-screen order this frame (for Shift ranges).
    visible_order: Vec<u64>,
    zoom_acc: f32,
    /// Computers to put into the room the "new room" dialog creates.
    pending_assign: Vec<String>,
    /// A file dialog running on its own thread (backup, import).
    file_job: Option<std::sync::mpsc::Receiver<FileResult>>,
    explorer: Option<explorer::Request>,
    /// Last time the window was snapped back to its fixed size.
    last_resize: Option<Instant>,
    /// A question waiting for the teacher's yes / no.
    pub(super) confirm: Option<Confirm>,
    /// Fullscreen as the teacher asked for it (the window manager's report lags behind).
    pub(super) fullscreen: bool,
    /// A fullscreen switch is half done (see `toggle_fullscreen`).
    fs_step: Option<Instant>,
    textures: HashMap<u64, (u64, TextureHandle)>,
    dialog: Option<Dialog>,
    viewer: Option<Viewer>,
    /// All online screens fitted into a dedicated fullscreen page.
    overview: Option<viewer::ScreenOverview>,
    showing: bool,
    /// A student's screen is shown to the class (see `set_relay`).
    relaying: Option<u64>,
    /// Computers whose keyboard and mouse are blocked (without the lock screen).
    input_locked: BTreeSet<u64>,
    /// The code screen that opens the program.
    applock: applock::AppLock,
    /// A report asked for in the settings (needs the computer list).
    pending_report: Option<u8>,
    /// Minute last checked by the schedule.
    sched_minute: String,
    /// Last automatic screen-history save.
    history_at: Option<Instant>,
    /// Dialog animating out after it was closed (drawn, not interactive).
    closing: Option<Dialog>,
    /// Dialog waiting for its blurred backdrop snapshot.
    pending: Option<(Dialog, Instant)>,
    want_snapshot: bool,
    backdrop: Option<TextureHandle>,
    dev_shot: bool,
    dev_open: Option<Dialog>,
    dev_priv_sent: bool,
    /// Dev aid: `VIMORA_SCREENSHOT=out.jpg` saves a screenshot of the teacher and exits.
    screenshot: Option<(String, Instant)>,
}

impl TeacherApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        hub: SharedHub,
        cfg: SharedConfig,
        show: Arc<Show>,
        updater: crate::update::Updater,
    ) -> Self {
        updater.set_ctx(cc.egui_ctx.clone());
        let theme = {
            let c = cfg.read().unwrap();
            let system_light = cc.egui_ctx.system_theme() == Some(egui::Theme::Light);
            if (c.theme_system && !system_light) || (!c.theme_system && c.dark_mode) {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            }
        };
        ui_kit::install_fonts(&cc.egui_ctx);
        cc.egui_ctx.set_zoom_factor(crate::UI_SCALE);
        let theme_colors = cfg.read().unwrap().theme_colors;
        ui_kit::apply_theme_colors(&cc.egui_ctx, theme, theme_colors);
        // We implement Ctrl +/-/0 and Ctrl+wheel ourselves (grid zoom, not UI scale).
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let quit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tray = teacher_tray(&cc.egui_ctx, quit.clone());
        let mut app = Self {
            tray,
            quit,
            tray_tip: (usize::MAX, Instant::now()),
            hub,
            cfg,
            show,
            updater,
            theme,
            theme_colors,
            settings_dirty: None,
            saved_at: None,
            selected: BTreeSet::new(),
            search: String::new(),
            list_filter: ListFilter::default(),
            filter_counts: FilterCounts::default(),
            room_tab: RoomTab::All,
            marquee: None,
            anchor: None,
            last_click: None,
            ctx_menu: None,
            now_frame: 0,
            visible_order: vec![],
            zoom_acc: 1.0,
            pending_assign: vec![],
            file_job: None,
            explorer: None,
            last_resize: None,
            confirm: None,
            fullscreen: false,
            fs_step: None,
            textures: HashMap::new(),
            dialog: None,
            viewer: None,
            overview: None,
            showing: false,
            relaying: None,
            input_locked: BTreeSet::new(),
            applock: applock::AppLock::new(false),
            pending_report: None,
            sched_minute: String::new(),
            history_at: None,
            pending: None,
            closing: None,
            want_snapshot: false,
            backdrop: None,
            dev_shot: false,
            dev_open: None,
            dev_priv_sent: false,
            screenshot: std::env::var("VIMORA_SCREENSHOT")
                .ok()
                .map(|p| (p, Instant::now())),
        };
        // Dev aid: VIMORA_FILTER=shadow starts with the "frozen" filter on (the list view).
        if std::env::var("VIMORA_FILTER").as_deref() == Ok("shadow") {
            app.list_filter.shadow = ShadowFilter::On;
        }
        {
            let mut c = app.cfg.write().unwrap();
            // Dev aid: VIMORA_PIN=1234 (nothing is saved).
            if std::env::var_os("VIMORA_PIN").is_some() {
                applock::dev_pin(&mut c);
            }
            app.applock = applock::AppLock::new(!c.app_pin_hash.is_empty());
        }
        if let Some(n) = std::env::var("VIMORA_DEMO")
            .ok()
            .and_then(|n| n.parse().ok())
        {
            app.demo_students(n);
        }
        // Dev aid: VIMORA_OPEN=net|activity|launch opens a window at start (for screenshots).
        match std::env::var("VIMORA_OPEN").as_deref() {
            Ok("scan") => app.dev_open = Some(Dialog::scan()),
            Ok("net") => app.dev_open = Some(app.net_dialog(NetTab::Domains)),
            Ok("confirm") => {
                // Dev aid: a confirmation over an open drawer (stacking test).
                app.dev_open = Some(app.net_dialog(NetTab::Domains));
                app.confirm = Some(Confirm {
                    title: tr("VIMORA o'chirilsinmi?").into(),
                    text: tf!(
                        "VIMORA \"{name}\" kompyuteridan butunlay o'chiriladi.",
                        name = "PC-1"
                    ),
                    yes: tr("O'chirish").into(),
                    no: tr("Bekor qilish").to_string(),
                    action: ConfirmAction::DeleteRoom(String::new()),
                });
            }
            Ok("net:import") => {
                // Dev aid: opens the block window and presses "import from file" (see
                // VIMORA_IMPORT_FILE).
                let mut d = app.net_dialog(NetTab::Domains);
                if let Dialog::Net { import, .. } = &mut d {
                    *import = true;
                }
                app.dev_open = Some(d);
            }
            Ok("net:apps") => app.dev_open = Some(app.net_dialog(NetTab::Apps)),
            Ok("net:devices") => app.dev_open = Some(app.net_dialog(NetTab::Devices)),
            Ok("net:cats") => {
                // An opened category with some sites picked, another one blocked whole.
                let mut d = app.net_dialog(NetTab::Domains);
                if let Dialog::Net {
                    site_cats,
                    open_cat,
                    ..
                } = &mut d
                {
                    site_cats[0].set_all(true);
                    site_cats[4].set_item("chatgpt.com", true);
                    site_cats[4].set_item("claude.ai", true);
                    *open_cat = Some(site_cats[4].id.clone());
                }
                app.dev_open = Some(d);
            }
            Ok("activity") => app.dev_open = Some(Dialog::Activity),
            Ok("jobs") => app.dev_open = Some(Dialog::Jobs),
            Ok("cast") => app.dev_open = Some(Dialog::Cast),
            Ok(s) if s.starts_with("lesson") => {
                let mut l = Lesson {
                    tab: match s.trim_start_matches("lesson").trim_start_matches(':') {
                        "attendance" => LessonTab::Attendance,
                        "poll" => LessonTab::Poll,
                        "test" => LessonTab::Test,
                        "timer" => LessonTab::Timer,
                        _ => LessonTab::Files,
                    },
                    ..Default::default()
                };
                if l.tab == LessonTab::Test {
                    l.test.def.title = tr("5-sinf, Informatika").into();
                    l.test.def.minutes = 15;
                    l.test.def.questions = vec![vimora_core::TestQuestion {
                        text: tr("Kompyuterning \"miyasi\" qaysi qism?").into(),
                        options: vec![
                            tr("Protsessor").into(),
                            tr("Monitor").into(),
                            tr("Sichqoncha").into(),
                        ],
                    }];
                    l.test.correct = vec!["0".into()];
                }
                app.dev_open = Some(Dialog::Lesson(Box::new(l)));
            }
            Ok(m @ ("machine" | "machine:procs" | "machine:apps" | "machine:security")) => {
                app.dev_open = Some(Dialog::Machine {
                    id: 1001,
                    tab: match m {
                        "machine" => MachineTab::Overview,
                        "machine:apps" => MachineTab::Apps,
                        "machine:security" => MachineTab::Security,
                        _ => MachineTab::Processes,
                    },
                    filter: String::new(),
                    sort: ProcSort::Cpu,
                    kill: None,
                    request: None,
                })
            }
            Ok("settings") => app.dev_open = Some(Dialog::Settings(SettingsTab::General)),
            Ok(s) if s.starts_with("settings:") => {
                let tab = match &s[9..] {
                    "lock" => SettingsTab::LockScreen,
                    "schedule" => SettingsTab::Schedule,
                    "reports" => SettingsTab::Reports,
                    "favorites" => SettingsTab::Favorites,
                    "access" => SettingsTab::Access,
                    "updates" | "about" => SettingsTab::Updates,
                    _ => SettingsTab::General,
                };
                app.dev_open = Some(Dialog::Settings(tab));
            }
            Ok("power") => app.dev_open = Some(Dialog::Power(PowerChoice::Shutdown)),
            Ok("room") => {
                app.dev_open = Some(Dialog::Room {
                    name: String::new(),
                    rename: None,
                })
            }
            Ok("freeze") => app.dev_open = Some(app.shadow_dialog()),
            Ok(o @ ("shadow-commit" | "shadow-settings" | "shadow" | "uwf")) => {
                let mut d = app.shadow_dialog();
                if let Dialog::Freeze { tab, .. } = &mut d {
                    *tab = match o {
                        "shadow-commit" => ShadowTab::Commit,
                        "uwf" => ShadowTab::Uwf,
                        "shadow" => ShadowTab::Protection,
                        _ => ShadowTab::Settings,
                    };
                }
                app.dev_open = Some(d);
            }
            Ok(o @ ("updates:apps" | "updates:vimora")) => {
                app.dev_open = Some(Dialog::Updates {
                    tab: if o == "updates:apps" {
                        UpdateTab::Apps
                    } else {
                        UpdateTab::Vimora
                    },
                    open: Some(1001),
                    request: None,
                });
            }
            Ok("updates") => {
                app.dev_open = Some(Dialog::Updates {
                    tab: UpdateTab::System,
                    open: Some(1001),
                    request: None,
                });
            }
            Ok("message") => {
                app.dev_open = Some(Dialog::Message {
                    text: String::new(),
                    send: false,
                })
            }
            Ok("terminal") => {
                app.dev_open = Some(Dialog::Launch {
                    web: false,
                    terminal: true,
                    shell: 0,
                    code: String::new(),
                    run: false,
                    url: String::new(),
                    program: String::new(),
                    args: String::new(),
                    bookmarks: vec![],
                    recent: vec![],
                })
            }
            Ok("launch") => {
                app.dev_open = Some(Dialog::Launch {
                    web: true,
                    terminal: false,
                    shell: 0,
                    code: String::new(),
                    run: false,
                    url: String::new(),
                    program: String::new(),
                    args: String::new(),
                    bookmarks: vec!["youtube.com".into(), "wikipedia.org".into()],
                    recent: vec!["kun.uz".into(), "google.com/search?q=dars".into()],
                })
            }
            _ => {}
        }
        app
    }

    /// Dev aid: `VIMORA_DEMO=<n>` fills the teacher with fake computers (never saved to disk).
    fn demo_students(&mut self, n: usize) {
        // Two schedule rows (Settings > Jadval).
        {
            let mut c = self.cfg.write().unwrap();
            if c.schedules.is_empty() {
                c.schedules = vec![
                    config::Schedule::default(),
                    config::Schedule {
                        on: false,
                        time: "13:00".into(),
                        days: [true, false, true, false, true, false, false],
                        action: 1,
                    },
                ];
            }
        }
        // Files kept across restarts (Muzlatish).
        {
            let mut c = self.cfg.write().unwrap();
            if c.persistent_folders.is_empty() {
                c.persistent_folders =
                    "D:\\Darslar\nC:\\Users\\Public\\Desktop\\dars.pptx\nC:\\Loyihalar".into();
            }
        }
        // New computers waiting to be added ("Skanerlash").
        {
            let mut h = self.hub.lock().unwrap();
            for (i, name) in ["PC-21", "PC-22", "Lab-Noutbuk"].into_iter().enumerate() {
                let info = vimora_core::StudentInfo {
                    hostname: name.into(),
                    username: "student".into(),
                    os: "windows".into(),
                    display_name: None,
                    machine_id: format!("demo-new-{i}"),
                };
                let ip = std::net::IpAddr::from([192, 168, 1, 60 + i as u8]);
                let now = std::time::Instant::now();
                // Later than now, so the states are still on show when the drawer is up.
                let later = now + std::time::Duration::from_secs(4);
                match i {
                    // For the screenshots: one being added, one that has just joined.
                    0 => {
                        h.claiming.insert(info.key(), later);
                        h.free.insert(info.key(), (info, ip, now, false));
                    }
                    1 => {
                        h.joined.insert(info.key(), (later, info, ip));
                    }
                    _ => {
                        h.free.insert(info.key(), (info, ip, now, false));
                    }
                }
            }
        }
        {
            let mut c = self.cfg.write().unwrap();
            for (i, name) in ["PC-15", "PC-16", "Eski-PC"].into_iter().enumerate() {
                c.known.insert(format!("demo-off-{i}"), name.into());
                c.known_pcs.insert(
                    format!("demo-off-{i}"),
                    config::KnownPc {
                        label: name.into(),
                        hostname: name.into(),
                        user: "Ali".into(),
                        os: "windows".into(),
                        ip: format!("192.168.1.{}", 40 + i),
                        version: "0.3.6".into(),
                        prev_version: String::new(),
                        mac: format!("aabbccdd00{:02x}", 10 + i),
                        last_seen: crate::net::unix_now() - 3600 * (i as u64 + 1) * 5,
                    },
                );
            }
        }
        let mut h = self.hub.lock().unwrap();
        let rooms = self.cfg.read().unwrap().rooms.clone();
        for i in 0..n {
            let (tx, _rx) = tokio::sync::mpsc::channel(1);
            let (w, hgt) = (160usize, 90usize);
            let mut px = Vec::with_capacity(w * hgt);
            for y in 0..hgt {
                for x in 0..w {
                    let t = (x + y) as f32 / (w + hgt) as f32;
                    let c = |a: f32, b: f32| (a + (b - a) * t) as u8;
                    px.push(Color32::from_rgb(
                        c(30.0 + 12.0 * (i % 5) as f32, 200.0),
                        c(60.0 + 10.0 * (i % 3) as f32, 220.0),
                        c(120.0, 245.0),
                    ));
                }
            }
            let mut status = StudentStatus {
                service: i % 7 != 3,
                locked: i % 6 == 2,
                ..Default::default()
            };
            if i % 5 == 1 {
                status.freeze = FreezeState::Frozen;
                status.shield_usage = Some(vimora_core::ShieldUsage {
                    used_mb: 300 + 40 * i as u32,
                    max_mb: 4096,
                });
            } else if i % 5 == 2 {
                status.freeze = FreezeState::FreezePending;
            } else if i % 5 == 3 {
                status.freeze = FreezeState::Unsupported;
                status.shield_note =
                    Some("UWF yo'q: Windows 10/11 Enterprise yoki Education kerak".into());
            } else {
                status.freeze = FreezeState::Thawed;
            }
            let demo_changes = (status.freeze == FreezeState::Frozen).then(|| {
                use vimora_core::{ChangeInfo, ChangeKind::*};
                [
                    ("/home/student/Desktop/dars-3.odt", Added, 48_200),
                    ("/home/student/Documents/hisobot.docx", Modified, 1_204_000),
                    ("/etc/hosts", Modified, 312),
                    ("/home/student/Pictures/eski-rasm.png", Deleted, 0),
                    ("/opt/geogebra/settings.xml", Modified, 2_900),
                ]
                .into_iter()
                .map(|(p, kind, size)| ChangeInfo {
                    path: p.into(),
                    kind,
                    size,
                })
                .collect::<Vec<_>>()
            });
            if i % 8 == 4 {
                status.web_blocklist = 3;
            }
            let id = 1000 + i as u64;
            h.students.insert(
                id,
                crate::net::Student {
                    kick: Default::default(),
                    addr: format!("192.168.1.{}:5000", 10 + i).parse().unwrap(),
                    info: vimora_core::StudentInfo {
                        hostname: format!("PC-{}", i + 1),
                        username: ["Ali", "Vali", "Madina", "Sardor"][i % 4].into(),
                        os: "Windows 11".into(),
                        display_name: None,
                        machine_id: format!("demo-{i}"),
                    },
                    status,
                    frame: Some(egui::ColorImage {
                        size: [w, hgt],
                        pixels: px,
                    }),
                    frame_seq: 1,
                    frame_size: (1920, 1080),
                    tx,
                    input: Default::default(),
                    connected_at: Instant::now() - Duration::from_secs(600 + 97 * i as u64),
                    help: (i % 9 == 5).then(|| "Yordam".to_string()),
                    alert: (i % 11 == 7).then(|| ("Taqiqlangan so'z".to_string(), Instant::now())),
                    student_nonce: vec![],
                    priv_counter: 0,
                    apps: Some(
                        [
                            ("Google.Chrome", "Google Chrome", "131.0.6778", "132.0.6834"),
                            ("Mozilla.Firefox", "Mozilla Firefox", "133.0", ""),
                            ("Valve.Steam", "Steam", "2.10.91", ""),
                            (
                                "Telegram.TelegramDesktop",
                                "Telegram Desktop",
                                "5.9.0",
                                "5.10.1",
                            ),
                            ("VideoLAN.VLC", "VLC media player", "3.0.21", ""),
                            ("Microsoft.Office", "Microsoft 365", "16.0.18129", ""),
                        ]
                        .iter()
                        .map(|(id, name, v, new)| vimora_core::AppInfo {
                            id: id.to_string(),
                            name: name.to_string(),
                            version: v.to_string(),
                            available: (!new.is_empty()).then(|| new.to_string()),
                            source: "winget".into(),
                            updates: true,
                        })
                        .collect(),
                    ),
                    changes: demo_changes,
                    version: "0.3.7".into(),
                    cursor: 0,
                    // A mix for the screenshots: none, low, charging, half, full.
                    battery: [
                        None,
                        Some(vimora_core::BatteryInfo {
                            percent: 14,
                            ..Default::default()
                        }),
                        Some(vimora_core::BatteryInfo {
                            percent: 55,
                            charging: true,
                            plugged: true,
                            secs_left: None,
                        }),
                        Some(vimora_core::BatteryInfo {
                            percent: 62,
                            ..Default::default()
                        }),
                        Some(vimora_core::BatteryInfo {
                            percent: 100,
                            plugged: true,
                            ..Default::default()
                        }),
                    ][i % 5],
                    sysinfo: Some((demo_sysinfo(i), Instant::now())),
                    security: Some(vimora_core::SecurityInfo {
                        antivirus: vec![("Windows Defender".into(), false, true)],
                        firewall: vec![
                            ("Domain".into(), true),
                            ("Private".into(), true),
                            ("Public".into(), true),
                        ],
                        uac: Some(true),
                        hardware: vec![
                            ("Ishlab chiqaruvchi".into(), "HP".into()),
                            ("Model".into(), "HP ProBook 4 G1i 16 inch".into()),
                            ("Seriya raqami".into(), "5CD62637ML".into()),
                            ("Videokarta".into(), "Intel(R) Graphics".into()),
                            ("Monitorlar".into(), String::new()),
                        ],
                        sessions: vec!["AL-XORAZMIY\\VEYMAY".into()],
                        services: vec![],
                    }),
                    last_result: None,
                    reboot_needed: i % 5 == 1,
                    prev_version: if i % 3 == 0 {
                        "0.3.26".into()
                    } else {
                        String::new()
                    },
                    updates: Some(vimora_core::UpdatesInfo {
                        os_name: "Windows 11 Education 24H2".into(),
                        os_build: "26100.2033".into(),
                        items: vec![
                            vimora_core::UpdateItem {
                                id: "a1".into(),
                                title: "2026-11 Cumulative Update for Windows 11 (KB5046617)"
                                    .into(),
                                driver: false,
                                current: "26100.2033".into(),
                                new: "KB5046617".into(),
                                size_mb: 612,
                            },
                            vimora_core::UpdateItem {
                                id: "a2".into(),
                                title: "Intel Corporation - Display - 31.0.101.5590".into(),
                                driver: true,
                                current: "31.0.101.4502".into(),
                                new: "31.0.101.5590".into(),
                                size_mb: 412,
                            },
                            vimora_core::UpdateItem {
                                id: "a3".into(),
                                title: "Realtek Semiconductor Corp. - Net - 10.68.815.2023".into(),
                                driver: true,
                                current: "10.61.1021.2022".into(),
                                new: "10.68.815.2023".into(),
                                size_mb: 3,
                            },
                        ],
                    }),
                },
            );
            if let (Some(r), true) = (rooms.first(), i % 2 == 0) {
                self.cfg
                    .write()
                    .unwrap()
                    .assignments
                    .insert(format!("demo-{i}"), r.clone());
            }
        }
    }

    fn sync_textures(&mut self, ctx: &egui::Context) {
        let mut h = self.hub.lock().unwrap();
        self.textures.retain(|id, _| h.students.contains_key(id));
        for (id, s) in h.students.iter_mut() {
            let stale = self
                .textures
                .get(id)
                .is_none_or(|(seq, _)| *seq != s.frame_seq);
            if !stale {
                continue;
            }
            if let Some(img) = s.frame.take() {
                match self.textures.get_mut(id) {
                    Some((seq, tex)) => {
                        tex.set(img, TextureOptions::LINEAR);
                        *seq = s.frame_seq;
                    }
                    None => {
                        let tex =
                            ctx.load_texture(format!("student-{id}"), img, TextureOptions::LINEAR);
                        self.textures.insert(*id, (s.frame_seq, tex));
                    }
                }
            }
        }
    }

    fn snapshot(&self) -> Vec<View> {
        let (assignments, aliases, sort, desc, known, known_pcs) = {
            let c = self.cfg.read().unwrap();
            (
                c.assignments.clone(),
                c.aliases.clone(),
                c.sort,
                c.sort_desc,
                c.known.clone(),
                c.known_pcs.clone(),
            )
        };
        let h = self.hub.lock().unwrap();
        let mut list: Vec<_> = h.students.iter().collect();
        // Natural order by name: PC-2 before PC-10.
        let label = |s: &crate::net::Student| {
            aliases
                .get(&s.info.key())
                .cloned()
                .unwrap_or_else(|| s.info.label().to_string())
        };
        match sort {
            config::SortBy::Name => list.sort_by_key(|(_, s)| natural_key(&label(s))),
            config::SortBy::Ip => list.sort_by_key(|(_, s)| (s.addr.ip(), natural_key(&label(s)))),
        }
        if desc {
            list.reverse();
        }
        let connected: std::collections::HashSet<String> =
            list.iter().map(|(_, s)| s.info.key()).collect();
        let n_online = list.len();
        let mut views: Vec<View> = list
            .into_iter()
            .enumerate()
            .map(|(i, (id, s))| View {
                id: *id,
                number: i + 1,
                key: s.info.key(),
                hostname: s.info.hostname.clone(),
                label: label(s),
                user: s.info.username.clone(),
                os: s.info.os.clone(),
                ip: s.addr.ip().to_string(),
                status: s.status.clone(),
                reply: h.replies.get(&s.info.key()).copied(),
                help: s.help.clone(),
                alert: s
                    .alert
                    .as_ref()
                    .filter(|(_, t)| t.elapsed() < Duration::from_secs(90))
                    .map(|(a, _)| a.clone()),
                room: assignments.get(&s.info.key()).cloned(),
                frame_size: s.frame_size,
                online_secs: s.connected_at.elapsed().as_secs(),
                online: true,
                last_seen: 0,
                version: s.version.clone(),
                cursor: s.cursor,
                battery: s.battery,
            })
            .collect();
        // Computers seen before but not connected now stay in the list, greyed out.
        let mut offline: Vec<(String, String)> = known
            .into_iter()
            .filter(|(k, _)| !connected.contains(k))
            .collect();
        offline.sort_by_key(|(k, name)| {
            natural_key(&aliases.get(k).cloned().unwrap_or_else(|| name.clone()))
        });
        for (i, (key, name)) in offline.into_iter().enumerate() {
            let k = known_pcs.get(&key).cloned().unwrap_or_default();
            views.push(View {
                id: offline_id(&key),
                number: n_online + i + 1,
                hostname: k.hostname.clone(),
                label: aliases.get(&key).cloned().unwrap_or(name),
                user: k.user,
                os: k.os,
                ip: k.ip,
                status: StudentStatus::default(),
                reply: h.replies.get(&key).copied(),
                help: None,
                alert: None,
                room: assignments.get(&key).cloned(),
                frame_size: (0, 0),
                online_secs: 0,
                online: false,
                last_seen: k.last_seen,
                version: k.version.clone(),
                cursor: 0,
                battery: None,
                key,
            });
        }
        views
    }

    /// Selected computers, or everyone in the current room tab when nothing is selected.
    fn targets(&self, all: &[View]) -> Vec<u64> {
        let sel: Vec<u64> = all
            .iter()
            .filter(|v| v.online)
            .map(|v| v.id)
            .filter(|id| self.selected.contains(id))
            .collect();
        if sel.is_empty() {
            all.iter()
                .filter(|v| v.online && self.in_tab(v))
                .map(|v| v.id)
                .collect()
        } else {
            sel
        }
    }

    /// Removes computers from the list for good (they come back only if they connect again).
    /// Removes computers from this teacher. Connected ones are told to forget the teacher (so
    /// another teacher can pair with them) and are not let back in until restored in the
    /// settings.
    pub(super) fn forget(&mut self, keys: &[String], ids: &[u64]) {
        if !ids.is_empty() {
            self.send_priv(ids, PrivCommand::Unpair, tr("O'qituvchidan olib tashlash"));
        }
        {
            let mut c = self.cfg.write().unwrap();
            for k in keys {
                c.known.remove(k);
                c.known_pcs.remove(k);
                c.aliases.remove(k);
                c.assignments.remove(k);
                c.student_unlock_pins.remove(k);
                c.student_lock_passwords.remove(k);
                c.student_lock_on_boot.remove(k);
            }
            config::save(&c);
        }
        // Turn them away from now on — a moment later, so the "forget me" command above still
        // reaches the connected ones before their session is closed.
        let (cfg, keys) = (self.cfg.clone(), keys.to_vec());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            let mut c = cfg.write().unwrap();
            for k in &keys {
                c.known.remove(k);
                c.known_pcs.remove(k);
                c.removed.insert(k.clone());
            }
            config::save(&c);
        });
    }

    /// Asks "are you sure?" before `action` runs.
    pub(super) fn ask(&mut self, title: &str, text: String, yes: &str, action: ConfirmAction) {
        self.confirm = Some(Confirm {
            title: title.to_string(),
            text,
            yes: yes.to_string(),
            no: tr("Bekor qilish").to_string(),
            action,
        });
    }

    /// A change takes effect after a restart: "Hozir" restarts these computers, "Keyinroq"
    /// leaves it for their next restart.
    pub(super) fn ask_restart(&mut self, ids: Vec<u64>) {
        if ids.is_empty() {
            return;
        }
        self.confirm = Some(Confirm {
            title: tr("Qayta yuklash kerak").to_string(),
            text: tr("O'zgarish kompyuter qayta yuklangach ishlaydi.").to_string(),
            yes: tr("Hozir").to_string(),
            no: tr("Keyinroq").to_string(),
            action: ConfirmAction::Restart(ids),
        });
    }

    /// The teacher said yes.
    pub(super) fn confirmed(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::DisablePersistentProtection { keys, ids } => {
                {
                    let mut c = self.cfg.write().unwrap();
                    for key in keys {
                        c.student_lock_on_boot.insert(key, false);
                    }
                    config::save(&c);
                }
                self.send_priv(
                    &ids,
                    PrivCommand::SetStudentLockPolicy(Default::default()),
                    "",
                );
                self.unlock(&ids, "");
                self.hub.lock().unwrap().toast(false, tr("Protection removal requested; check the student response before assuming it is disabled."));
            }
            ConfirmAction::Forget { keys, ids } => {
                for id in &ids {
                    self.selected.remove(id);
                }
                self.forget(&keys, &ids);
            }
            ConfirmAction::DeleteRoom(name) => self.delete_room(&name),
            ConfirmAction::RemoveVimora { keys, ids } => {
                // Only where the computer's Vimora knows the command (0.3.28+); the others stay
                // in the list and the teacher is told to update them first.
                let ids: Vec<u64> = keys
                    .into_iter()
                    .zip(ids)
                    .filter_map(|(_, id)| self.new_enough(id, "0.3.28").then_some(id))
                    .collect();
                if !ids.is_empty() {
                    self.send_priv(
                        &ids,
                        PrivCommand::UninstallVimora,
                        tr("VIMORA'ni o'chirish"),
                    );
                    // Keep pairing and the card: sending a request is not completion.
                    self.hub
                        .lock()
                        .unwrap()
                        .toast(true, tr("O'chirish so'raldi"));
                }
            }
            ConfirmAction::Favorite { command, ids } => self.execute_favorite(command, &ids),
            ConfirmAction::CloseWindows(ids) => {
                self.send(&ids, Command::CloseWindows, tr("Barcha oynalarni yopish"));
            }
            ConfirmAction::Restart(ids) => {
                self.send_priv(
                    &ids,
                    PrivCommand::Power(PowerAction::Restart),
                    tr("Qayta yuklash"),
                );
            }
            ConfirmAction::UninstallApp { id, app } => {
                if self.new_enough(id, "0.3.27") {
                    self.send_priv(
                        &[id],
                        PrivCommand::UninstallApp(app.clone()),
                        &tf!("Dastur o'chirilmoqda: {name}", name = app),
                    );
                }
            }
            ConfirmAction::SetUac { id, on } => {
                self.send_priv(&[id], PrivCommand::SetUac(on), tr("UAC"));
                // The list shows the new state, and the computer is offered a restart.
                self.send(&[id], Command::GetSecurityInfo, "");
                self.ask_restart(vec![id]);
            }
            ConfirmAction::ServiceControl { id, name, start } => {
                self.send_priv(
                    &[id],
                    PrivCommand::ServiceControl {
                        name: name.clone(),
                        start,
                    },
                    &tf!("Xizmat: {name}", name = name),
                );
                // The list shows the new state shortly after.
                self.send(&[id], Command::GetSecurityInfo, "");
            }
            ConfirmAction::DeleteTest(name) => {
                if let Some(d) = lesson_extra::tests_dir() {
                    let _ = std::fs::remove_file(d.join(format!("{name}.json")));
                }
            }
            ConfirmAction::KillProcess { id, pid, name } => {
                self.send(
                    &[id],
                    Command::KillProcess(pid),
                    &tf!("Jarayon yopildi: {name}", name = name),
                );
                // A fresh report shows it gone.
                self.send(&[id], Command::GetSystemInfo, "");
            }
            ConfirmAction::RestoreRemoved => {
                let mut c = self.cfg.write().unwrap();
                c.removed.clear();
                config::save(&c);
            }
        }
    }

    /// The window is either maximized / fullscreen or exactly [`crate::MIN_WINDOW`]: a
    /// half-resized teacher would squeeze the navbar. Dragging an edge snaps back.
    /// The only way to change the window's size: fullscreen on / off (F11 or the status bar).
    pub(super) fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        if self.fullscreen {
            // The cap off in the same step, then fullscreen straight from where the window is.
            ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(
                16384.0, 16384.0,
            )));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        // The size keeper waits until the window manager is done.
        self.fs_step = Some(Instant::now());
        ctx.request_repaint();
    }

    /// After a fullscreen change: let the size keeper work again once it settled; back from
    /// fullscreen, the window returns to its fixed size.
    fn finish_fullscreen(&mut self, ctx: &egui::Context) {
        let Some(t) = self.fs_step else { return };
        if t.elapsed() < Duration::from_millis(300) {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        self.fs_step = None;
        if !self.fullscreen {
            // Back to the fixed size, capped again.
            ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(
                crate::MIN_WINDOW.into(),
            ));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(crate::MIN_WINDOW.into()));
        }
    }

    fn keep_window_size(&mut self, ctx: &egui::Context) {
        let (max, full, size) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.maximized.unwrap_or(false),
                v.fullscreen.unwrap_or(false),
                v.inner_rect.map(|r| r.size()),
            )
        });
        let want = egui::Vec2::from(crate::MIN_WINDOW);
        let Some(size) = size else { return };
        if self.fullscreen || self.fs_step.is_some() {
            return;
        }
        // The title bar's maximize button: the window keeps its fixed size, so "maximize" means
        // fullscreen here (the navbar button and F11 do the same).
        if max && !full {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            self.toggle_fullscreen(ctx);
            return;
        }
        if max || full || (size - want).abs().max_elem() < 2.0 {
            return;
        }
        if self
            .last_resize
            .is_some_and(|t| t.elapsed() < Duration::from_millis(60))
        {
            ctx.request_repaint_after(Duration::from_millis(60));
            return;
        }
        self.last_resize = Some(Instant::now());
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
    }

    /// Plays what the network thread queued (results, warnings, student alerts).
    fn play_sounds(&mut self) {
        let queued = std::mem::take(&mut self.hub.lock().unwrap().sounds);
        if queued.is_empty() || !self.cfg.read().unwrap().sounds {
            return;
        }
        // One sound per frame is plenty: the most urgent wins.
        use crate::sound::Sound;
        let pick = [Sound::Alert, Sound::Warn, Sound::Ok]
            .into_iter()
            .find(|s| queued.contains(s));
        if let Some(s) = pick {
            crate::sound::play(s);
        }
    }

    fn send(&self, ids: &[u64], cmd: Command, what: &str) {
        let mut h = self.hub.lock().unwrap();
        let n = h.send(ids, &TeacherMsg::Command(cmd));
        if !what.is_empty() {
            h.log(
                Level::Info,
                tf!("{what} → {n} ta kompyuter", what = what, n = n),
            );
        }
    }

    /// Signed command executed by the privileged Vimora service on each PC.
    fn send_priv(&self, ids: &[u64], cmd: PrivCommand, what: &str) {
        let mut h = self.hub.lock().unwrap();
        let n = h.send_priv(ids, &cmd);
        if !what.is_empty() {
            h.log(
                Level::Info,
                tf!("{what} → {n} ta kompyuter", what = what, n = n),
            );
        }
    }

    /// Resolve stable hardware identities before choosing individual / global offline codes.
    fn unlock_codes(&self, ids: &[u64]) -> Vec<(u64, Option<config::StudentUnlockPin>)> {
        let keys: Vec<_> = {
            let h = self.hub.lock().unwrap();
            ids.iter()
                .filter_map(|id| h.students.get(id).map(|s| (*id, s.info.key())))
                .collect()
        };
        let c = self.cfg.read().unwrap();
        let global = config::StudentUnlockPin::new(&c.unlock_pin);
        keys.into_iter()
            .map(|(id, key)| {
                let pin = c.unlock_pin_of(&key, global.as_ref());
                (id, pin)
            })
            .collect()
    }

    fn lock_look(&self) -> vimora_core::LockLook {
        let c = self.cfg.read().unwrap();
        vimora_core::LockLook {
            clock: c.lock_clock,
            no_logo: c.lock_no_logo,
            brand: if c.lock_brand.trim().is_empty() {
                ui_kit::PRODUCT_NAME_UPPER.into()
            } else {
                c.lock_brand.clone()
            },
            font: c.lock_font,
            accent: c.lock_accent,
        }
    }

    fn lock(&self, ids: &[u64]) {
        let (title, message, icon) = {
            let c = self.cfg.read().unwrap();
            (
                c.lock_title.clone(),
                c.lock_message.clone(),
                c.lock_icon.clone(),
            )
        };
        // The offline code goes first, so the lock screen already knows its own code.
        for (id, pin) in self.unlock_codes(ids) {
            let (salt, hash, digits) = pin.map(|p| (p.salt, p.hash, p.digits)).unwrap_or_default();
            self.send(&[id], Command::UnlockCode { salt, hash, digits }, "");
        }
        self.send(ids, Command::LockStyle { icon }, "");
        self.send(ids, Command::LockLook(self.lock_look()), "");
        self.send(ids, Command::Lock { title, message }, tr("Qulflash"));
    }

    /// Separate from the temporary lock: never downgrade a persistent request to a legacy lock.
    fn persistent_lock(&self, ids: &[u64]) {
        let requests: Vec<_> = {
            let h = self.hub.lock().unwrap();
            let c = self.cfg.read().unwrap();
            ids.iter()
                .filter_map(|id| {
                    let student = h.students.get(id)?;
                    let key = student.info.key();
                    Some((*id, key.clone(), c.persistent_lock_of(&key)))
                })
                .collect()
        };
        let mut sent = 0;
        let mut missing = ids.len().saturating_sub(requests.len());
        for (id, key, lock) in requests {
            let Some(lock) = lock else {
                missing += 1;
                continue;
            };
            let command = if lock.password.is_some() {
                PrivCommand::SetStudentLockV2(Some(lock))
            } else {
                PrivCommand::SetStudentLock(Some(lock.lock))
            };
            let count = self.hub.lock().unwrap().send_priv(&[id], &command);
            sent += count;
            if count > 0 {
                let mut c = self.cfg.write().unwrap();
                c.student_lock_on_boot.insert(key, true);
                config::save(&c);
            }
        }
        let mut h = self.hub.lock().unwrap();
        if sent > 0 {
            let text = tf!("Doimiy qulflash so'rovi {n} ta kompyuterga yuborildi. Qo'llab-quvvatlash hali tasdiqlanmagan.", n = sent);
            h.log(Level::Warn, text.clone());
            h.toast(false, text);
        }
        if missing > 0 || sent == 0 {
            let text = tr("Doimiy qulf uchun parol yoki PIN va ulangan kompyuter kerak. Yuborilmagan so'rov bajarilgan deb hisoblanmaydi.");
            h.log(Level::Warn, text);
            h.toast(false, text);
        }
    }

    /// Only called by explicit settings/credential saves, never on reconnect or service restart.
    fn apply_student_lock_policies(&self) {
        let (policies, invalid) = {
            let mut c = self.cfg.write().unwrap();
            let keys: Vec<_> = c.student_lock_on_boot.keys().cloned().collect();
            let mut invalid = 0;
            let policies: Vec<_> = keys
                .into_iter()
                .map(|key| {
                    let lock = c.persistent_lock_of(&key);
                    let mut enabled = c.student_lock_on_boot[&key];
                    if enabled && lock.is_none() {
                        // An explicit reset of the last credential must not leave an obsolete
                        // password in an enabled boot policy. Disabling never clears today's lock.
                        enabled = false;
                        c.student_lock_on_boot.insert(key.clone(), false);
                        invalid += 1;
                    }
                    (
                        key,
                        vimora_core::StudentLockPolicy {
                            always_lock_on_boot: enabled,
                            lock: lock.unwrap_or_default(),
                        },
                    )
                })
                .collect();
            config::save(&c);
            (policies, invalid)
        };
        let mut h = self.hub.lock().unwrap();
        let mut sent = 0;
        let mut unapplied = 0;
        for (key, policy) in policies {
            let ids: Vec<_> = h
                .students
                .iter()
                .filter_map(|(id, student)| (student.info.key() == key).then_some(*id))
                .collect();
            if ids.is_empty() {
                unapplied += 1;
            } else {
                let count = h.send_priv(&ids, &PrivCommand::SetStudentLockPolicy(policy));
                sent += count;
                unapplied += ids.len().saturating_sub(count);
            }
        }
        if sent > 0 {
            let text = tf!("Yuklanish qulfi siyosati {n} ta kompyuterga yuborildi; bajarilishi hali tasdiqlanmagan.", n = sent);
            h.log(Level::Warn, text.clone());
            h.toast(false, text);
        }
        if unapplied > 0 {
            let text = tf!(
                "{n} ta kompyuterga yuklanish qulfi siyosati qo'llanmadi. Ulangach qayta qo'llang.",
                n = unapplied
            );
            h.log(Level::Warn, text.clone());
            h.toast(false, text);
        }
        if invalid > 0 {
            let text = tr("Yaroqli parol yoki PIN qolmagani uchun yuklanish qulfi o'chirildi. Joriy qulf ochilmadi.");
            h.log(Level::Warn, text);
            h.toast(false, text);
        }
    }

    /// The teacher may always clear both persistent and temporary locks, without a PIN.
    fn unlock(&self, ids: &[u64], what: &str) {
        self.send_priv(ids, PrivCommand::SetStudentLock(None), "");
        self.send_priv(ids, PrivCommand::SetStudentLockV2(None), "");
        self.send(ids, Command::Unlock, what);
    }

    fn set_show(&mut self, on: bool, all: &[View]) {
        if on {
            let t = self.targets(all);
            *self.show.targets.lock().unwrap() = t.clone();
            self.send(&t, Command::ShowStart, tr("Namoyish boshlandi"));
            self.show.active.store(true, Ordering::Relaxed);
        } else {
            self.show.active.store(false, Ordering::Relaxed);
            let t = std::mem::take(&mut *self.show.targets.lock().unwrap());
            self.send(&t, Command::ShowStop, tr("Namoyish to'xtatildi"));
        }
        self.showing = on;
    }

    /// Shows one student's screen to every other online computer (or stops it).
    fn set_relay(&mut self, source: Option<u64>, all: &[View]) {
        if let Some(old) = self.relaying.take() {
            let targets = self
                .hub
                .lock()
                .unwrap()
                .relay
                .take()
                .map(|(_, t)| t)
                .unwrap_or_default();
            self.send(&targets, Command::ShowStop, "");
            // Back to thumbnails unless it is being watched.
            if self.viewer.as_ref().map(|v| v.id) != Some(old) {
                let s = thumb_stream(&self.cfg.read().unwrap());
                self.send(&[old], Command::SetStream(s), "");
            }
        }
        let Some(id) = source else { return };
        if self.showing {
            self.set_show(false, all);
        }
        let targets: Vec<u64> = all
            .iter()
            .filter(|v| v.online && v.id != id)
            .map(|v| v.id)
            .collect();
        let name = all
            .iter()
            .find(|v| v.id == id)
            .map(|v| v.label.clone())
            .unwrap_or_default();
        self.send(
            &targets,
            Command::ShowStart,
            &tf!("{name} ekrani hammaga ko'rsatilmoqda", name = name),
        );
        // Full-quality frames from the source while it is shown.
        let stream = crate::net::live_stream(&self.cfg.read().unwrap());
        self.send(&[id], Command::SetStream(stream), "");
        self.hub.lock().unwrap().relay = Some((id, targets));
        self.relaying = Some(id);
    }

    /// Saves what a computer shows right now as a PNG in Pictures/Vimora.
    fn screenshot(&mut self, id: u64, label: &str) {
        let img = self
            .hub
            .lock()
            .unwrap()
            .students
            .get(&id)
            .and_then(|s| s.frame.clone());
        let Some(img) = img else { return };
        let dir = media_dir(dirs::picture_dir());
        let path = dir.join(format!("{}-{}.png", safe_name(label), stamp()));
        let res = std::fs::create_dir_all(&dir)
            .map_err(|e| e.to_string())
            .and_then(|_| {
                image::RgbaImage::from_raw(
                    img.size[0] as u32,
                    img.size[1] as u32,
                    img.pixels.iter().flat_map(|c| c.to_array()).collect(),
                )
                .ok_or_else(|| "rasm".to_string())?
                .save(&path)
                .map_err(|e| e.to_string())
            });
        let mut h = self.hub.lock().unwrap();
        match res {
            Ok(()) => h.toast(
                true,
                tf!(
                    "Skrinshot saqlandi: {path}",
                    path = path.display().to_string()
                ),
            ),
            Err(e) => h.toast(false, tf!("Skrinshotni saqlab bo'lmadi: {e}", e = e)),
        }
    }

    /// Starts or stops recording a computer's screen (MJPEG AVI in Videos/Vimora).
    fn toggle_recording(&mut self, id: u64, label: &str) {
        let mut h = self.hub.lock().unwrap();
        if let Some((w, path)) = h.recording.remove(&id) {
            let n = w.frames();
            let res = w.finish();
            match res {
                Ok(()) => h.toast(
                    true,
                    tf!(
                        "Video saqlandi ({n} kadr): {path}",
                        n = n,
                        path = path.display().to_string()
                    ),
                ),
                Err(e) => h.toast(
                    false,
                    tf!("Videoni saqlab bo'lmadi: {e}", e = e.to_string()),
                ),
            }
            return;
        }
        let (w, hgt) = h
            .students
            .get(&id)
            .and_then(|s| {
                s.frame
                    .as_ref()
                    .map(|f| (f.size[0] as u32, f.size[1] as u32))
            })
            .unwrap_or((1280, 720));
        let dir = media_dir(dirs::video_dir());
        let path = dir.join(format!("{}-{}.avi", safe_name(label), stamp()));
        let fps = (1000 / StreamConfig::LIVE.interval_ms.max(1)).max(1);
        match std::fs::create_dir_all(&dir)
            .and_then(|_| crate::avi::AviWriter::create(&path, w, hgt, fps))
        {
            Ok(wr) => {
                h.recording.insert(id, (wr, path));
                h.toast(true, tr("Yozib olish boshlandi"));
            }
            Err(e) => h.toast(
                false,
                tf!("Videoni saqlab bo'lmadi: {e}", e = e.to_string()),
            ),
        }
    }

    /// "Ekran tarixi": every few minutes each online computer's picture is saved
    /// (Pictures/Vimora/Tarix/<day>/); days older than a week are removed.
    fn screen_history(&mut self) {
        let every = self.cfg.read().unwrap().history_minutes;
        if every == 0
            || self
                .history_at
                .is_some_and(|t| t.elapsed() < Duration::from_secs(every as u64 * 60))
        {
            return;
        }
        self.history_at = Some(Instant::now());
        let shots: Vec<(String, egui::ColorImage)> = {
            let h = self.hub.lock().unwrap();
            h.students
                .values()
                .filter_map(|s| s.frame.clone().map(|f| (s.info.label().to_string(), f)))
                .collect()
        };
        std::thread::spawn(move || {
            let root = media_dir(dirs::picture_dir()).join("Tarix");
            let day = chrono::Local::now().format("%Y-%m-%d").to_string();
            let dir = root.join(&day);
            let _ = std::fs::create_dir_all(&dir);
            let time = chrono::Local::now().format("%H-%M").to_string();
            for (label, img) in shots {
                let rgb: Vec<u8> = img
                    .pixels
                    .iter()
                    .flat_map(|c| [c.r(), c.g(), c.b()])
                    .collect();
                if let Some(buf) =
                    image::RgbImage::from_raw(img.size[0] as u32, img.size[1] as u32, rgb)
                {
                    let _ = buf.save(dir.join(format!("{}-{time}.jpg", safe_name(&label))));
                }
            }
            // Keep one week.
            let cutoff = (chrono::Local::now() - chrono::Duration::days(7))
                .format("%Y-%m-%d")
                .to_string();
            if let Ok(days) = std::fs::read_dir(&root) {
                for d in days.flatten() {
                    if d.file_name().to_string_lossy().as_ref() < cutoff.as_str() {
                        let _ = std::fs::remove_dir_all(d.path());
                    }
                }
            }
        });
    }

    fn open_viewer(&mut self, id: u64, control: bool) {
        let key = {
            let h = self.hub.lock().unwrap();
            let Some(student) = h.students.get(&id) else {
                return; // offline: nothing to watch
            };
            student.info.key()
        };
        self.close_viewer();
        let stream = crate::net::live_stream(&self.cfg.read().unwrap());
        self.send(&[id], Command::SetStream(stream), "");
        self.hub.lock().unwrap().viewer = Some(id);
        self.viewer = Some(Viewer {
            id,
            key,
            control,
            last_move: None,
        });
    }

    /// Live screens on / off: the cards change at once and the computers are told.
    pub(super) fn set_live_screens(&mut self, on: bool) {
        self.cfg.write().unwrap().live_screens = on;
        self.settings_dirty = Some(Instant::now());
        let ids: Vec<u64> = self.hub.lock().unwrap().students.keys().copied().collect();
        let watching = self.viewer.as_ref().map(|v| v.id);
        let ids: Vec<u64> = ids.into_iter().filter(|i| Some(*i) != watching).collect();
        let s = thumb_stream(&self.cfg.read().unwrap());
        self.send(&ids, Command::SetStream(s), "");
    }

    fn close_viewer(&mut self) {
        self.hub.lock().unwrap().viewer = None;
        if let Some(v) = self.viewer.take() {
            if self.relaying == Some(v.id) {
                return; // shown to the class: keep its full-quality stream
            }
            let cfg = self.cfg.read().unwrap();
            let s = if self.overview.is_some() {
                viewer::overview_stream(&cfg)
            } else {
                thumb_stream(&cfg)
            };
            drop(cfg);
            self.send(&[v.id], Command::SetStream(s), "");
        }
    }

    fn set_theme(&mut self, ctx: &egui::Context, t: ThemeMode) {
        let colors = self.cfg.read().unwrap().theme_colors;
        if self.theme != t || self.theme_colors != colors {
            self.theme = t;
            self.theme_colors = colors;
            ui_kit::apply_theme_colors(ctx, t, colors);
        }
    }

    /// The theme the settings ask for right now ("system" follows the OS).
    fn wanted_theme(&self, ctx: &egui::Context) -> ThemeMode {
        let c = self.cfg.read().unwrap();
        let dark = if c.theme_system {
            ctx.system_theme() != Some(egui::Theme::Light)
        } else {
            c.dark_mode
        };
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        }
    }

    /// Writes settings to disk shortly after the last change (they apply immediately anyway).
    fn autosave(&mut self) {
        // Autosave off: the changes wait for the "Saqlash" button (or the program's exit).
        if !self.cfg.read().unwrap().autosave {
            return;
        }
        if self
            .settings_dirty
            .is_some_and(|t| t.elapsed() > Duration::from_millis(400))
        {
            self.settings_dirty = None;
            config::save(&self.cfg.read().unwrap());
            self.saved_at = Some(Instant::now());
        }
    }

    fn columns(&self) -> u32 {
        self.cfg
            .read()
            .unwrap()
            .grid_columns
            .clamp(MIN_COLUMNS, MAX_COLUMNS)
    }

    fn set_columns(&self, c: u32) {
        self.cfg.write().unwrap().grid_columns = c.clamp(MIN_COLUMNS, MAX_COLUMNS);
    }

    fn shadow_dialog(&self) -> Dialog {
        let c = self.cfg.read().unwrap();
        Dialog::Freeze {
            tab: ShadowTab::Uwf,
            chosen: self.selected.clone(),
            folders: c.persistent_folders.clone(),
            request: None,
            picked: BTreeSet::new(),
            manual: String::new(),
            password: c.shadow_password.clone(),
        }
    }

    fn net_dialog(&self, tab: NetTab) -> Dialog {
        let c = self.cfg.read().unwrap();
        Dialog::Net {
            tab,
            domains: c.web_blocklist.clone(),
            keywords: c.keyword_blocklist.clone(),
            apps: c.app_blocklist.clone(),
            site_cats: crate::blockcat::merged(crate::blockcat::SITES, &c.site_categories),
            app_cats: crate::blockcat::merged(crate::blockcat::APPS, &c.app_categories),
            word_cats: crate::blockcat::merged(crate::blockcat::WORDS, &c.word_categories),
            open_cat: None,
            devices: c.device_policy,
            extra: NetExtra {
                web_mode: c.web_mode,
                app_mode: c.app_mode,
                ports: c.blocked_ports.clone(),
            },
            safe: c.safe_search,
            entry: String::new(),
            import: false,
        }
    }

    fn menu(&mut self, m: Menu, all: &[View]) {
        let t = self.targets(all);
        match m {
            Menu::Settings => self.open_dialog(Dialog::Settings(SettingsTab::General)),
            Menu::Lock => self.lock(&t),
            Menu::Unlock => self.unlock(&t, tr("Qulfdan chiqarish")),
            Menu::Show => {
                let on = !self.showing;
                self.set_show(on, all);
            }
            Menu::Message => {
                if matches!(self.dialog, Some(Dialog::Message { .. })) {
                    self.close_dialog();
                } else {
                    self.open_dialog(Dialog::Message {
                        text: String::new(),
                        send: false,
                    });
                }
            }
            Menu::Web | Menu::Program => {
                let (bookmarks, recent) = {
                    let c = self.cfg.read().unwrap();
                    (c.bookmarks.clone(), c.recent_urls.clone())
                };
                self.open_dialog(Dialog::Launch {
                    web: m == Menu::Web,
                    terminal: false,
                    shell: 0,
                    code: String::new(),
                    run: false,
                    url: String::new(),
                    program: String::new(),
                    args: String::new(),
                    bookmarks,
                    recent,
                })
            }
            Menu::File => self.open_dialog(Dialog::File(String::new())),
            Menu::Lesson => self.open_dialog(Dialog::Lesson(Box::default())),
            Menu::Net => self.open_dialog(self.net_dialog(NetTab::Domains)),
            Menu::Apps => self.open_dialog(self.net_dialog(NetTab::Apps)),
            Menu::Power => self.open_dialog(Dialog::Power(PowerChoice::Shutdown)),
            Menu::Freeze => self.open_dialog(self.shadow_dialog()),
            Menu::Updates => {
                self.open_dialog(Dialog::Updates {
                    tab: UpdateTab::Apps,
                    open: None,
                    request: None,
                });
            }
            Menu::Activity => {
                if matches!(self.dialog, Some(Dialog::Activity)) {
                    self.close_dialog();
                } else {
                    self.open_dialog(Dialog::Activity);
                }
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, all: &[View]) {
        if self.dialog.is_some()
            || self.pending.is_some()
            || self.viewer.as_ref().is_some_and(|v| v.control)
        {
            return;
        }
        use egui::Modifiers as M;
        let (a, l, u, zin, zout, z0) = ctx.input_mut(|i| {
            (
                i.consume_key(M::COMMAND, Key::A),
                i.consume_key(M::COMMAND, Key::L),
                i.consume_key(M::COMMAND, Key::U),
                i.consume_key(M::COMMAND, Key::Plus) || i.consume_key(M::COMMAND, Key::Equals),
                i.consume_key(M::COMMAND, Key::Minus),
                i.consume_key(M::COMMAND, Key::Num0),
            )
        });
        if a {
            self.selected = all.iter().map(|v| v.id).collect();
        }
        // Delete removes the selected offline computers from the list.
        let typing = ctx.memory(|m| m.focused().is_some());
        if !typing
            && self.dialog.is_none()
            && ctx.input_mut(|i| i.consume_key(M::NONE, Key::Delete))
        {
            if let Some(first) = self.selected.iter().next().copied() {
                self.apply(Action::Forget(first), all);
            }
        }
        if l {
            let t = self.targets(all);
            self.lock(&t);
        }
        if u {
            let t = self.targets(all);
            self.unlock(&t, tr("Qulfdan chiqarish"));
        }
        if zin {
            self.set_columns(self.columns() - 1);
        }
        if zout {
            self.set_columns(self.columns() + 1);
        }
        if z0 {
            self.set_columns(DEFAULT_COLUMNS);
        }
    }

    fn dev_screenshot(&mut self, ctx: &egui::Context) {
        if self
            .screenshot
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() > Duration::from_millis(2500))
        {
            if let Some(d) = self.dev_open.take() {
                self.open_dialog(d);
            }
        }
        let Some((_, started)) = &mut self.screenshot else {
            return;
        };
        let delay = std::env::var("VIMORA_SCREENSHOT_DELAY")
            .ok()
            .and_then(|d| d.parse().ok())
            .unwrap_or(5);
        if !self.dev_shot && started.elapsed() > Duration::from_secs(delay) {
            self.dev_shot = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        ctx.request_repaint();
    }
}

impl eframe::App for TeacherApp {
    /// Dev aid: `VIMORA_CLICK=x,y` presses the mouse there once, ~1.2 s after start (tests).
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        let hover_at: u64 = std::env::var("VIMORA_CLICK_AT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(40);
        // The pointer arrives a few frames before it presses (like a real hand).
        if self.now_frame + 5 == hover_at {
            if let Some(pos) = std::env::var("VIMORA_CLICK").ok().and_then(|v| {
                let (x, y) = v.split_once(',')?;
                Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
            }) {
                raw.events.push(egui::Event::PointerMoved(pos));
            }
            return;
        }
        if self.now_frame != hover_at {
            return;
        }
        let Some(pos) = std::env::var("VIMORA_CLICK").ok().and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
        }) else {
            return;
        };
        let mods = egui::Modifiers::NONE;
        raw.events.push(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            raw.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: mods,
            });
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.now_frame += 1;
        {
            let c = self.cfg.read().unwrap();
            self.applock.begin(ctx, &c);
        }
        self.stay_running(ctx);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F11)) {
            if self.overview.is_some() {
                self.close_overview(ctx);
            } else {
                self.toggle_fullscreen(ctx);
            }
        }
        // Dev aid: VIMORA_FULLSCREEN=1 goes fullscreen shortly after start (for screenshots).
        if self.now_frame == 20 && std::env::var_os("VIMORA_FULLSCREEN").is_some() {
            self.toggle_fullscreen(ctx);
        }
        self.finish_fullscreen(ctx);
        self.keep_window_size(ctx);
        self.play_sounds();
        self.snapshots(ctx);
        let want = self.wanted_theme(ctx);
        self.set_theme(ctx, want);
        if self.updater.take_exit() {
            // Windows: the installer is replacing the teacher.
            config::save(&self.cfg.read().unwrap());
            self.quit_now(ctx);
        }
        self.sync_textures(ctx);
        self.screen_history();
        let all = self.snapshot();
        self.run_schedules(&all);
        match self.pending_report.take() {
            Some(0) => self.export_computers(&all),
            Some(1) => self.export_log(),
            Some(_) => self.export_attendance(),
            None => {}
        }
        if self.showing && !self.show.active.load(Ordering::Relaxed) {
            self.set_show(false, &all); // capture failed: tell students to close the presentation
        }
        self.selected.retain(|id| all.iter().any(|v| v.id == *id));
        let p = ui_kit::palette(ctx);
        {
            let c = self.cfg.read().unwrap();
            self.applock.show(ctx, &p, &c);
        }

        if self.overview.is_none() {
            self.shortcuts(ctx, &all);
            self.navbar(ctx, &p, &all);
        }
        // Dev aid: VIMORA_OPEN=screens opens all screens after startup.
        if std::env::var("VIMORA_OPEN").as_deref() == Ok("screens")
            && !self.dev_priv_sent
            && ctx.input(|i| i.time) > 3.0
        {
            self.dev_priv_sent = true;
            self.open_overview(ctx);
        }
        // Dev aid: VIMORA_OPEN=viewer watches the first computer 3 s after start.
        if std::env::var("VIMORA_OPEN").as_deref() == Ok("viewer")
            && !self.dev_priv_sent
            && ctx.input(|i| i.time) > 3.0
        {
            if let Some(first) = all.first() {
                self.dev_priv_sent = true;
                self.visible_order = all.iter().filter(|v| v.online).map(|v| v.id).collect();
                self.open_viewer(first.id, true);
            }
        }
        if self.viewer.is_some() {
            if self.overview.is_some() {
                self.visible_order = all.iter().filter(|v| v.online).map(|v| v.id).collect();
            }
            self.viewer_page(ctx, &p, &all);
        } else if self.overview.is_some() {
            self.overview_page(ctx, &p, &all);
        } else {
            self.grid(ctx, &p, &all);
        }
        // Dev aid: VIMORA_MENU=1 opens the context menu of the second computer 3 s after start.
        if std::env::var("VIMORA_MENU").is_ok()
            && !self.dev_priv_sent
            && ctx.input(|i| i.time) > 3.0
        {
            if let Some(v) = all.get(1) {
                self.dev_priv_sent = true;
                self.ctx_menu = Some(CtxMenu {
                    target: CtxTarget::Computer(v.id),
                    anchor: Rect::from_min_size(pos2(194.0, 110.0), vec2(172.0, 150.0)),
                    x: 280.0,
                    frame: self.now_frame,
                    rooms_open: true,
                });
            }
        }
        self.context_menu(ctx, &p, &all);
        self.dialogs(ctx, &p, &all);
        self.explorer_file(ctx, &all);
        self.confirm_modal(ctx, &p);
        self.toasts(ctx, &p);
        self.autosave();
        self.dev_screenshot(ctx);
        // Dev aid: VIMORA_LAUNCH_URL=youtube.com sends "open this site" to every computer once,
        // 12 s after start (the same path as the Command window's "Ochish").
        if !self.dev_priv_sent {
            if let Ok(url) = std::env::var("VIMORA_LAUNCH_URL") {
                static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
                let started = *START.get_or_init(Instant::now);
                ctx.request_repaint_after(Duration::from_secs(1));
                if started.elapsed() < Duration::from_secs(12) {
                    return;
                }
                if !all.is_empty() {
                    self.dev_priv_sent = true;
                    let ids: Vec<u64> = all.iter().filter(|v| v.online).map(|v| v.id).collect();
                    eprintln!(
                        "VIMORA_LAUNCH_URL: {} computers, {} online",
                        all.len(),
                        ids.len()
                    );
                    self.run_dialog(
                        Dialog::Launch {
                            web: true,
                            terminal: false,
                            shell: 0,
                            code: String::new(),
                            run: false,
                            url,
                            program: String::new(),
                            args: String::new(),
                            bookmarks: vec![],
                            recent: vec![],
                        },
                        &ids,
                        false,
                    );
                }
            }
        }
        // Dev aid: VIMORA_DEV_PRIV=check sends a signed CheckUpdates to everyone once, 4 s after start.
        // Dev aid: VIMORA_DEV_PRIV=chat sends one chat message 4 s after start.
        if std::env::var("VIMORA_DEV_PRIV").as_deref() == Ok("chat")
            && !self.dev_priv_sent
            && ctx.input(|i| i.time) > 4.0
        {
            if let Some(Dialog::Message { text, send }) = &mut self.dialog {
                self.dev_priv_sent = true;
                *text = tr("Salom! Bugun 3-mavzuni boshlaymiz, kitobni oching.").into();
                *send = true;
            }
        }
        if std::env::var("VIMORA_DEV_PRIV").as_deref() == Ok("check")
            && !self.dev_priv_sent
            && ctx.input(|i| i.time) > 4.0
        {
            self.dev_priv_sent = true;
            let ids: Vec<u64> = all.iter().map(|v| v.id).collect();
            self.send_priv(
                &ids,
                PrivCommand::CheckUpdates,
                tr("DEV: yangilanishlarni tekshirish"),
            );
        }
        if std::mem::take(&mut self.want_snapshot) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }

        // Keep "online for" counters fresh even without network activity.
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if std::env::var("VIMORA_DEMO").is_ok() {
            return;
        }
        config::save(&self.cfg.read().unwrap());
    }
}

/// Stable id for a computer that is not connected (the hub only numbers connected ones).
pub(super) fn offline_id(key: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    h.finish() | (1 << 63)
}

/// What a background file dialog came back with.
pub(super) enum FileResult {
    /// Lines of a text file to add to a block list.
    /// File name and text.
    NetImport(String, String),
    /// The backup was written (path) or failed (message).
    BackupSaved(Result<String, String>),
    /// Content of a backup file to restore.
    BackupLoaded(Result<String, String>),
    /// File or folder picked in the "Dars" drawer.
    LessonPath(String),
    LessonImported(Result<crate::lesson_file::Definition, String>),
    LessonExported(Result<(), String>),
    /// Attachment picker captures recipients before the background dialog opens.
    ChatFile {
        targets: Vec<u64>,
        who: String,
        file: Result<(std::path::PathBuf, String, Vec<u8>), String>,
    },
}

/// The teacher's tray icon: click or "Open" brings the window back, "Quit" really exits.
fn teacher_tray(
    ctx: &egui::Context,
    quit: Arc<std::sync::atomic::AtomicBool>,
) -> Option<vimora_tray::Tray> {
    use vimora_tray::{Event, Item, Spec, Tray};
    let icons = vimora_tray::brand_icons()?;
    let ctx = ctx.clone();
    Tray::spawn(
        Spec {
            id: "vimora-teacher",
            title: vimora_ui::PRODUCT_NAME.into(),
            tooltip: vimora_ui::tr("VIMORA — O'qituvchi").into(),
            icons,
            items: vec![
                Item::new("open", vimora_ui::tr("O'qituvchini ochish")),
                Item::new("quit", vimora_ui::tr("Chiqish")),
            ],
        },
        move |ev| {
            match ev {
                Event::Open | Event::Menu("open") => {
                    crate::single::show_window(&ctx);
                }
                Event::Menu("quit") => {
                    quit.store(true, Ordering::Relaxed);
                    crate::single::close_window(&ctx);
                }
                _ => {}
            }
            ctx.request_repaint();
        },
    )
}

impl TeacherApp {
    /// Really exit (update, restart, dev screenshot) — not just minimize.
    pub(super) fn quit_now(&self, ctx: &egui::Context) {
        self.quit.store(true, Ordering::Relaxed);
        crate::single::close_window(ctx);
    }

    /// Closing the window doesn't stop the teacher (students stay managed): it goes to the
    /// taskbar. Only the tray's "Quit" exits. The tray tooltip shows who is online.
    fn stay_running(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // If there is no tray, leave the minimized window reachable from the taskbar.
            if self.tray.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        if let Some(t) = &self.tray {
            let online = self.hub.lock().unwrap().students.len();
            if online != self.tray_tip.0 || self.tray_tip.1.elapsed() > Duration::from_secs(30) {
                self.tray_tip = (online, Instant::now());
                let total = self.cfg.read().unwrap().known.len().max(online);
                t.set_tooltip(vimora_ui::tf!(
                    "VIMORA — {on} / {all} onlayn",
                    on = online,
                    all = total
                ));
            }
        }
    }
}

/// Made-up technical report for the demo computers (`VIMORA_DEMO`).
fn demo_sysinfo(i: usize) -> vimora_core::SystemInfo {
    use vimora_core::{BatteryInfo, DiskInfo, ProcInfo, SystemInfo};
    let procs = [
        ("chrome.exe", 18.4, 912),
        ("Code.exe", 6.2, 640),
        ("explorer.exe", 1.1, 96),
        ("Telegram.exe", 0.8, 210),
        ("vimora-student.exe", 0.6, 42),
        ("svchost.exe", 0.3, 28),
        ("MsMpEng.exe", 2.4, 180),
        ("dwm.exe", 1.9, 74),
        ("System", 0.2, 4),
        ("spoolsv.exe", 0.0, 12),
    ];
    SystemInfo {
        os: "Windows 11 Education 24H2".into(),
        cpu_name: "Intel Core i5-1135G7".into(),
        cores: 8,
        cpu: 12.0 + (i * 7 % 70) as f32,
        ram_used: (3 + i as u64 % 5) << 30,
        ram_total: 8 << 30,
        disks: vec![
            DiskInfo {
                mount: "C:\\".into(),
                used: 141 << 30,
                total: 237 << 30,
            },
            DiskInfo {
                mount: "D:\\".into(),
                used: 60 << 30,
                total: 465 << 30,
            },
        ],
        battery: (!i.is_multiple_of(3)).then_some(BatteryInfo {
            percent: (95 - i * 9 % 90) as u8,
            charging: i % 3 == 1,
            plugged: i % 3 == 1,
            secs_left: Some(5400),
        }),
        net_rx: 412_000,
        net_tx: 38_000,
        uptime_secs: 3600 * 3 + 600 * i as u64,
        processes: procs
            .iter()
            .enumerate()
            .map(|(k, (n, cpu, mb))| ProcInfo {
                pid: 1200 + 337 * k as u32,
                name: (*n).into(),
                cpu: *cpu,
                mem: mb << 20,
            })
            .collect(),
    }
}

/// <Pictures or Videos>/Vimora.
pub(super) fn media_dir(base: Option<std::path::PathBuf>) -> std::path::PathBuf {
    base.or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("Vimora")
}

/// A computer name usable in a file name.
fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}
