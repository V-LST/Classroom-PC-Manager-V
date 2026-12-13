#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Vimora teacher.

mod app;
mod avi;
mod blockcat;
mod cast;
mod config;
mod i18n_table;
mod lanupdate;
mod lesson_file;
mod logfile;
mod net;
mod net_input;
mod send_to_students;
mod single;
mod sound;
mod system_message;
mod update;
#[cfg(all(unix, not(target_os = "macos")))]
mod wayland_cast;

use std::sync::{Arc, Mutex, RwLock};

/// The window has exactly this size and can't be resized; only fullscreen (F11) changes it.
/// Everything in the teacher is drawn a little larger (this much); the window grows by the same
/// factor, so the layout area stays 1120 × 700.
pub const UI_SCALE: f32 = 1.06;
pub const MIN_WINDOW: [f32; 2] = [1120.0 * UI_SCALE, 700.0 * UI_SCALE];

fn main() -> eframe::Result<()> {
    // Ubuntu Wayland: a native Wayland window can't be un-minimized or focused by the app, so the
    // tray's "Open" (and a second start) couldn't bring the teacher back. Under XWayland it can.
    // Screen capture for presenting goes through the desktop portal either way.
    #[cfg(all(unix, not(target_os = "macos")))]
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::env::var_os("DISPLAY").is_some()
        && std::env::var_os("VIMORA_WAYLAND").is_none()
    {
        // Still single-threaded here, so changing the environment is safe.
        std::env::remove_var("WAYLAND_DISPLAY");
    }
    logfile::init();
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(logfile::Tee)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,wgpu=warn,eframe=warn".into()),
        )
        .init();
    std::panic::set_hook(Box::new(|info| {
        if let Some(location) = info.location() {
            tracing::error!(
                file = location.file(),
                line = location.line(),
                backtrace = %std::backtrace::Backtrace::force_capture(),
                "teacher panic (payload omitted)"
            );
        } else {
            tracing::error!("teacher panic (payload omitted)");
        }
    }));
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        pid = std::process::id(),
        os = std::env::consts::OS,
        "teacher starting"
    );

    let pending_file = match send_to_students::argument() {
        Ok(path) => path,
        Err(e) => {
            rfd::MessageDialog::new()
                .set_title("Classroom PC manager")
                .set_description(e.to_string())
                .show();
            return Ok(());
        }
    };
    if let Some(path) = &pending_file {
        if send_to_students::forward(path, std::time::Duration::ZERO).is_ok() {
            return Ok(());
        }
    }
    // File requests use a user/session-restricted pipe, never the show-only TCP port.
    let Some(instance) = single::claim() else {
        if let Some(path) = &pending_file {
            if let Err(e) = send_to_students::forward(path, std::time::Duration::from_secs(5)) {
                rfd::MessageDialog::new()
                    .set_title("Classroom PC manager")
                    .set_description(e.to_string())
                    .show();
            }
        }
        return Ok(());
    };
    let cfg = config::load();
    vimora_ui::i18n::install(i18n_table::ROWS);
    vimora_ui::i18n::set_lang(cfg.language);
    let check_updates = cfg.check_updates;
    let cfg = Arc::new(RwLock::new(cfg));
    let hub: net::SharedHub = Arc::new(Mutex::new(net::Hub::new(config::identity())));
    let show = Arc::new(net::Show::default());
    // Demo screenshots must never discover or control real classroom computers, or update.
    let demo = std::env::var_os("VIMORA_DEMO").is_some();
    if !demo {
        net::start(hub.clone(), cfg.clone(), show.clone());
        lanupdate::start(hub.clone(), cfg.clone());
    }
    let updater = update::Updater::new();
    if check_updates && !demo {
        updater.start_background_checks();
    }

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(vimora_ui::tr("VIMORA — O'qituvchi"))
        .with_app_id("vimora-teacher")
        .with_inner_size(MIN_WINDOW)
        .with_min_inner_size(MIN_WINDOW)
        // Capped to the fixed size while windowed (so edges can't grow it); the cap is lifted
        // only for fullscreen (`toggle_fullscreen`).
        .with_max_inner_size(MIN_WINDOW)
        // Resizable from the start: fullscreen then happens in one step, from where the window
        // is (making it resizable first made X11 window managers move it to the corner). The
        // size itself stays fixed: `keep_window_size` snaps it back.
        .with_resizable(true)
        .with_maximize_button(true);
    if let Ok(icon) =
        eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/brand/vimora-256.png"))
    {
        viewport = viewport.with_icon(icon);
    }
    let opts = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };
    let result = eframe::run_native(
        "vimora-teacher",
        opts,
        Box::new(move |cc| {
            single::register_window(cc);
            hub.lock().unwrap().ctx = Some(cc.egui_ctx.clone());
            single::serve(instance, cc.egui_ctx.clone());
            send_to_students::start(cc.egui_ctx.clone(), pending_file);
            Ok(Box::new(app::TeacherApp::new(cc, hub, cfg, show, updater)))
        }),
    );
    match &result {
        Ok(()) => tracing::info!("teacher stopped"),
        Err(error) => tracing::error!(error = %error, "teacher stopped with error"),
    }
    result
}
