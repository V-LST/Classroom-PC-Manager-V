//! The privileged Vimora service (`vimora-student service`), running as SYSTEM / root.
//!
//! It **pins** the public key of the first teacher the PC pairs with (in a file only
//! administrators can write) and executes privileged commands only when they carry that
//! teacher's signature for the current session. Talks to the user-session agent over
//! `127.0.0.1:47802`. `vimora-student unpair` (admin) forgets the teacher.

use crate::privileged::{Engine, PrivStatus};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tracing::{info, warn};
use vimora_core::{
    auth::{self, TeacherKey},
    net::{read_msg, write_msg},
    PrivCommand,
};

#[cfg(test)]
mod lock_compatibility_tests {
    use super::*;

    #[test]
    fn pairing_saved_field_stays_console_key() {
        let config = ServiceConfig {
            teacher_key: Some("key".into()),
        };
        let value = serde_json::to_value(&config).unwrap();
        assert_eq!(value["console_key"], "key");
        assert!(value.get("teacher_key").is_none());
        for field in ["console_key", "teacher_key"] {
            let config: ServiceConfig =
                serde_json::from_value(serde_json::json!({field: "key"})).unwrap();
            assert_eq!(config.teacher_key.as_deref(), Some("key"));
        }
    }

    #[test]
    fn ipc_lock_variant_indices_never_move() {
        let index = |bytes: Vec<u8>| u32::from_le_bytes(bytes[..4].try_into().unwrap());
        assert_eq!(
            index(bincode::serialize(&IpcReq::StudentLockState).unwrap()),
            11
        );
        assert_eq!(
            index(
                bincode::serialize(&IpcReq::TryStudentUnlock {
                    code: "1234".into()
                })
                .unwrap()
            ),
            12
        );
        assert_eq!(
            index(bincode::serialize(&IpcReq::StudentLockStateV2).unwrap()),
            13
        );
        assert_eq!(
            index(
                bincode::serialize(&IpcReq::TryStudentPassword {
                    password: "secret".into()
                })
                .unwrap()
            ),
            14
        );
        assert_eq!(
            index(bincode::serialize(&IpcResp::StudentLockState(None)).unwrap()),
            8
        );
        assert_eq!(
            index(bincode::serialize(&IpcResp::StudentUnlock(false)).unwrap()),
            9
        );
        assert_eq!(
            index(
                bincode::serialize(&IpcResp::StudentLockStateV2 {
                    lock: None,
                    password: false
                })
                .unwrap()
            ),
            10
        );
        assert_eq!(index(bincode::serialize(&IpcReq::BootHealth).unwrap()), 15);
        assert_eq!(
            index(
                bincode::serialize(&IpcResp::BootHealth {
                    version: "test".into(),
                    health: crate::persistent_lock::BootHealth {
                        policy_enabled: false,
                        active_lock: false,
                        same_boot: None,
                        restore_failed: false,
                    },
                })
                .unwrap()
            ),
            11
        );
        assert!(!format!(
            "{:?}",
            IpcReq::TryStudentPassword {
                password: "secret".into()
            }
        )
        .contains("secret"));
    }
}

pub const DEFAULT_PORT: u16 = 47802;

#[derive(Clone, Serialize, Deserialize)]
pub enum IpcReq {
    /// Which teacher this PC is paired with (None = not paired yet).
    Pin,
    /// Check a teacher's session signature; pairs with it if the PC isn't paired yet.
    VerifyServer {
        teacher_key: TeacherKey,
        student_nonce: Vec<u8>,
        teacher_nonce: Vec<u8>,
        sig: Vec<u8>,
    },
    Privileged {
        /// Which verified teacher session the command belongs to.
        student_nonce: Vec<u8>,
        counter: u64,
        payload: Vec<u8>,
        sig: Vec<u8>,
    },
    Status,
    // Append-only: an older service must keep understanding the requests it knows.
    /// Shadow overlay content found by the last list / commit.
    Changes,
    /// The lock screen is up (`true`) or gone: switch the system's ways out off / back on.
    Kiosk(bool),
    /// An installer the teacher sent over the network (saved by the agent at `path`) with the
    /// signed list that vouches for it. The service checks the signature itself.
    InstallUpdate {
        path: String,
        sums: String,
        sig: String,
    },
    /// The tray window's "check for updates": installs a newer signed release now.
    UpdateNow,
    /// The kept list of pending system updates (and its revision).
    UpdatesInfo,
    /// The Vimora update state shared by the teacher's drawer and the student's window.
    UpdateState,
    /// What the service keeps blocked (sites, words, internet): read from its saved policies, so
    /// it is right straight after a restart, before the teacher says anything.
    BlockState,
    /// Redacted, machine-wide persistent lock. No verifier is exposed to local programs.
    StudentLockState,
    /// Tries an offline PIN under the service's durable rate limit.
    TryStudentUnlock {
        code: String,
    },
    /// Password-aware state, appended without altering the legacy PIN layout.
    StudentLockStateV2,
    TryStudentPassword {
        password: String,
    },
    /// Read-only boot-policy health; does not trigger restoration.
    BootHealth,
}

// Never format an offline PIN/password, even if a future diagnostic logs the request.
impl std::fmt::Debug for IpcReq {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IpcReq")
            .field("kind", &std::mem::discriminant(self))
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IpcResp {
    Pin(Option<TeacherKey>),
    Verified(bool),
    Done {
        ok: bool,
        message: String,
    },
    Status(PrivStatus),
    Changes(Option<Vec<vimora_core::ChangeInfo>>),
    // Append-only.
    UpdatesInfo(Option<(u64, vimora_core::UpdatesInfo)>),
    /// (what is running now, how the last attempt ended: ok + text).
    UpdateState(Option<String>, Option<(bool, String)>),
    /// (blocked sites, blocked words, SafeSearch on, internet off or only listed sites allowed).
    BlockState(usize, usize, bool, bool),
    StudentLockState(Option<vimora_core::StudentLock>),
    StudentUnlock(bool),
    StudentLockStateV2 {
        lock: Option<vimora_core::StudentLock>,
        password: bool,
    },
    BootHealth {
        version: String,
        health: crate::persistent_lock::BootHealth,
    },
}

/// The service's persistent state: the teacher this PC obeys.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceConfig {
    /// Hex public key of the paired teacher program (saved as "console_key" by 0.3.27 and
    /// older: still read).
    #[serde(rename = "console_key", alias = "teacher_key")]
    pub teacher_key: Option<String>,
}

impl ServiceConfig {
    fn load() -> Self {
        vimora_core::fsutil::read_json(&config_path()).unwrap_or_default()
    }

    fn save(&self) -> Result<()> {
        let path = config_path();
        std::fs::create_dir_all(path.parent().unwrap())?;
        vimora_core::fsutil::write_atomic(&path, serde_json::to_string_pretty(self)?.as_bytes())?;
        restrict(&path)
    }

    fn pinned(&self) -> Option<TeacherKey> {
        self.teacher_key.as_deref().and_then(auth::key_from_hex)
    }
}

/// Trust-on-first-use pairing, persisted by the service.
struct Pairing(Mutex<ServiceConfig>);

impl Pairing {
    /// Forgets the teacher: the next one found is paired.
    fn clear(&self) {
        let mut c = self.0.lock().unwrap();
        c.teacher_key = None;
        if let Err(e) = c.save() {
            warn!("cannot save pairing: {e:#}");
        }
    }

    fn get(&self) -> Option<TeacherKey> {
        self.0.lock().unwrap().pinned()
    }

    /// True if `key` is (now) the paired teacher.
    fn accept(&self, key: &TeacherKey) -> bool {
        let mut c = self.0.lock().unwrap();
        match c.pinned() {
            Some(k) => k == *key,
            None => {
                c.teacher_key = Some(auth::to_hex(key));
                if let Err(e) = c.save() {
                    warn!("cannot save pairing: {e:#}");
                }
                info!("paired with teacher {}", auth::fingerprint(key));
                true
            }
        }
    }
}

pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("VIMORA_SERVICE_CONFIG") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        let pd = std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into());
        PathBuf::from(pd).join("Vimora").join("service.json")
    }
    #[cfg(not(windows))]
    PathBuf::from("/etc/vimora/service.json")
}

pub fn port() -> u16 {
    std::env::var("VIMORA_SERVICE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT)
}

/// Agent side: one request/response round-trip.
pub async fn call(req: IpcReq) -> Result<IpcResp> {
    let long = matches!(
        req,
        IpcReq::Privileged { .. } | IpcReq::InstallUpdate { .. } | IpcReq::UpdateNow
    );
    let mut s = tokio::time::timeout(
        Duration::from_secs(2),
        TcpStream::connect(("127.0.0.1", port())),
    )
    .await
    .context(crate::layout::text(
        "The Classroom PC manager service did not respond",
        "Служба Classroom PC manager не ответила",
    ))??;
    write_msg(&mut s, &req).await?;
    let wait = if long {
        Duration::from_secs(900)
    } else {
        Duration::from_secs(10)
    };
    tokio::time::timeout(wait, read_msg(&mut s))
        .await
        .context(crate::layout::text(
            "The Classroom PC manager service did not respond",
            "Служба Classroom PC manager не ответила",
        ))?
}

/// Verified teacher sessions (student nonce → last accepted counter). Several agents can share
/// one service (multiple users logged in, or test setups), so each keeps its own session.
#[derive(Default)]
struct Sessions {
    map: std::collections::HashMap<Vec<u8>, (u64, std::time::Instant)>,
}

impl Sessions {
    const MAX: usize = 64;

    fn add(&mut self, nonce: Vec<u8>) {
        if self.map.len() >= Self::MAX {
            // Drop the oldest session.
            if let Some(oldest) = self
                .map
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| k.clone())
            {
                self.map.remove(&oldest);
            }
        }
        self.map.insert(nonce, (0, std::time::Instant::now()));
    }
}

/// Safe to run without elevation: no setup, policy writes, or credential output.
pub fn diagnose_startup() -> Result<()> {
    println!("Classroom PC manager {}", env!("CARGO_PKG_VERSION"));
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()?
            .to_string_lossy()
            .replace('\'', "''");
        // Emit only task health and path equality, not user names, paths or task XML.
        let (ok, output) = crate::sh::script(&format!(
            "$ErrorActionPreference = 'Stop'; \
             foreach ($n in 'Vimora Service','Vimora Student','Vimora Service Watchdog') {{ \
               $t = Get-ScheduledTask -TaskName $n -ErrorAction SilentlyContinue; \
               if ($null -eq $t) {{ Write-Output ($n + ': missing'); continue }}; \
               $i = Get-ScheduledTaskInfo -TaskName $n; \
               $same = @($t.Actions | Where-Object {{ $_.Execute.Trim('\"') -eq '{exe}' }}).Count -gt 0; \
               Write-Output ($n + ': enabled=' + $t.Settings.Enabled + '; state=' + $t.State + \
                 '; current_binary=' + $same + '; last_result=' + $i.LastTaskResult) }}"
        ))?;
        print!("{output}");
        if !ok {
            println!("Task inspection failed; retry diagnosis as administrator.");
        }
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    // The legacy read-only request does not trigger restoration or write state.
    match rt.block_on(call(IpcReq::StudentLockState)) {
        Ok(IpcResp::StudentLockState(lock)) => {
            println!("Local service: available; active_lock={}", lock.is_some())
        }
        Ok(_) => println!("Local service: responded, lock state unavailable"),
        Err(_) => println!("Local service: unavailable"),
    }
    match rt.block_on(call(IpcReq::BootHealth)) {
        Ok(IpcResp::BootHealth { version, health }) => {
            println!("Local service: version={version}; policy_enabled={}; active_lock={}; same_boot={:?}; restore_failed={}",
                health.policy_enabled, health.active_lock, health.same_boot, health.restore_failed);
        }
        Ok(IpcResp::Done { .. }) => println!("Boot health: persistent state could not be read"),
        _ => println!("Boot health: unavailable (service may be an older build)"),
    }
    Ok(())
}

pub fn run() -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(serve(Pairing(Mutex::new(ServiceConfig::load()))))
}

/// `vimora-student unpair`: forget the teacher (the next one found is paired).
pub fn unpair() -> Result<()> {
    ServiceConfig::default().save()?;
    let _ = crate::config::forget_pin();
    println!("O'qituvchi bilan bog'lanish o'chirildi. Keyingi topilgan o'qituvchi bilan qayta bog'lanadi.");
    Ok(())
}

async fn serve(pairing: Pairing) -> Result<()> {
    // Bind first: the watchdog starts a second copy every few minutes, and it must exit before
    // touching anything (resuming a commit cycle, updating…).
    let listener = TcpListener::bind(("127.0.0.1", port())).await?;
    info!("VIMORA service listening on 127.0.0.1:{}", port());
    cleanup_old_binaries();
    exit_when_replaced();
    // An uninstall that waited for the freeze to be switched off.
    std::thread::spawn(crate::purge::finish_pending);
    // The agent is started again in the user's session if the student ends it somehow.
    crate::guard::keep_agent_running();
    #[cfg(windows)]
    {
        // Not on a computer under the write filter (see `main`): it stays as it was.
        std::thread::spawn(|| {
            if crate::shield::Shield::new().protected_now() {
                tracing::info!("write filter is on: no watcher, no folder permissions");
                return;
            }
            crate::guard::keep_guard_running();
            harden_install_dir();
        });
    }
    std::thread::spawn(ensure_updater_tasks);
    crate::power::keep_awake();
    // Restore before accepting IPC: the first state read must not race the boot-policy commit.
    if let Err(e) = tokio::task::spawn_blocking(|| {
        let startup = crate::persistent_lock::on_service_start();
        if let Err(e) = &startup {
            tracing::warn!("boot lock restore: {e:#}");
        }
        let locked =
            startup.is_err() || crate::persistent_lock::state().map_or(true, |s| s.is_some());
        if let Err(e) = crate::kiosk::set(locked) {
            tracing::warn!("kiosk release: {e:#}");
        }
    })
    .await
    {
        tracing::warn!("boot lock worker: {e}");
    }
    let engine = Engine::new();
    #[cfg(windows)]
    {
        let e = engine.clone();
        std::thread::spawn(move || report_bugcheck(&e));
    }
    // Updates and applications looked up in advance: the teacher's lists come at once.
    engine.prefetch();
    // A computer still in the old folder moves to the new one (only while not frozen).
    {
        let e = engine.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(20));
            crate::layout::migrate(e.shield().protected_now());
        });
    }
    {
        let e = engine.clone();
        std::thread::spawn(move || e.resume());
    }
    {
        let e = engine.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(20)).await;
                let e = e.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    e.enforce_net();
                    e.reconcile();
                })
                .await;
            }
        });
    }
    {
        // Self-update from GitHub: a minute after start, then every 30 minutes (a PC that
        // was asleep or offline catches up as soon as it can).
        let e = engine.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(60));
            loop {
                e.auto_update();
                std::thread::sleep(Duration::from_secs(30 * 60));
            }
        });
    }
    let session: Arc<Mutex<Sessions>> = Arc::default();
    let pairing = Arc::new(pairing);
    loop {
        let (mut s, _) = listener.accept().await?;
        let (pairing, engine, session) = (pairing.clone(), engine.clone(), session.clone());
        tokio::spawn(async move {
            let Ok(req) = vimora_core::net::read_msg_max::<_, IpcReq>(&mut s, 1 << 20).await else {
                return;
            };
            let resp = handle(req, &pairing, &engine, &session).await;
            let _ = write_msg(&mut s, &resp).await;
        });
    }
}

/// The Windows installer renames running executables to `*.old.exe` before replacing them.
fn cleanup_old_binaries() {
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    {
        for n in ["vimora-student.old.exe", "vimora-teacher.old.exe"] {
            let _ = std::fs::remove_file(dir.join(n));
        }
        // Files earlier updates moved aside ("vimora-student.old-<n>.exe"); those still running
        // can't be deleted and are left for later.
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n.starts_with("vimora-") && n.contains(".old-") && n.ends_with(".exe") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

/// The update check on its own schedule (`vimora-student update-now` as SYSTEM, apart from the
/// service) must always be there: written again at every start (a frozen PC may have rolled it
/// back, an older version may have pointed it elsewhere).
fn ensure_updater_tasks() {
    #[cfg(windows)]
    {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        // The PowerShell updater of 0.3.22–0.3.26 is replaced by the program itself.
        if let Some(dir) = exe.parent() {
            let _ = std::fs::remove_file(dir.join("vimora-update.ps1"));
        }
        let tr = format!("\"{}\" update-now", exe.display());
        for (name, schedule) in [
            ("Vimora Updater", &["/sc", "hourly", "/mo", "4"][..]),
            (
                "Vimora Updater Boot",
                &["/sc", "onstart", "/delay", "0005:00"][..],
            ),
        ] {
            // Always written again: points at the current program, whatever an older version
            // registered there.
            let mut args = vec!["/create", "/tn", name, "/tr", &tr];
            args.extend_from_slice(schedule);
            args.extend_from_slice(&["/ru", "SYSTEM", "/rl", "HIGHEST", "/f"]);
            if let Err(e) = crate::sh::run_ok("schtasks", &args) {
                tracing::warn!("updater task {name}: {e:#}");
            }
        }
    }
}

/// Windows: the program's folder can be read and run by everyone but only changed by SYSTEM
/// (the service): an administrator can no longer delete or replace the files after ending the
/// processes. Owner SYSTEM too, so the permissions cannot be rewritten from the folder's
/// Security tab. The "Files" folder stays writable (the teacher's files, the student's work).
/// The installer (run by hand) takes ownership back first, see `vimora.nsi`.
#[cfg(windows)]
fn harden_install_dir() {
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
    else {
        return;
    };
    if std::env::var_os("VIMORA_SERVICE_PORT").is_some() {
        return; // a test copy
    }
    // A frozen computer (the write filter is on) forgets every change at the next start: the
    // permissions are not rewritten there at every boot (they are set when it is thawed).
    if crate::shield::Shield::new().protected_now() {
        tracing::info!("install folder permissions: skipped (the volume is frozen)");
        return;
    }
    tracing::info!("install folder permissions: setting");
    let d = dir.to_string_lossy().into_owned();
    let all = format!("{d}\\*");
    let files = dir.join("Files").to_string_lossy().into_owned();
    let run = |args: &[&str]| {
        let _ = crate::sh::run("icacls", args);
    };
    run(&[&d, "/setowner", "*S-1-5-18", "/T", "/C"]);
    run(&[&d, "/inheritance:r"]);
    run(&[
        &d,
        "/grant:r",
        "*S-1-5-18:(OI)(CI)F",
        "*S-1-5-32-544:(OI)(CI)RX",
        "*S-1-5-32-545:(OI)(CI)RX",
    ]);
    run(&[&all, "/reset", "/T", "/C"]);
    if std::path::Path::new(&files).is_dir() {
        run(&[&files, "/grant:r", "*S-1-5-32-545:(OI)(CI)M"]);
    }
}

/// Windows: after a blue screen the teacher is told which stop code it was (and the dump file),
/// once per crash. The write filter excludes the dump folder and the event logs, so the trace
/// is still there after the restart.
#[cfg(windows)]
fn report_bugcheck(engine: &Arc<Engine>) {
    std::thread::sleep(Duration::from_secs(45));
    let script = "$e = Get-WinEvent -FilterHashtable @{LogName='System'; \
        ProviderName='Microsoft-Windows-WER-SystemErrorReporting'; Id=1001} -MaxEvents 1 \
        -ErrorAction SilentlyContinue; if ($e) { $e.TimeCreated.ToString('o'); $e.Message }";
    let Ok((true, out)) = crate::sh::script(script) else {
        return;
    };
    let mut lines = out.lines();
    let (Some(when), rest) = (
        lines.next().map(str::trim),
        lines.collect::<Vec<_>>().join(" "),
    ) else {
        return;
    };
    if when.is_empty() {
        return;
    }
    let seen = config_path().with_file_name("bugcheck.seen");
    if std::fs::read_to_string(&seen).is_ok_and(|s| s.trim() == when) {
        return;
    }
    let _ = std::fs::write(&seen, when);
    let text: String = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    engine.notify(
        false,
        format!(
            "Kompyuter ko'k ekran (BSOD) bilan qayta yuklangan ({}): {}",
            when.chars().take(19).collect::<String>().replace('T', " "),
            text.chars().take(260).collect::<String>()
        ),
    );
}

/// An update installed a new version while this service kept running the old one (the
/// installer moves running files aside): start the new one and exit.
fn exit_when_replaced() {
    crate::selfcheck::watch("service", |_exe| {
        #[cfg(windows)]
        {
            // Exit first is not possible here (we'd be gone): ask the task to start the new
            // copy shortly after we left (it can't bind while we still hold the port).
            let _ = std::process::Command::new("cmd.exe")
                .args([
                    "/c",
                    "timeout /t 3 /nobreak >nul & schtasks /run /tn \"Vimora Service\"",
                ])
                .spawn();
        }
        std::process::exit(0);
    });
}

async fn handle(
    req: IpcReq,
    pairing: &Pairing,
    engine: &Arc<Engine>,
    session: &Mutex<Sessions>,
) -> IpcResp {
    match req {
        IpcReq::Pin => IpcResp::Pin(pairing.get()),
        IpcReq::VerifyServer {
            teacher_key,
            student_nonce,
            teacher_nonce,
            sig,
        } => {
            // Signature first, so a forged hello can't pair the PC with a fake teacher.
            let was = pairing.get();
            let ok = auth::verify_welcome(&teacher_key, &student_nonce, &teacher_nonce, &sig)
                && pairing.accept(&teacher_key);
            if ok && was.is_none() {
                // Newly paired: keep it on a frozen PC too.
                engine.keep_files(&[config_path()]);
            }
            if ok {
                session.lock().unwrap().add(student_nonce);
            }
            IpcResp::Verified(ok)
        }
        IpcReq::Privileged {
            student_nonce,
            counter,
            payload,
            sig,
        } => {
            let Some(teacher) = pairing.get() else {
                return IpcResp::Done {
                    ok: false,
                    message: "o'qituvchi bilan bog'lanmagan".into(),
                };
            };
            let cmd = {
                let mut s = session.lock().unwrap();
                let Some((last_counter, _)) = s.map.get_mut(&student_nonce) else {
                    return IpcResp::Done {
                        ok: false,
                        message: "o'qituvchi sessiyasi yo'q".into(),
                    };
                };
                if counter <= *last_counter
                    || !auth::verify_priv(&teacher, &student_nonce, counter, &payload, &sig)
                {
                    warn!("rejected privileged command (bad signature or replay)");
                    return IpcResp::Done {
                        ok: false,
                        message: "imzo noto'g'ri — buyruq rad etildi".into(),
                    };
                }
                *last_counter = counter;
                match bincode::deserialize::<PrivCommand>(&payload) {
                    Ok(c) => c,
                    Err(e) => {
                        return IpcResp::Done {
                            ok: false,
                            message: format!("noto'g'ri buyruq: {e}"),
                        }
                    }
                }
            };
            info!("privileged: {cmd:?}");
            if cmd == PrivCommand::Unpair {
                pairing.clear();
                // Released for good, also on a frozen PC.
                engine.keep_files(&[config_path()]);
                session.lock().unwrap().map.clear();
                return IpcResp::Done {
                    ok: true,
                    message: "Kompyuter o'qituvchidan ajratildi".into(),
                };
            }
            let e = engine.clone();
            match tokio::task::spawn_blocking(move || e.execute(cmd)).await {
                Ok(Ok(m)) => IpcResp::Done {
                    ok: true,
                    message: m,
                },
                Ok(Err(err)) => IpcResp::Done {
                    ok: false,
                    message: format!("{err:#}"),
                },
                Err(err) => IpcResp::Done {
                    ok: false,
                    message: err.to_string(),
                },
            }
        }
        IpcReq::StudentLockState => {
            match tokio::task::spawn_blocking(crate::persistent_lock::state).await {
                Ok(Ok(lock)) => IpcResp::StudentLockState(lock),
                Ok(Err(e)) => IpcResp::Done {
                    ok: false,
                    message: format!("{e:#}"),
                },
                Err(e) => IpcResp::Done {
                    ok: false,
                    message: e.to_string(),
                },
            }
        }
        IpcReq::BootHealth => {
            match tokio::task::spawn_blocking(crate::persistent_lock::boot_health).await {
                Ok(Ok(health)) => IpcResp::BootHealth {
                    version: env!("CARGO_PKG_VERSION").into(),
                    health,
                },
                _ => IpcResp::Done {
                    ok: false,
                    message: "Boot health unavailable".into(),
                },
            }
        }
        IpcReq::StudentLockStateV2 => {
            match tokio::task::spawn_blocking(crate::persistent_lock::refreshed_state_v2).await {
                Ok(Ok((lock, password))) => IpcResp::StudentLockStateV2 { lock, password },
                Ok(Err(e)) => IpcResp::Done {
                    ok: false,
                    message: format!("{e:#}"),
                },
                Err(e) => IpcResp::Done {
                    ok: false,
                    message: e.to_string(),
                },
            }
        }
        IpcReq::TryStudentUnlock { code } | IpcReq::TryStudentPassword { password: code } => {
            let e = engine.clone();
            match tokio::task::spawn_blocking(move || {
                crate::persistent_lock::try_unlock(&code, |p| e.shield().commit_file_checked(p))
            })
            .await
            {
                Ok(Ok(opened)) => IpcResp::StudentUnlock(opened),
                Ok(Err(err)) => IpcResp::Done {
                    ok: false,
                    message: format!("{err:#}"),
                },
                Err(err) => IpcResp::Done {
                    ok: false,
                    message: err.to_string(),
                },
            }
        }
        IpcReq::Changes => IpcResp::Changes(engine.changes()),
        IpcReq::Kiosk(on) => {
            match tokio::task::spawn_blocking(move || {
                // Unauthenticated local IPC must not release a persistent lock's policies.
                let persistent = crate::persistent_lock::state().map_or(true, |s| s.is_some());
                crate::kiosk::set(on || persistent)
            })
            .await
            {
                Ok(Ok(())) => IpcResp::Done {
                    ok: true,
                    message: String::new(),
                },
                Ok(Err(e)) => IpcResp::Done {
                    ok: false,
                    message: format!("{e:#}"),
                },
                Err(e) => IpcResp::Done {
                    ok: false,
                    message: e.to_string(),
                },
            }
        }
        IpcReq::InstallUpdate { path, sums, sig } => {
            let e = engine.clone();
            let res = tokio::task::spawn_blocking(move || {
                e.install_pushed(std::path::Path::new(&path), &sums, &sig)
            })
            .await;
            match res {
                Ok(Ok(message)) => IpcResp::Done { ok: true, message },
                Ok(Err(e)) => IpcResp::Done {
                    ok: false,
                    message: format!("{e:#}"),
                },
                Err(e) => IpcResp::Done {
                    ok: false,
                    message: e.to_string(),
                },
            }
        }
        IpcReq::UpdatesInfo => IpcResp::UpdatesInfo(engine.updates_info()),
        IpcReq::BlockState => {
            let (d, k, s, i) = crate::privileged::block_summary();
            IpcResp::BlockState(d, k, s, i)
        }
        IpcReq::UpdateState => {
            let (busy, last) = engine.update_state();
            IpcResp::UpdateState(busy, last)
        }
        IpcReq::UpdateNow => {
            let e = engine.clone();
            match tokio::task::spawn_blocking(move || e.update_from_student()).await {
                Ok(Ok(message)) => IpcResp::Done { ok: true, message },
                Ok(Err(e)) => IpcResp::Done {
                    ok: false,
                    message: format!("{e:#}"),
                },
                Err(e) => IpcResp::Done {
                    ok: false,
                    message: e.to_string(),
                },
            }
        }
        IpcReq::Status => {
            // The write filter's own tools can be slow (or stuck) around a restart: the answer
            // never waits for them longer than a few seconds, the last known status is given
            // instead, so the agent keeps seeing the service as alive.
            static LAST: Mutex<Option<crate::privileged::PrivStatus>> = Mutex::new(None);
            let e = engine.clone();
            let job = tokio::task::spawn_blocking(move || e.status());
            match tokio::time::timeout(Duration::from_secs(4), job).await {
                Ok(Ok(st)) => {
                    *LAST.lock().unwrap() = Some(st.clone());
                    IpcResp::Status(st)
                }
                _ => {
                    tracing::warn!("status: the write filter did not answer in time");
                    IpcResp::Status(LAST.lock().unwrap().clone().unwrap_or_default())
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// `vimora-student setup`: writes configs and registers the service (run elevated by installers).

pub fn setup(server: Option<String>, name: Option<String>) -> Result<()> {
    // Service state (pairing), writable only by SYSTEM/Administrators (root).
    let path = config_path();
    if !path.exists() {
        ServiceConfig::default().save()?;
    }
    restrict(&path)?;
    // Re-running setup (every update does) keeps what an earlier install configured.
    let cfg = crate::config::load().merge_cli(server, name);
    let cpath = crate::config::save(&cfg)?;
    println!("agent: {}\nservice: {}", cpath.display(), path.display());
    register()
}

#[cfg(windows)]
pub(crate) fn restrict(path: &std::path::Path) -> Result<()> {
    let p = path.to_string_lossy();
    crate::sh::run_ok(
        "icacls",
        &[
            &p,
            "/inheritance:r",
            "/grant:r",
            "*S-1-5-18:F",
            "*S-1-5-32-544:F",
        ],
    )?;
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn restrict(path: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(windows)]
fn register() -> Result<()> {
    let exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let tr = format!("\"{exe}\" service");
    crate::sh::run_ok(
        "schtasks",
        &[
            "/create",
            "/tn",
            "Vimora Service",
            "/tr",
            &tr,
            "/sc",
            "onstart",
            "/ru",
            "SYSTEM",
            "/rl",
            "HIGHEST",
            "/f",
        ],
    )?;
    // Restart if it ever stops: re-run every minute as a watchdog (a second instance exits on bind).
    let _ = crate::sh::run(
        "schtasks",
        &[
            "/create",
            "/tn",
            "Vimora Service Watchdog",
            "/tr",
            &tr,
            "/sc",
            "minute",
            "/mo",
            "1",
            "/ru",
            "SYSTEM",
            "/rl",
            "HIGHEST",
            "/f",
        ],
    );
    // schtasks' defaults would stop the service on battery power (laptops!), never start it
    // there, and kill it after 3 days: lift all of that. And the student program itself: started
    // by the scheduler the moment any user signs in (earlier than the Run key, which waits for
    // the desktop), restarted if it dies; two copies starting together settle it between
    // themselves (`single.rs`). One PowerShell run for both (each start of it takes seconds).
    let agent_exe = exe.replace('\'', "''");
    let (ok, out) = crate::sh::script(&format!(
        "$ErrorActionPreference = 'Stop'; \
         $s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries \
         -ExecutionTimeLimit ([TimeSpan]::Zero) -StartWhenAvailable -MultipleInstances IgnoreNew \
         -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1); \
         $a = New-ScheduledTaskAction -Execute '{agent_exe}' -Argument 'run'; \
         $t = New-ScheduledTaskTrigger -AtLogOn; \
         $p = New-ScheduledTaskPrincipal -GroupId 'S-1-5-32-545' -RunLevel Limited; \
         Register-ScheduledTask -TaskName 'Vimora Student' -Action $a -Trigger $t -Principal $p \
           -Settings $s -Force | Out-Null; \
         $v = Get-ScheduledTask -TaskName 'Vimora Student'; \
         if ($v.Actions.Execute -ne '{agent_exe}' -or $v.Actions.Arguments -ne 'run' -or \
             -not $v.Settings.Enabled -or $v.Triggers.CimClass.CimClassName -notcontains 'MSFT_TaskLogonTrigger') {{ \
           throw 'Student sign-in startup verification failed' }}; \
         foreach ($n in 'Vimora Service','Vimora Service Watchdog') {{ \
           try {{ Set-ScheduledTask -TaskName $n -Settings $s -ErrorAction Stop | Out-Null }} \
           catch {{ Write-Warning ('Task settings: ' + $n) }} }}"
    ))
    .unwrap_or((false, String::new()));
    if !ok {
        tracing::warn!("task settings: {}", crate::sh::tail(&out, 2));
    }
    let registration = register_rest(&exe);
    // Already running (the installer started it right after swapping the files): fine.
    let _ = crate::sh::run("schtasks", &["/run", "/tn", "Vimora Service"]);
    registration?;
    if !ok {
        anyhow::bail!("{}", crate::layout::text(
            "Could not register Windows sign-in startup. Retry student setup as administrator.",
            "Не удалось настроить запуск при входе в Windows. Повторите установку ученика с правами администратора."
        ));
    }
    println!(
        "{}",
        crate::layout::text(
            "Student startup registered successfully.",
            "Автозапуск программы ученика настроен."
        )
    );
    Ok(())
}

/// The rest of a student install, done here (not by the installer) so that moving Vimora to
/// another folder (see `layout::migrate`) registers everything again the same way.
#[cfg(windows)]
fn register_rest(exe: &str) -> Result<()> {
    let file_menu = crate::send_to_teacher::register(exe);
    let sh = |cmd: &str, args: &[&str]| {
        if let Err(e) = crate::sh::run_ok(cmd, args) {
            tracing::warn!(
                "setup: {cmd} {}: {e:#}",
                args.first().copied().unwrap_or("")
            );
        }
    };
    let quiet = |cmd: &str, args: &[&str]| {
        let _ = crate::sh::run(cmd, args);
    };
    let dir = std::path::Path::new(exe)
        .parent()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Names used up to 0.3.27.
    const RUN: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    quiet("reg", &["delete", RUN, "/v", "VimoraAgent", "/f"]);
    quiet("schtasks", &["/delete", "/tn", "Vimora Agent", "/f"]);
    quiet(
        "netsh",
        &[
            "advfirewall",
            "firewall",
            "delete",
            "rule",
            "name=Vimora Agent",
        ],
    );
    // Started in every user's session at sign-in (it needs the desktop).
    let quoted = format!("\"{exe}\"");
    crate::sh::run_ok(
        "reg",
        &[
            "add",
            RUN,
            "/v",
            "VimoraStudent",
            "/t",
            "REG_SZ",
            "/d",
            &quoted,
            "/f",
        ],
    )?;
    // Discovery beacons and "Skanerlash" from the teacher.
    quiet(
        "netsh",
        &[
            "advfirewall",
            "firewall",
            "delete",
            "rule",
            "name=Vimora Student",
        ],
    );
    let program = format!("program={exe}");
    sh(
        "netsh",
        &[
            "advfirewall",
            "firewall",
            "add",
            "rule",
            "name=Vimora Student",
            "dir=in",
            "action=allow",
            "protocol=UDP",
            "localport=47800",
            &program,
        ],
    );
    ensure_updater_tasks();
    // Files the teacher sends land in Vimora's own folder; the student may open and save them.
    let files = format!("{dir}\\Files");
    let _ = std::fs::create_dir_all(&files);
    quiet("icacls", &[&files, "/grant", "*S-1-5-32-545:(OI)(CI)M"]);
    // The entry in the program list: hidden, and without "Uninstall" — only the teacher removes
    // Vimora from a student computer.
    const UN: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Vimora";
    let uninstall = format!("\"{dir}\\uninstall.exe\"");
    let icon = format!("{dir}\\vimora.ico");
    for (name, value) in [
        ("DisplayName", vimora_ui::PRODUCT_NAME),
        ("DisplayVersion", vimora_update::current()),
        ("Publisher", "VEYMAY"),
        ("DisplayIcon", icon.as_str()),
        ("InstallLocation", dir.as_str()),
        ("UninstallString", uninstall.as_str()),
        ("URLInfoAbout", vimora_update::PROJECT_PAGE),
    ] {
        sh(
            "reg",
            &["add", UN, "/v", name, "/t", "REG_SZ", "/d", value, "/f"],
        );
    }
    for name in ["NoModify", "NoRepair", "NoRemove", "SystemComponent"] {
        sh(
            "reg",
            &["add", UN, "/v", name, "/t", "REG_DWORD", "/d", "1", "/f"],
        );
    }
    file_menu
}

#[cfg(not(windows))]
fn register() -> Result<()> {
    let exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let unit = format!(
        "[Unit]\nDescription=Vimora privileged service (freeze, updates, NetControl)\nAfter=network-online.target\n\n\
         [Service]\nExecStart={exe} service\nRestart=always\nRestartSec=3\n\n[Install]\nWantedBy=multi-user.target\n"
    );
    std::fs::write("/etc/systemd/system/vimora-service.service", unit)?;
    crate::sh::run_ok("systemctl", &["daemon-reload"])?;
    crate::sh::run_ok("systemctl", &["enable", "vimora-service"])?;
    // `restart`, not `start`: after an update the old service must make way for the new one.
    crate::sh::run_ok("systemctl", &["restart", "vimora-service"])?;
    println!("vimora-service.service yoqildi");
    Ok(())
}
