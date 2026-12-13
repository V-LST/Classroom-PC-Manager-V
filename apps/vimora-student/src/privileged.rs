//! Executes [`PrivCommand`]s: Shadow mode, updates, applications, renaming, power, NetControl.
//!
//! Lives inside the Vimora service (SYSTEM / root). The user-session agent only forwards the
//! teacher's signed commands to it, so students can't trigger these by themselves.
//!
//! **Teacher changes always persist.** While Shadow mode protects the PC, every setting this
//! engine changes is committed through the write filter, and work that can't be committed
//! piecemeal (installing updates, renaming) is queued for a commit cycle.

use crate::shield::{Shield, Task};
use crate::{apps, netcontrol::NetControl, sh, system, updates};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vimora_core::{AppInfo, ChangeInfo, FreezeState, PowerAction, PrivCommand, ShieldUsage};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PrivStatus {
    pub freeze: FreezeState,
    pub shield_usage: Option<ShieldUsage>,
    pub shield_note: Option<String>,
    pub os_updates: Option<u32>,
    pub app_updates: Option<u32>,
    pub busy: Option<String>,
    pub queued: u32,
    pub persistent_folders: Vec<String>,
    /// Last application list and its revision (bumped on every change).
    pub apps: Option<(u64, Vec<AppInfo>)>,
    /// Results of background jobs since the last status call: (ok, message).
    pub events: Vec<(bool, String)>,
}

#[derive(Default)]
struct Inner {
    freeze: FreezeState,
    shield_usage: Option<ShieldUsage>,
    shield_note: Option<String>,
    freeze_checked: Option<Instant>,
    os_updates: Option<u32>,
    app_updates: Option<u32>,
    busy: Option<String>,
    apps: Option<(u64, Vec<AppInfo>)>,
    /// How the last Vimora update attempt ended (ok, text) — for the student's own window.
    update_note: Option<(bool, String)>,
    /// The system and its pending updates, with a revision like `apps`.
    updates_info: Option<(u64, vimora_core::UpdatesInfo)>,
    changes: Option<Vec<ChangeInfo>>,
    events: Vec<(bool, String)>,
}

#[derive(Default)]
pub struct Engine {
    net: Mutex<NetControl>,
    shield: Shield,
    inner: Mutex<Inner>,
}

impl Engine {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn shield(&self) -> &Shield {
        &self.shield
    }

    /// Tells the teacher something (shown in its activity list).
    #[cfg(windows)]
    pub fn notify(&self, ok: bool, msg: String) {
        self.push(ok, msg);
    }

    fn push(&self, ok: bool, msg: String) {
        self.inner.lock().unwrap().events.push((ok, msg));
    }

    fn refresh_freeze(&self) {
        let p = self.shield.probe();
        let mut i = self.inner.lock().unwrap();
        i.freeze = p.state;
        i.shield_usage = p.usage;
        i.shield_note = p.note;
        i.freeze_checked = Some(Instant::now());
    }

    /// The overlay content found by the last `ListChanges` / `CommitPaths`.
    pub fn changes(&self) -> Option<Vec<ChangeInfo>> {
        self.inner.lock().unwrap().changes.clone()
    }

    /// Re-reads the overlay content.
    fn refresh_changes(&self) -> Result<String> {
        let list = self.shield.changes()?;
        let Some(list) = list else {
            bail!("bu tizimda overlay tarkibini ko'rib bo'lmaydi (Windows UWF) — yo'lni qo'lda kiriting");
        };
        let n = list.len();
        self.inner.lock().unwrap().changes = Some(list);
        Ok(format!("{n} ta o'zgarish topildi"))
    }

    /// Makes these files survive restarts if the PC is protected right now.
    pub fn keep_files(&self, files: &[std::path::PathBuf]) {
        let refs: Vec<&std::path::Path> = files.iter().map(|p| p.as_path()).collect();
        self.shield.commit_files(&refs);
    }

    /// Commits what an operation changed if the PC is protected right now.
    fn commit(&self, t: &sh::Touched) {
        let files: Vec<&std::path::Path> = t.files.iter().map(|p| p.as_path()).collect();
        self.shield.commit_files(&files);
        self.shield.commit_registry(&t.registry);
    }

    /// Self-healing and capacity checks; call periodically (service).
    pub fn reconcile(&self) {
        for (ok, msg) in self.shield.reconcile() {
            self.push(ok, msg);
        }
        self.flush_commits();
        self.refresh_freeze();
    }

    /// Background self-update (service, every 30 minutes) unless the teacher turned it off.
    pub fn auto_update(self: &Arc<Self>) {
        // An update started earlier that never arrived is reported (and retried below).
        self.check_pending_update();
        if self.shield.store().vimora_manual || self.inner.lock().unwrap().busy.is_some() {
            return;
        }
        // The same version failed several times: try it only every 6 hours.
        if let Some(p) = PendingUpdate::load() {
            if p.tries >= 3 && now_secs().saturating_sub(p.at) < 6 * 3600 {
                return;
            }
        }
        let res = self.run_update();
        // update_vimora shows its progress as "busy"; outside a job nobody else clears it.
        self.inner.lock().unwrap().busy = None;
        match res {
            // Started: the progress shows it; only the end is reported.
            Ok(_) => {}
            Err(e) => {
                let msg = format!("{e:#}");
                tracing::warn!("self-update skipped: {msg}");
                // No internet is normal in a classroom; anything else the teacher should see.
                let offline = msg.contains("bog'lanib bo'lmadi") || msg.contains("reliz topilmadi");
                if !offline {
                    self.push(false, format!("VIMORA yangilanmadi: {msg}"));
                }
            }
        }
    }

    /// After an installer was started: did the new version arrive? Told to the teacher once.
    fn check_pending_update(self: &Arc<Self>) {
        let Some(mut p) = PendingUpdate::load() else {
            return;
        };
        let current = vimora_update::current();
        if !vimora_update::is_newer(&p.version, current) {
            PendingUpdate::clear();
            self.push(true, format!("VIMORA {current} o'rnatildi"));
            return;
        }
        // The installer finished with an error, or it is still the old version 10 minutes
        // later: it failed. Say why when the installer told us.
        let code = vimora_update::install_result(&update_dir()).filter(|c| *c != 0);
        if !p.reported && (code.is_some() || now_secs().saturating_sub(p.at) > 300) {
            p.reported = true;
            p.save();
            // Where the installer got to (its step file), so the cause is known.
            let step = match install_step() {
                Some(s) => format!(", oxirgi qadam: {s}"),
                None => ", o'rnatuvchi umuman ishga tushmadi".to_string(),
            };
            let why = match code {
                Some(124) => format!("o'rnatuvchi qotib qoldi va to'xtatildi{step}"),
                Some(c) => format!("o'rnatuvchi xato kodi {c}{step}"),
                None => format!("o'rnatuvchi tugamadi{step}"),
            };
            // The first failure on Windows: the second way (the program file itself, no
            // installer) goes at once; the teacher hears of it only if that fails too.
            #[cfg(windows)]
            if p.tries <= 1 {
                tracing::warn!("installer failed ({why}): trying the second way");
                let _ = self.job("VIMORA yangilanmoqda (2-usul)", |e| e.update_by_swap());
                return;
            }
            let text = format!(
                "VIMORA {} o'rnatilmadi ({why}, {}-urinish) — keyinroq yana urinib ko'riladi",
                p.version, p.tries
            );
            // Also for the student's own window.
            self.inner.lock().unwrap().update_note = Some((false, text.clone()));
            self.push(false, text);
        }
    }

    /// Installs the newest GitHub release if it is newer than this build.
    fn update_vimora(self: &Arc<Self>) -> Result<String> {
        use vimora_update::Role;
        let rel = vimora_update::latest()?;
        if !rel.is_newer() {
            return Ok(format!(
                "VIMORA {} — eng so'nggi versiya",
                vimora_update::current()
            ));
        }
        if let Some(m) =
            install_running(&rel.version).or_else(|| installed_waiting_restart(&rel.version))
        {
            return Ok(m);
        }
        // Windows: the program file itself first (no installer, so nothing that can hang or
        // ask for permission); the installer only when that is not possible.
        #[cfg(windows)]
        match self.update_by_swap() {
            Ok(m) => return Ok(m),
            Err(e) => tracing::warn!("update by swapping the file failed ({e:#}); the installer"),
        }
        let _lock = UpdateLock::take()?;
        // Progress goes to the teacher through the status ("busy"), e.g.
        // "VIMORA 0.3.9 yuklanmoqda 45%" — the teacher draws a bar from the percent.
        let v = rel.version.clone();
        let last = std::sync::Mutex::new(u64::MAX);
        let progress = |done: u64, total: u64| {
            if total == 0 {
                return;
            }
            let pct = (done * 100 / total).min(100);
            let mut l = last.lock().unwrap();
            if *l != pct {
                *l = pct;
                self.inner.lock().unwrap().busy = Some(format!("VIMORA {v} yuklanmoqda {pct}%"));
            }
        };
        vimora_update::clear_old(&update_dir());
        let path = vimora_update::download(&rel, Role::Student, &update_dir(), &progress)?;
        self.start_install(&path, &rel.version)
    }

    /// The second way to update (Windows), with no installer: the signed program file is
    /// downloaded, the running one is renamed aside (Windows allows that) and the new one takes
    /// its place; the program registers itself again (`setup`) and this service steps aside,
    /// so the watchdog starts it on the new file. Used when the installer failed once.
    #[cfg(windows)]
    fn update_by_swap(self: &Arc<Self>) -> Result<String> {
        use vimora_update::Target;
        let rel = vimora_update::latest()?;
        if !rel.is_newer() {
            return Ok(format!(
                "VIMORA {} — eng so'nggi versiya",
                vimora_update::current()
            ));
        }
        let _lock = UpdateLock::take()?;
        let v = rel.version.clone();
        let last = std::sync::Mutex::new(u64::MAX);
        let progress = |done: u64, total: u64| {
            if total == 0 {
                return;
            }
            let pct = (done * 100 / total).min(100);
            let mut l = last.lock().unwrap();
            if *l != pct {
                *l = pct;
                self.inner.lock().unwrap().busy =
                    Some(format!("VIMORA {v} yuklanmoqda (2-usul) {pct}%"));
            }
        };
        let pkg =
            vimora_update::download_target(&rel, Target::StudentBinary, &update_dir(), &progress)?;
        self.swap_in(&pkg.path, &rel.version)
    }

    /// The program file at `file` (already checked against the signed list) replaces the
    /// running one. Both ways to get the file (downloaded here, or sent by the teacher) end here.
    #[cfg(windows)]
    fn swap_in(self: &Arc<Self>, file: &std::path::Path, version: &str) -> Result<String> {
        let exe = std::env::current_exe()?;
        let dir = exe.parent().context("dastur papkasi yo'q")?.to_path_buf();
        let new = dir.join("vimora-student.new");
        std::fs::copy(file, &new).context("yangi fayl nusxalanmadi")?;
        // A program file is megabytes: anything small is not one.
        if std::fs::metadata(&new).map_or(0, |m| m.len()) < 1_000_000 {
            let _ = std::fs::remove_file(&new);
            bail!("yuklangan fayl noto'g'ri");
        }
        if self.shield.protected_now() {
            // Under the freeze the new file would be thrown away at the next restart.
            self.shield
                .queue_commit(vec![dir.to_string_lossy().into_owned()]);
        }
        self.inner.lock().unwrap().busy = Some(format!("VIMORA {version} o'rnatilmoqda (2-usul)"));
        let tries = PendingUpdate::load()
            .filter(|p| p.version == version)
            .map_or(0, |p| p.tries)
            + 1;
        PendingUpdate {
            version: version.to_string(),
            at: now_secs(),
            tries,
            reported: true,
        }
        .save();
        let _ = std::fs::remove_file(update_dir().join("install-result.txt"));
        // Files left by earlier swaps (the ones still in use stay).
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n.starts_with("vimora-student.old-") && n.ends_with(".exe") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let ticks = now_secs();
        let old = dir.join(format!("vimora-student.old-{ticks}.exe"));
        std::fs::rename(&exe, &old).context("eski faylni chetga surib bo'lmadi")?;
        if let Err(e) = std::fs::rename(&new, &exe) {
            let _ = std::fs::rename(&old, &exe);
            bail!("yangi faylni joyiga qo'yib bo'lmadi: {e}");
        }
        // The registrations (service, start-up, firewall …), as the installer would make them.
        match sh::quiet(std::process::Command::new(&exe).arg("setup")).spawn() {
            Ok(mut child) => {
                let t0 = std::time::Instant::now();
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) if t0.elapsed() < Duration::from_secs(90) => {
                            std::thread::sleep(Duration::from_millis(500));
                        }
                        _ => {
                            let _ = child.kill();
                            break;
                        }
                    }
                }
            }
            Err(e) => tracing::warn!("setup after the swap: {e}"),
        }
        let _ = std::fs::write(update_dir().join("install-result.txt"), "0");
        // Step aside: the watchdog starts the service again, now from the new file.
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(2));
            tracing::info!("new program file in place: restarting the service");
            std::process::exit(0);
        });
        Ok(format!(
            "VIMORA {version} o'rnatildi — qayta ishga tushmoqda"
        ))
    }

    /// A fresh look at pending updates: counts and the detailed list (kept for the teacher).
    fn refresh_updates(self: &Arc<Self>) -> Result<String> {
        let info = updates::details()?;
        let apps_pending = updates::apps_pending().ok();
        let os = info.items.len() as u32;
        let mut i = self.inner.lock().unwrap();
        i.os_updates = Some(os);
        if apps_pending.is_some() {
            i.app_updates = apps_pending;
        }
        let rev = i.updates_info.as_ref().map_or(1, |(r, _)| r + 1);
        i.updates_info = Some((rev, info));
        Ok(format!(
            "Yangilanishlar: tizim {os} ta, dasturlar {} ta",
            apps_pending.unwrap_or(0)
        ))
    }

    /// A fresh application list (with the available versions), kept for the teacher.
    fn refresh_apps(self: &Arc<Self>) -> Result<String> {
        let list = apps::list(&self.shield.store().app_updates)?;
        let n = list.len();
        let pending = list.iter().filter(|a| a.available.is_some()).count() as u32;
        let mut i = self.inner.lock().unwrap();
        let rev = i.apps.as_ref().map_or(1, |(r, _)| r + 1);
        i.apps = Some((rev, list));
        i.app_updates = Some(pending);
        Ok(format!("{n} ta dastur topildi"))
    }

    /// Looks for updates and applications shortly after start and every two hours, so the
    /// teacher's lists are there at once (a look takes up to a minute on Windows).
    pub fn prefetch(self: &Arc<Self>) {
        // A stuck installer is stopped and reported (looked at every 20 s).
        let watcher = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(20));
            stop_stuck_installer();
            watcher.check_pending_update();
        });
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(90));
            loop {
                if me.inner.lock().unwrap().busy.is_none() {
                    if let Err(e) = me.refresh_apps() {
                        tracing::debug!("prefetch apps: {e:#}");
                    }
                    if let Err(e) = me.refresh_updates() {
                        tracing::debug!("prefetch updates: {e:#}");
                    }
                }
                std::thread::sleep(Duration::from_secs(2 * 3600));
            }
        });
    }

    /// The kept update list, for the agent (`IpcReq::UpdatesInfo`).
    pub fn updates_info(&self) -> Option<(u64, vimora_core::UpdatesInfo)> {
        self.inner.lock().unwrap().updates_info.clone()
    }

    /// The student's own "check for updates" (tray window): the same signed-only update, now.
    pub fn update_from_student(self: &Arc<Self>) -> Result<String> {
        if let Some(b) = self.inner.lock().unwrap().busy.clone() {
            return Ok(b);
        }
        // In the background: the window follows it through `update_state`, the same progress
        // the teacher sees.
        self.job("VIMORA yangilanishi tekshirilmoqda", |e| e.run_update())
    }

    /// `update_vimora`, with its outcome kept for the student's window.
    fn run_update(self: &Arc<Self>) -> Result<String> {
        let res = self.update_vimora();
        self.inner.lock().unwrap().update_note = Some(match &res {
            Ok(m) => (true, m.clone()),
            Err(e) => (false, format!("{e:#}")),
        });
        res
    }

    /// One update state for everyone (the teacher's drawer and the student's window): what is
    /// running now, and how the last attempt ended.
    pub fn update_state(&self) -> (Option<String>, Option<(bool, String)>) {
        let i = self.inner.lock().unwrap();
        let busy = i
            .busy
            .clone()
            .filter(|b| b.to_lowercase().contains("vimora"))
            .or_else(|| PendingUpdate::load().and_then(|p| install_running(&p.version)));
        (busy, i.update_note.clone())
    }

    /// An installer the teacher sent over the network (for computers without internet): the
    /// signature of its list and its checksum are checked here, so a fake one is refused.
    pub fn install_pushed(
        self: &Arc<Self>,
        file: &std::path::Path,
        sums: &str,
        sig: &str,
    ) -> Result<String> {
        let res = self.install_pushed_inner(file, sums, sig);
        // Shown as "busy" while it runs; nobody else clears it.
        self.inner.lock().unwrap().busy = None;
        if let Ok(m) = &res {
            if !m.contains("o'rnatilmoqda") {
                self.push(true, m.clone());
            }
        }
        res
    }

    fn install_pushed_inner(
        self: &Arc<Self>,
        file: &std::path::Path,
        sums: &str,
        sig: &str,
    ) -> Result<String> {
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .context("fayl nomi yo'q")?;
        let data = std::fs::read(file).context("yangilanish faylini o'qib bo'lmadi")?;
        let version = vimora_update::verify_package(&name, &data, sums, sig)?;
        if !vimora_update::is_newer(&version, vimora_update::current()) {
            return Ok(format!(
                "VIMORA {} — eng so'nggi versiya",
                vimora_update::current()
            ));
        }
        if let Some(m) = install_running(&version).or_else(|| installed_waiting_restart(&version)) {
            return Ok(m);
        }
        let _lock = UpdateLock::take()?;
        vimora_update::clear_old(&update_dir());
        // Our own copy in the service's folder (the student cannot change it after the check).
        let path = vimora_update::save(&update_dir(), &name, &data)?;
        vimora_update::verify_package(&name, &std::fs::read(&path)?, sums, sig)?;
        // The bare program file (the second way): swapped in, no installer.
        if name.ends_with("-win-x64.bin") {
            #[cfg(windows)]
            return self.swap_in(&path, &version);
            #[cfg(not(windows))]
            bail!("bu fayl faqat Windows uchun");
        }
        self.start_install(&path, &version)
    }

    /// Starts a checked installer and remembers it (see `check_pending_update`).
    fn start_install(self: &Arc<Self>, path: &std::path::Path, version: &str) -> Result<String> {
        if self.shield.protected_now() {
            if !cfg!(windows) {
                bail!(
                    "Muzlatish yoqilgan: VIMORA {version} ni o'rnatish uchun avval uni o'chiring"
                );
            }
            // The freeze would throw the new files away at the next restart (the PC would fall
            // back to the old version every time): the new service commits them once the
            // installer is done.
            if let Some(dir) = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_string_lossy().into_owned()))
            {
                self.shield.queue_commit(vec![dir]);
            }
        }
        self.inner.lock().unwrap().busy = Some(format!("VIMORA {version} o'rnatilmoqda"));
        let tries = PendingUpdate::load()
            .filter(|p| p.version == version)
            .map_or(0, |p| p.tries)
            + 1;
        PendingUpdate {
            version: version.to_string(),
            at: now_secs(),
            tries,
            reported: false,
        }
        .save();
        vimora_update::install_student(path)?;
        // The installer replaces this service when it works. When it fails, the teacher hears
        // it at once (not only at the next update check).
        let me = self.clone();
        std::thread::spawn(move || {
            for _ in 0..180 {
                std::thread::sleep(Duration::from_secs(5));
                if let Some(code) = vimora_update::install_result(&update_dir()) {
                    if code != 0 {
                        me.check_pending_update();
                    }
                    return;
                }
            }
            me.check_pending_update();
        });
        Ok(format!("VIMORA {version} o'rnatilmoqda"))
    }

    /// Runs `f` on a background thread; the outcome arrives later through [`status`].
    fn job(
        self: &Arc<Self>,
        label: &str,
        f: impl FnOnce(&Arc<Engine>) -> Result<String> + Send + 'static,
    ) -> Result<String> {
        {
            let mut i = self.inner.lock().unwrap();
            if let Some(b) = &i.busy {
                bail!("hozir boshqa jarayon ketmoqda: {b}");
            }
            i.busy = Some(label.to_string());
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let res = f(&me);
            me.inner.lock().unwrap().busy = None;
            match res {
                Ok(m) => me.push(true, m),
                Err(e) => me.push(false, format!("{e:#}")),
            }
        });
        // Nothing to report yet: the teacher sees the progress; the result comes when the
        // computer has finished.
        Ok(String::new())
    }

    pub fn execute(self: &Arc<Self>, cmd: PrivCommand) -> Result<String> {
        let msg = match cmd {
            PrivCommand::Freeze { action, restart } => {
                let msg = self.shield.apply(action)?;
                self.refresh_freeze();
                if restart {
                    sh::restart_soon()?;
                    format!("{msg} — qayta yuklanmoqda")
                } else {
                    msg
                }
            }
            PrivCommand::SetUpdatePolicy(p) => {
                let msg = updates::set_policy(p)?;
                self.commit(&updates::policy_touched());
                self.shield.set_vimora_auto(p.vimora);
                msg
            }
            PrivCommand::UpdateVimora => {
                // Already updating by itself: not an error for the teacher.
                let running = self.inner.lock().unwrap().busy.clone();
                match running {
                    Some(b) if b.to_lowercase().contains("vimora") => {
                        format!("{b} (allaqachon boshlangan)")
                    }
                    _ => self.job("VIMORA yangilanmoqda", |e| e.run_update())?,
                }
            }
            PrivCommand::CheckUpdates => {
                self.job("Yangilanishlar tekshirilmoqda", |e| e.refresh_updates())?
            }
            PrivCommand::InstallUpdates { os, apps, restart } => {
                if self.shield.protected_now() {
                    // Installing on the overlay would vanish: commit cycle instead.
                    let msg = self.shield.queue(Task::InstallUpdates { os, apps })?;
                    self.refresh_freeze();
                    if restart {
                        sh::restart_soon()?;
                    }
                    return Ok(msg);
                }
                self.job("Yangilanishlar o'rnatilmoqda", move |e| {
                    let report = updates::install(os, apps, &e.shield.store().app_updates)?;
                    {
                        let mut i = e.inner.lock().unwrap();
                        if os {
                            i.os_updates = Some(0);
                        }
                        if apps {
                            i.app_updates = Some(0);
                        }
                    }
                    if restart && updates::reboot_required() {
                        sh::restart_soon()?;
                        return Ok(format!("{report} — qayta yuklanmoqda"));
                    }
                    Ok(report)
                })?
            }
            PrivCommand::Power(a) => {
                if a == PowerAction::Logoff {
                    bail!("seansdan chiqarish foydalanuvchi agentida bajariladi");
                }
                system::power(a)?;
                format!("{a:?}")
            }
            PrivCommand::SetNetPolicy(p) => {
                save_policy("net-policy.json", &p);
                let mut net = self.net.lock().unwrap();
                let msg = net.apply(p)?;
                self.commit(&net.touched());
                msg
            }
            PrivCommand::ListApps => {
                // The list kept from the last look goes out at once (a fresh revision makes the
                // agent send it again); a new look follows in the background.
                {
                    let mut i = self.inner.lock().unwrap();
                    if let Some((rev, list)) = i.apps.take() {
                        i.apps = Some((rev + 1, list));
                    }
                }
                self.job("Dasturlar ro'yxati olinmoqda", |e| e.refresh_apps())?
            }
            PrivCommand::InstallUpdateIds(ids) => {
                if self.shield.protected_now() {
                    // Installing on the overlay would vanish: commit cycle instead.
                    let msg = self.shield.queue(Task::InstallUpdateIds(ids))?;
                    self.refresh_freeze();
                    return Ok(msg);
                }
                self.job("Yangilanishlar o'rnatilmoqda", move |e| {
                    let report = updates::install_ids(&ids);
                    let _ = e.refresh_updates();
                    report
                })?
            }
            PrivCommand::UpgradeApps(ids) => {
                if self.shield.protected_now() {
                    let msg = self.shield.queue(Task::UpgradeApps(ids))?;
                    self.refresh_freeze();
                    return Ok(msg);
                }
                self.job("Dasturlar yangilanmoqda", move |e| {
                    // The list is looked at again whatever came of it: what went in loses its
                    // update button, what failed keeps it.
                    // Which one is being updated, and how far: the teacher draws a bar.
                    let report = apps::upgrade(&ids, &|i, n, id| {
                        e.inner.lock().unwrap().busy = Some(format!(
                            "Dasturlar yangilanmoqda: {id} ({}/{n}) {}%",
                            i + 1,
                            i * 100 / n.max(1)
                        ));
                    });
                    let _ = e.refresh_apps();
                    report
                })?
            }
            PrivCommand::SetUac(on) => set_uac(on)?,
            PrivCommand::UninstallVimora => {
                remove_vimora()?;
                crate::layout::text(
                    "Uninstaller started; removal completion is not yet confirmed",
                    "Деинсталлятор запущен; завершение удаления ещё не подтверждено",
                )
                .into()
            }
            PrivCommand::UninstallApp(id) => self.job("Dastur o'chirilmoqda", move |e| {
                let msg = apps::uninstall(&id)?;
                // A fresh list goes to the teacher (the removed one is gone from it).
                if let Ok(list) = apps::list(&e.shield.store().app_updates) {
                    let mut i = e.inner.lock().unwrap();
                    let rev = i.apps.as_ref().map_or(1, |(r, _)| r + 1);
                    i.apps = Some((rev, list));
                }
                Ok(msg)
            })?,
            PrivCommand::SetShadowPassword(pw) => {
                self.shield.set_password(&pw)?;
                String::new()
            }
            PrivCommand::ServiceControl { name, start } => {
                crate::secinfo::service_control(&name, start)?
            }
            PrivCommand::RunScript(code) => crate::secinfo::run_script(&code)?,
            PrivCommand::SetAccessPolicy(a) => {
                save_policy("access-policy.json", &a);
                let sites = {
                    let mut net = self.net.lock().unwrap();
                    let m = net.set_allow(&a.allow_sites)?;
                    self.commit(&net.touched());
                    m
                };
                let fw = crate::firewall::apply(a.internet_off, &a.ports)?;
                self.commit(&crate::firewall::touched());
                format!("{sites}; {fw}")
            }
            PrivCommand::SetDevicePolicy(p) => {
                let msg = crate::devices::apply(&p)?;
                self.commit(&crate::devices::touched());
                msg
            }
            PrivCommand::SetShieldEngine(e) => {
                let msg = self.shield.set_engine(e);
                self.refresh_freeze();
                msg
            }
            PrivCommand::SetStudentLock(lock) => {
                crate::persistent_lock::set_with(lock, |p| self.shield.commit_file_checked(p))?;
                "Persistent lock settings saved".into()
            }
            PrivCommand::SetStudentLockV2(lock) => {
                crate::persistent_lock::set_v2_with(lock, |p| self.shield.commit_file_checked(p))?;
                "Persistent lock settings saved".into()
            }
            PrivCommand::SetStudentLockPolicy(policy) => {
                crate::persistent_lock::set_policy_with(policy, |p| {
                    self.shield.commit_file_checked(p)
                })?;
                "Startup lock policy saved".into()
            }
            // Handled by the service itself (it owns the pairing); nothing to do in the engine.
            PrivCommand::Unpair => "Unpaired from the teacher".into(),
            PrivCommand::ListChanges => self.refresh_changes()?,
            PrivCommand::CommitPaths(paths) => {
                let msg = self.shield.commit_paths(&paths)?;
                let _ = self.refresh_changes();
                msg
            }
            PrivCommand::SetAppUpdates(changes) => {
                self.shield.set_app_updates(&changes);
                let touched = apps::apply(&changes)?;
                self.commit(&touched);
                if let Some((rev, list)) = self.inner.lock().unwrap().apps.as_mut() {
                    for a in list.iter_mut() {
                        if let Some((_, on)) = changes.iter().find(|(id, _)| *id == a.id) {
                            a.updates = *on;
                        }
                    }
                    *rev += 1;
                }
                let off = changes.iter().filter(|(_, on)| !on).count();
                format!(
                    "Dastur yangilanishlari: {} ta o'zgardi ({off} ta o'chirildi)",
                    changes.len()
                )
            }
            PrivCommand::SetPersistentFolders(folders) => self.shield.set_persistent(folders)?,
            PrivCommand::RenameComputer { name, restart } => {
                if !vimora_core::valid_computer_name(&name) {
                    bail!("noto'g'ri nom: 1–15 ta harf, raqam yoki '-'");
                }
                if cfg!(windows) && self.shield.protected_now() {
                    let msg = self.shield.queue(Task::Rename { name })?;
                    if restart {
                        sh::restart_soon()?;
                    }
                    return Ok(msg);
                }
                system::rename_computer(&name)?;
                self.commit(&sh::Touched {
                    files: system::rename_touched(),
                    registry: vec![],
                });
                if restart && cfg!(windows) {
                    sh::restart_soon()?;
                }
                format!(
                    "Kompyuter nomi: {name}{}",
                    if cfg!(windows) {
                        " (qayta yuklangandan keyin)"
                    } else {
                        ""
                    }
                )
            }
        };
        self.refresh_freeze();
        Ok(msg)
    }

    pub fn enforce_net(&self) {
        self.net.lock().unwrap().enforce();
    }

    pub fn status(&self) -> PrivStatus {
        let stale = self
            .inner
            .lock()
            .unwrap()
            .freeze_checked
            .is_none_or(|t| t.elapsed() > Duration::from_secs(20));
        if stale {
            self.refresh_freeze();
        }
        let store = self.shield.store();
        let mut i = self.inner.lock().unwrap();
        PrivStatus {
            freeze: i.freeze,
            shield_usage: i.shield_usage,
            shield_note: i.shield_note.clone(),
            os_updates: i.os_updates,
            app_updates: i.app_updates,
            // While an installer runs (after the job itself ended): still "o'rnatilmoqda".
            busy: i
                .busy
                .clone()
                .or_else(|| PendingUpdate::load().and_then(|p| install_running(&p.version))),
            queued: store.queue.len() as u32,
            persistent_folders: store.persistent,
            apps: i.apps.clone(),
            events: std::mem::take(&mut i.events),
        }
    }

    /// Service start: persistent folders, app-update holds, and an unfinished commit cycle.
    pub fn resume(self: &Arc<Self>) {
        // The blocks the teacher set work without the teacher: what was set last is put back
        // (and watched again) as soon as the service starts.
        if let Some(p) = load_policy::<vimora_core::NetPolicy>("net-policy.json") {
            if let Err(e) = self.net.lock().unwrap().apply(p) {
                tracing::warn!("restoring the net policy: {e:#}");
            }
        }
        if let Some(a) = load_policy::<vimora_core::AccessPolicy>("access-policy.json") {
            let sites = self.net.lock().unwrap().set_allow(&a.allow_sites);
            if let Err(e) = sites.and_then(|_| crate::firewall::apply(a.internet_off, &a.ports)) {
                tracing::warn!("restoring the access policy: {e:#}");
            }
        }
        let store = self.shield.store();
        // Package-manager holds/pins may live in places the overlay rolled back: re-apply.
        let prefs: Vec<(String, bool)> = store
            .app_updates
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        if !prefs.is_empty() {
            if let Err(e) = apps::apply(&prefs) {
                tracing::warn!("re-applying app update holds: {e:#}");
            }
        }
        let me = self.clone();
        let events = self.shield.on_boot(move |task| match task {
            Task::InstallUpdates { os, apps } => {
                updates::install(*os, *apps, &me.shield.store().app_updates)
            }
            Task::Rename { name } => {
                system::rename_computer(name).map(|_| format!("Kompyuter nomi: {name}"))
            }
            Task::InstallUpdateIds(ids) => updates::install_ids(ids),
            Task::UpgradeApps(ids) => apps::upgrade(ids, &|_, _, _| {}),
        });
        for (ok, m) in events {
            self.push(ok, m);
        }
        self.flush_commits();
        // The service starts again after an update: say whether the new version arrived.
        self.check_pending_update();
    }

    /// Commits files an update left in the Shadow overlay (see `update_vimora`).
    pub fn flush_commits(&self) {
        for (ok, m) in self.shield.flush_commits() {
            self.push(ok, m);
        }
    }
}

/// Where the service keeps downloaded installers.
fn update_dir() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        std::path::PathBuf::from(
            std::env::var_os("ProgramData").unwrap_or_else(|| "C:\\ProgramData".into()),
        )
        .join("Vimora")
        .join("updates")
    }
    #[cfg(not(windows))]
    {
        std::path::PathBuf::from("/var/cache/vimora")
    }
}

/// An installer for `version` (or newer) was started a moment ago and has not finished: do not
/// start another one (the service, the scheduled task and the teacher may all try).
fn install_running(version: &str) -> Option<String> {
    let p = PendingUpdate::load()?;
    // An installer takes well under a minute; one that left no result in 6 minutes is gone.
    let fresh = now_secs().saturating_sub(p.at) < 6 * 60;
    let done = vimora_update::install_result(&update_dir()).is_some();
    (fresh && !done && !vimora_update::is_newer(version, &p.version)).then(|| {
        // Where the installer is, in words ("… · sozlanmoqda").
        let step = match install_step().as_deref() {
            Some("start") | Some("files") => "fayllar almashtirilmoqda",
            Some("restart") | Some("setup") => "sozlanmoqda",
            Some("done") => "tugatilmoqda",
            _ => "",
        };
        if step.is_empty() {
            format!("VIMORA {} o'rnatilmoqda", p.version)
        } else {
            format!("VIMORA {} o'rnatilmoqda · {step}", p.version)
        }
    })
}

/// The step the installer wrote last (`install-step.txt`), and how long ago.
fn install_step() -> Option<String> {
    std::fs::read_to_string(update_dir().join("install-step.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Seconds since the installer last moved (its step file was written), or since it was started.
fn install_idle_secs() -> Option<u64> {
    let p = PendingUpdate::load()?;
    let touched = std::fs::metadata(update_dir().join("install-step.txt"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(p.at, |d| d.as_secs().max(p.at));
    Some(now_secs().saturating_sub(touched))
}

/// An installer that has not moved for 4 minutes and left no result is stuck: it is stopped and
/// the failure is recorded (code 124), so the update can start again and the teacher is told.
pub fn stop_stuck_installer() {
    if vimora_update::install_result(&update_dir()).is_some() {
        return;
    }
    let Some(idle) = install_idle_secs() else {
        return;
    };
    if idle < 4 * 60 {
        return;
    }
    tracing::warn!("installer stuck for {idle} s: stopping it");
    #[cfg(windows)]
    {
        let _ = sh::run("taskkill", &["/F", "/IM", "vimora-*-windows-x64-setup.exe"]);
        let _ = sh::run("taskkill", &["/F", "/IM", "uninstall.exe"]);
        let _ = sh::run("schtasks", &["/delete", "/tn", "Vimora Update", "/f"]);
    }
    let _ = std::fs::write(update_dir().join("install-result.txt"), "124");
}

/// Policies kept next to the service's own state (outside the freeze: ProgramData\\Vimora /
/// /etc/vimora), so they come back after a restart with no teacher around.
fn policy_path(name: &str) -> std::path::PathBuf {
    crate::service::config_path().with_file_name(name)
}

fn save_policy<T: Serialize>(name: &str, value: &T) {
    if let Ok(j) = serde_json::to_string(value) {
        let path = policy_path(name);
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = vimora_core::fsutil::write_atomic(&path, j.as_bytes());
    }
}

/// What is kept blocked on this computer, from the saved policies: (sites, words, SafeSearch,
/// internet off / only listed sites). The same files `resume` puts back at every start.
pub fn block_summary() -> (usize, usize, bool, bool) {
    let net: vimora_core::NetPolicy = load_policy("net-policy.json").unwrap_or_default();
    let access: vimora_core::AccessPolicy = load_policy("access-policy.json").unwrap_or_default();
    (
        net.domains.len(),
        net.keywords.len(),
        net.safe_search,
        access.internet_off || !access.allow_sites.is_empty() || !access.ports.is_empty(),
    )
}

fn load_policy<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    vimora_core::fsutil::read_json(&policy_path(name))
}

/// The installer for `version` (or newer) already finished well, only this service still runs
/// the old program: no second install — the service steps aside so the new one starts (the
/// watchdog task starts it within a minute).
fn installed_waiting_restart(version: &str) -> Option<String> {
    let p = PendingUpdate::load()?;
    let fresh = now_secs().saturating_sub(p.at) < 60 * 60;
    let ok = vimora_update::install_result(&update_dir()) == Some(0);
    if !(fresh && ok && !vimora_update::is_newer(version, &p.version)) {
        return None;
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(2));
        tracing::info!("new version installed: restarting the service on it");
        std::process::exit(0);
    });
    Some(format!(
        "VIMORA {} o'rnatildi — qayta ishga tushmoqda",
        p.version
    ))
}

/// Only one download + install start at a time (service, scheduled task, teacher push). A lock
/// older than 5 minutes is left over from a crash and is taken over.
struct UpdateLock(std::path::PathBuf);

impl UpdateLock {
    fn take() -> Result<Self> {
        let path = update_dir().join("update.lock");
        let _ = std::fs::create_dir_all(update_dir());
        let stale = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(5 * 60));
        if stale {
            let _ = std::fs::remove_file(&path);
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| anyhow::anyhow!("VIMORA allaqachon yangilanmoqda"))?;
        Ok(Self(path))
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The teacher removes Vimora from this computer. The uninstaller runs apart from the service
/// (it ends the service): a direct privileged child on Windows, a transient unit on Ubuntu.
fn remove_vimora() -> Result<()> {
    #[cfg(windows)]
    {
        let un = crate::layout::here()
            .map(|d| d.join("uninstall.exe"))
            .filter(|p| p.exists())
            .context(crate::layout::text(
                "uninstall.exe is missing. Install the student program using the installer before requesting removal.",
                "Не найден uninstall.exe. Ученик должен быть установлен установщиком, а не запущен как отдельный EXE.",
            ))?;
        // Already running in the privileged service after authenticating the teacher.
        // NSIS makes its own temporary copy before removing the installation. Starting it
        // directly needs no new SYSTEM task or persistent registration.
        let mut command = std::process::Command::new(&un);
        command
            .args(["/S", "/BYTEACHER"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let mut child = sh::quiet(&mut command)
            .spawn()
            .context(crate::layout::text(
                "Could not start the uninstaller",
                "Не удалось запустить деинсталлятор",
            ))?;
        tracing::info!(
            pid = child.id(),
            "teacher-authorized uninstaller started; completion not yet confirmed"
        );
        std::thread::spawn(move || {
            if let Err(error) = child.wait() {
                tracing::warn!(%error, "could not observe uninstaller exit");
            }
        });
        Ok(())
    }
    #[cfg(not(windows))]
    {
        sh::run_ok(
            "systemd-run",
            &[
                "--collect",
                "--quiet",
                "--setenv=DEBIAN_FRONTEND=noninteractive",
                "apt-get",
                "-o",
                "DPkg::Lock::Timeout=600",
                "purge",
                "-y",
                "vimora-student",
            ],
        )?;
        Ok(())
    }
}

/// `vimora-student update-now`: the scheduled task's update check (as SYSTEM, at start-up and
/// every few hours) — works even when the service itself is stuck.
pub fn update_now() -> Result<()> {
    let e = Engine::new();
    e.auto_update();
    Ok(())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// An update whose installer was started (kept in the update folder, which the write filters
/// leave alone), so the next service start / check can confirm it arrived.
#[derive(Serialize, Deserialize, Default)]
struct PendingUpdate {
    version: String,
    at: u64,
    tries: u32,
    /// The failure was already reported to the teacher.
    reported: bool,
}

impl PendingUpdate {
    fn file() -> std::path::PathBuf {
        update_dir().join("pending.json")
    }

    fn load() -> Option<Self> {
        vimora_core::fsutil::read_json(&Self::file())
    }

    fn save(&self) {
        let _ = std::fs::create_dir_all(update_dir());
        if let Ok(j) = serde_json::to_string(self) {
            let _ = vimora_core::fsutil::write_atomic(&Self::file(), j.as_bytes());
        }
    }

    fn clear() {
        let _ = std::fs::remove_file(Self::file());
    }
}

/// Windows: UAC on or off through the policy values (the same ones Group Policy sets). `EnableLUA`
/// takes effect after a restart; the prompt values at once. The key is kept through the write
/// filter (see the UWF exclusions).
fn set_uac(on: bool) -> Result<String> {
    #[cfg(windows)]
    {
        const KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
        let (lua, admin, secure) = if on { (1, 5, 1) } else { (0, 0, 0) };
        for (name, v) in [
            ("EnableLUA", lua),
            ("ConsentPromptBehaviorAdmin", admin),
            ("PromptOnSecureDesktop", secure),
        ] {
            sh::run_ok(
                "reg",
                &[
                    "add",
                    KEY,
                    "/v",
                    name,
                    "/t",
                    "REG_DWORD",
                    "/d",
                    &v.to_string(),
                    "/f",
                ],
            )?;
        }
        Ok(if on {
            "UAC enabled; restart the computer to apply".into()
        } else {
            "UAC disabled; restart the computer to apply".into()
        })
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        bail!("UAC faqat Windowsda bor")
    }
}
