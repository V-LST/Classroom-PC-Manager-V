//! Machine-wide signed-teacher lock and opt-in once-per-OS-boot policy.
//! Local IPC only reads redacted state or attempts an offline credential under a durable budget.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use vimora_core::{PasswordVerifier, StudentLock, StudentLockPolicy, StudentLockV2};

static IO: Mutex<()> = Mutex::new(());
// A failed startup commit must remain visibly locked even when the old disk record is unlocked.
static STARTUP_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
// The service may survive sleep/resume, and a transient startup failure must be retried.
static BOOT_CHECK: Mutex<Option<std::time::Instant>> = Mutex::new(None);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    // Retain the old JSON layout so installed PIN records continue to work.
    lock: Option<StudentLock>,
    failures: u32,
    blocked_until: u64,
    password: Option<PasswordVerifier>,
    boot_policy: Option<StudentLockPolicy>,
    last_boot: Option<String>,
    /// Distinguish an explicit opt-out from an active legacy record awaiting migration.
    boot_policy_disabled: bool,
}

pub fn path() -> PathBuf {
    crate::service::config_path()
        .parent()
        .expect("service configuration directory")
        .join("persistent-lock")
        .join("state.json")
}

fn load(path: &Path) -> Result<Record> {
    match std::fs::read(path) {
        Ok(data) => serde_json::from_slice(&data).context(crate::layout::text(
            "Persistent lock state is corrupt; contact the teacher or administrator",
            "Состояние постоянной блокировки повреждено; обратитесь к учителю или администратору",
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Record::default()),
        Err(e) => Err(e).context(crate::layout::text(
            "Could not read persistent lock state",
            "Не удалось прочитать состояние постоянной блокировки",
        )),
    }
}

fn save(path: &Path, record: &Record) -> Result<()> {
    let dir = path.parent().context(crate::layout::text(
        "Lock directory missing",
        "Отсутствует папка блокировки",
    ))?;
    std::fs::create_dir_all(dir)?;
    // Unit tests exercise persistence with an unprivileged temporary directory; never mutate
    // its ACL to SYSTEM/admin-only. Production always applies the protected-directory ACL.
    #[cfg(not(test))]
    crate::service::restrict(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    // Protect the directory before writing verifiers or temporary files.
    vimora_core::fsutil::write_atomic(path, &serde_json::to_vec(record)?)?;
    #[cfg(not(test))]
    crate::service::restrict(path)?;
    Ok(())
}

fn save_committed(
    path: &Path,
    record: &Record,
    commit: &impl Fn(&Path) -> Result<()>,
) -> Result<()> {
    let previous = std::fs::read(path).ok();
    save(path, record)?;
    if let Err(e) = commit(path) {
        if let Some(previous) = previous {
            vimora_core::fsutil::write_atomic(path, &previous)?;
        } else {
            std::fs::remove_file(path)?;
        }
        return Err(e).context(crate::layout::text(
            "Persistent lock could not be committed through disk protection",
            "Не удалось сохранить постоянную блокировку через защиту диска",
        ));
    }
    Ok(())
}

fn validate(lock: &StudentLock) -> Result<()> {
    if lock.title.len() > 4096 || lock.message.len() > 16384 || lock.icon.len() > 32 {
        bail!(
            "{}",
            crate::layout::text("Lock text is too long", "Слишком длинный текст блокировки")
        );
    }
    let no_pin = lock.hash.is_empty() && lock.salt.is_empty();
    if !no_pin
        && (!(4..=8).contains(&lock.digits)
            || !(16..=64).contains(&lock.salt.len())
            || lock.hash.len() != 32)
    {
        bail!(
            "{}",
            crate::layout::text(
                "Invalid lock credential format",
                "Неверный формат пароля блокировки"
            )
        );
    }
    Ok(())
}

fn validate_v2(lock: &StudentLockV2) -> Result<()> {
    validate(&lock.lock)?;
    if let Some(password) = &lock.password {
        if !password.valid() || !lock.lock.hash.is_empty() || !lock.lock.salt.is_empty() {
            bail!(
                "{}",
                crate::layout::text(
                    "Invalid lock credential format",
                    "Неверный формат пароля блокировки"
                )
            );
        }
    }
    Ok(())
}

pub fn set_with(lock: Option<StudentLock>, commit: impl Fn(&Path) -> Result<()>) -> Result<()> {
    set_v2_with(
        lock.map(|lock| StudentLockV2 {
            lock,
            password: None,
        }),
        commit,
    )
}

pub fn set_v2_with(
    lock: Option<StudentLockV2>,
    commit: impl Fn(&Path) -> Result<()>,
) -> Result<()> {
    let _guard = IO.lock().unwrap();
    let boot = if let Some(lock) = &lock {
        validate_v2(lock)?;
        Some(boot_id()?)
    } else {
        None
    };
    set_at(&path(), lock, boot, &commit)?;
    STARTUP_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

fn set_at(
    path: &Path,
    lock: Option<StudentLockV2>,
    boot: Option<String>,
    commit: &impl Fn(&Path) -> Result<()>,
) -> Result<()> {
    if let Some(lock) = &lock {
        validate_v2(lock)?;
    }
    // Signed teacher writes are also a recovery path for corrupted records.
    let mut record = load(path).unwrap_or_default();
    if let Some(lock) = &lock {
        if lock.password.is_some() || !lock.lock.hash.is_empty() {
            record.boot_policy_disabled = false;
            record.boot_policy = Some(StudentLockPolicy {
                always_lock_on_boot: true,
                lock: lock.clone(),
            });
            record.last_boot = Some(boot.context("Missing OS boot identity")?);
        }
    }
    record.lock = lock.as_ref().map(|l| l.lock.clone());
    record.password = lock.and_then(|l| l.password);
    record.failures = 0;
    record.blocked_until = 0;
    // Unlock is temporary; only explicit policy removal disables future boot locks.
    save_committed(path, &record, commit)
}

/// Read-only UI state; neither a short PIN verifier nor a password verifier leaves the service.
pub fn state_v2() -> Result<(Option<StudentLock>, bool)> {
    let _guard = IO.lock().unwrap();
    if STARTUP_FAILED.load(std::sync::atomic::Ordering::SeqCst) {
        bail!("{}", crate::layout::text("Boot lock recovery failed; contact the teacher or administrator", "Не удалось восстановить блокировку при загрузке; обратитесь к учителю или администратору"));
    }
    let record = load(&path())?;
    let password = record.password.is_some() && record.lock.is_some();
    let mut lock = record.lock;
    if let Some(lock) = &mut lock {
        let has_pin = !lock.hash.is_empty();
        lock.salt.clear();
        lock.hash.clear();
        if !has_pin || password {
            lock.digits = 0;
        }
    }
    Ok((lock, password))
}

/// Service-side state read: retry boot restoration after transient startup failures.
/// Never use process restart as a reason to restore an already unlocked same-boot lock.
pub fn refreshed_state_v2() -> Result<(Option<StudentLock>, bool)> {
    {
        let mut last = BOOT_CHECK.lock().unwrap();
        if last.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(5)) {
            // Serialize checks, including failures, so concurrent IPC cannot hammer storage.
            *last = Some(std::time::Instant::now());
            restore_boot(false)?;
        }
    }
    state_v2()
}

/// Read-only health flags. No credentials, boot identifier or custom text leave the service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootHealth {
    pub policy_enabled: bool,
    pub active_lock: bool,
    pub same_boot: Option<bool>,
    pub restore_failed: bool,
}

pub fn boot_health() -> Result<BootHealth> {
    let _guard = IO.lock().unwrap();
    let record = load(&path())?;
    Ok(BootHealth {
        policy_enabled: record
            .boot_policy
            .as_ref()
            .is_some_and(|p| p.always_lock_on_boot),
        active_lock: record.lock.is_some(),
        same_boot: boot_id()
            .ok()
            .map(|boot| record.last_boot.as_ref() == Some(&boot)),
        restore_failed: STARTUP_FAILED.load(std::sync::atomic::Ordering::SeqCst),
    })
}

pub fn state() -> Result<Option<StudentLock>> {
    state_v2().map(|s| s.0)
}

fn attempt(
    path: &Path,
    code: &str,
    now: u64,
    commit: &impl Fn(&Path) -> Result<()>,
) -> Result<bool> {
    let mut record = load(path)?;
    let Some(lock) = &record.lock else {
        return Ok(false);
    };
    if now < record.blocked_until || (record.password.is_none() && lock.hash.is_empty()) {
        return Ok(false);
    }
    // Persist first, including malformed input; expensive KDF work cannot reset the budget.
    record.failures = record.failures.saturating_add(1);
    if record.failures.is_multiple_of(5) {
        record.blocked_until = now.saturating_add((30 * u64::from(record.failures / 5)).min(300));
    }
    save_committed(path, &record, commit)?;
    let lock = record.lock.as_ref().unwrap();
    let valid = if let Some(password) = &record.password {
        password.verify(code)
    } else {
        vimora_core::pin::valid(code)
            && code.len() == lock.digits as usize
            && vimora_core::pin::verify(&lock.salt, &lock.hash, code)
    };
    if valid {
        record.lock = None;
        record.password = None;
        record.failures = 0;
        record.blocked_until = 0;
        save_committed(path, &record, commit)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn try_unlock(code: &str, commit: impl Fn(&Path) -> Result<()>) -> Result<bool> {
    let _guard = IO.lock().unwrap();
    attempt(&path(), code, crate::agent::now_secs(), &commit)
}

/// OS-owned boot identity, not process uptime or wall clock (which would relock on restart).
fn boot_id() -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        let id = id.trim();
        if id.len() != 36 {
            bail!(
                "{}",
                crate::layout::text(
                    "Invalid OS boot identity",
                    "Неверный идентификатор загрузки ОС"
                )
            );
        }
        Ok(id.to_owned())
    }
    #[cfg(windows)]
    {
        // SYSTEM_BOOT_ENVIRONMENT_INFORMATION begins with the boot GUID. NtQuery is read-only.
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn NtQuerySystemInformation(
                class: u32,
                info: *mut std::ffi::c_void,
                len: u32,
                returned: *mut u32,
            ) -> i32;
        }
        let mut info = [0u64; 4];
        let status = unsafe {
            NtQuerySystemInformation(
                90,
                info.as_mut_ptr().cast(),
                std::mem::size_of_val(&info) as u32,
                std::ptr::null_mut(),
            )
        };
        if status < 0 || (info[0] == 0 && info[1] == 0) {
            bail!(
                "{}",
                crate::layout::text(
                    "Could not read OS boot identity",
                    "Не удалось прочитать идентификатор загрузки ОС"
                )
            );
        }
        Ok(format!("{:016x}{:016x}", info[0], info[1]))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        bail!(
            "{}",
            crate::layout::text(
                "OS boot identity is not supported",
                "Идентификатор загрузки ОС не поддерживается"
            )
        )
    }
}

fn policy_at(
    path: &Path,
    policy: StudentLockPolicy,
    boot: String,
    commit: &impl Fn(&Path) -> Result<()>,
) -> Result<()> {
    if policy.always_lock_on_boot {
        validate_v2(&policy.lock)?;
        if policy.lock.password.is_none() && policy.lock.lock.hash.is_empty() {
            bail!(
                "{}",
                crate::layout::text(
                    "A boot lock policy requires a password",
                    "Для блокировки при загрузке требуется пароль"
                )
            );
        }
    }
    let mut record = load(path)?;
    record.boot_policy_disabled = !policy.always_lock_on_boot;
    record.boot_policy = policy.always_lock_on_boot.then_some(policy);
    // Opt-in applies on the NEXT boot, never immediately and never on a service restart.
    record.last_boot = Some(boot);
    save_committed(path, &record, commit)
}

pub fn set_policy_with(
    policy: StudentLockPolicy,
    commit: impl Fn(&Path) -> Result<()>,
) -> Result<()> {
    let _guard = IO.lock().unwrap();
    policy_at(&path(), policy, boot_id()?, &commit)
}

fn startup_at(path: &Path, boot: String, commit: &impl Fn(&Path) -> Result<()>) -> Result<()> {
    let mut record = load(path)?;
    // Upgrade active legacy protection while its credential is still available.
    if record.boot_policy.is_none() && !record.boot_policy_disabled {
        if let Some(lock) = &record.lock {
            if record.password.is_some() || !lock.hash.is_empty() {
                let credential = StudentLockV2 {
                    lock: lock.clone(),
                    password: record.password.clone(),
                };
                validate_v2(&credential)?;
                record.boot_policy_disabled = false;
                record.boot_policy = Some(StudentLockPolicy {
                    always_lock_on_boot: true,
                    lock: credential,
                });
                record.last_boot = Some(boot.clone());
                return save_committed(path, &record, commit);
            }
        }
    }
    let Some(policy) = record
        .boot_policy
        .as_ref()
        .filter(|p| p.always_lock_on_boot)
    else {
        return Ok(());
    };
    if record.last_boot.as_ref() == Some(&boot) {
        tracing::debug!("boot lock: current Windows boot already processed");
        return Ok(());
    }
    validate_v2(&policy.lock)?;
    if record.lock.is_none() {
        record.lock = Some(policy.lock.lock.clone());
        record.password = policy.lock.password.clone();
    }
    // Commit lock and marker together; failure leaves the old authoritative state intact.
    record.last_boot = Some(boot);
    save_committed(path, &record, commit)?;
    tracing::info!("boot lock: restored for a new Windows boot");
    Ok(())
}

pub fn on_service_start() -> Result<()> {
    restore_boot(true)
}

fn restore_boot(log_start: bool) -> Result<()> {
    let _guard = IO.lock().unwrap();
    let result = (|| {
        // startup_at also migrates credential-bearing active legacy records.
        let record = load(&path())?;
        if log_start {
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                pid = std::process::id(),
                enabled = record
                    .boot_policy
                    .as_ref()
                    .is_some_and(|p| p.always_lock_on_boot),
                active = record.lock.is_some(),
                "boot lock: checking saved policy"
            );
        }
        if record.boot_policy.is_none() && record.lock.is_none() {
            return Ok(());
        }
        startup_at(&path(), boot_id()?, &|p| {
            crate::shield::Shield::new().commit_file_checked(p)
        })
    })();
    STARTUP_FAILED.store(result.is_err(), std::sync::atomic::Ordering::SeqCst);
    result
}

/// Administrator-only recovery clears the lock AND its boot policy. Protected writes authorize it.
pub fn recover() -> Result<()> {
    {
        let _guard = IO.lock().unwrap();
        save_committed(&path(), &Record::default(), &|p| {
            crate::shield::Shield::new().commit_file_checked(p)
        })?;
        STARTUP_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
    }
    crate::kiosk::set(false)?;
    println!(
        "{}",
        crate::layout::text(
            "Persistent lock cleared by administrator.",
            "Постоянная блокировка снята администратором."
        )
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "vimora-lock-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn lock() -> StudentLock {
        let salt = vec![42; 16];
        StudentLock {
            title: "Qulf".into(),
            message: "Saqlanadi".into(),
            hash: vimora_core::pin::hash(&salt, "0420"),
            salt,
            digits: 4,
            ..Default::default()
        }
    }
    fn password_lock() -> StudentLockV2 {
        StudentLockV2 {
            lock: StudentLock::default(),
            password: Some(PasswordVerifier::new("Сложный пароль 🔐").unwrap()),
        }
    }
    #[test]
    fn os_boot_identity_is_stable_without_starting_service() {
        let first = boot_id().unwrap();
        assert!(!first.is_empty());
        assert_eq!(first, boot_id().unwrap());
    }

    #[test]
    fn active_pin_and_password_locks_survive_new_boot_without_a_boot_policy() {
        for credential in [
            StudentLockV2 {
                lock: lock(),
                password: None,
            },
            password_lock(),
        ] {
            let d = dir();
            let path = d.join("state.json");
            save_committed(
                &path,
                &Record {
                    lock: Some(credential.lock.clone()),
                    password: credential.password.clone(),
                    ..Default::default()
                },
                &|_| Ok(()),
            )
            .unwrap();
            // No live state is retained: recover solely from disk, with a different boot ID.
            startup_at(&path, "another-os-boot".into(), &|_| Ok(())).unwrap();
            let restored = load(&path).unwrap();
            assert_eq!(restored.lock, Some(credential.lock));
            assert_eq!(restored.password.is_some(), credential.password.is_some());
            let code = if credential.password.is_some() {
                "Сложный пароль 🔐"
            } else {
                "0420"
            };
            assert!(attempt(&path, code, 100, &|_| Ok(())).unwrap());
            startup_at(&path, "yet-another-boot".into(), &|_| Ok(())).unwrap();
            assert!(load(&path).unwrap().lock.is_some());
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn protection_unlock_is_temporary_and_disable_is_explicit() {
        for credential in [
            StudentLockV2 {
                lock: lock(),
                password: None,
            },
            password_lock(),
        ] {
            let d = dir();
            let p = d.join("state.json");
            set_at(&p, Some(credential.clone()), Some("A".into()), &|_| Ok(())).unwrap();
            let saved = load(&p).unwrap();
            assert!(saved.lock.is_some());
            assert!(saved.boot_policy.unwrap().always_lock_on_boot);
            set_at(&p, None, None, &|_| Ok(())).unwrap();
            startup_at(&p, "A".into(), &|_| Ok(())).unwrap();
            assert!(load(&p).unwrap().lock.is_none());
            startup_at(&p, "B".into(), &|_| Ok(())).unwrap();
            assert_eq!(load(&p).unwrap().lock, Some(credential.lock));
            let code = if credential.password.is_some() {
                "Сложный пароль 🔐"
            } else {
                "0420"
            };
            assert!(attempt(&p, code, 100, &|_| Ok(())).unwrap());
            startup_at(&p, "B".into(), &|_| Ok(())).unwrap();
            assert!(load(&p).unwrap().lock.is_none());
            startup_at(&p, "C".into(), &|_| Ok(())).unwrap();
            assert!(load(&p).unwrap().lock.is_some());
            policy_at(&p, StudentLockPolicy::default(), "C".into(), &|_| Ok(())).unwrap();
            // Even while today's lock remains active, explicit opt-out must not be migrated.
            startup_at(&p, "D".into(), &|_| Ok(())).unwrap();
            assert!(load(&p).unwrap().boot_policy.is_none());
            set_at(&p, None, None, &|_| Ok(())).unwrap();
            startup_at(&p, "E".into(), &|_| Ok(())).unwrap();
            assert!(load(&p).unwrap().lock.is_none());
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn enabling_protection_rolls_back_atomically() {
        let d = dir();
        let p = d.join("state.json");
        assert!(set_at(&p, Some(password_lock()), None, &|_| Ok(())).is_err());
        assert!(!p.exists());
        assert!(
            set_at(&p, Some(password_lock()), Some("A".into()), &|_| bail!(
                "commit failed"
            ))
            .is_err()
        );
        assert!(!p.exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn legacy_pin_reload_and_durable_unlock() {
        let d = dir();
        let p = d.join("state.json");
        // The original JSON record has no new fields.
        std::fs::write(
            &p,
            serde_json::to_vec(&serde_json::json!({"lock":lock(),"failures":0,"blocked_until":0}))
                .unwrap(),
        )
        .unwrap();
        assert!(attempt(&p, "0420", 100, &|_| Ok(())).unwrap());
        assert!(load(&p).unwrap().lock.is_none());
        assert!(!attempt(&p, "0420", 200, &|_| Ok(())).unwrap());
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn password_attempt_budget_and_unicode() {
        let d = dir();
        let p = d.join("state.json");
        let l = password_lock();
        save(
            &p,
            &Record {
                lock: Some(l.lock),
                password: l.password,
                ..Default::default()
            },
        )
        .unwrap();
        for _ in 0..5 {
            assert!(!attempt(&p, &"x".repeat(257), 100, &|_| Ok(())).unwrap());
        }
        assert_eq!(load(&p).unwrap().failures, 5);
        assert!(!attempt(&p, "Сложный пароль 🔐", 129, &|_| Ok(())).unwrap());
        assert!(attempt(&p, "Сложный пароль 🔐", 130, &|_| Ok(())).unwrap());
        assert!(load(&p).unwrap().password.is_none());
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn failed_boot_restore_can_retry_and_same_boot_polling_does_not_write() {
        let d = dir();
        let p = d.join("state.json");
        policy_at(
            &p,
            StudentLockPolicy {
                always_lock_on_boot: true,
                lock: password_lock(),
            },
            "A".into(),
            &|_| Ok(()),
        )
        .unwrap();
        assert!(startup_at(&p, "B".into(), &|_| bail!("temporarily unavailable")).is_err());
        assert!(load(&p).unwrap().lock.is_none());
        startup_at(&p, "B".into(), &|_| Ok(())).unwrap();
        assert!(load(&p).unwrap().lock.is_some());
        set_at(&p, None, None, &|_| Ok(())).unwrap();
        let before = std::fs::read(&p).unwrap();
        for _ in 0..10 {
            startup_at(&p, "B".into(), &|_| bail!("same boot must not commit")).unwrap();
        }
        assert_eq!(before, std::fs::read(&p).unwrap());
        assert!(load(&p).unwrap().lock.is_none());
        startup_at(&p, "C".into(), &|_| Ok(())).unwrap();
        assert!(load(&p).unwrap().lock.is_some());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn boot_policy_once_per_boot_not_restart_or_unlock() {
        let d = dir();
        let p = d.join("state.json");
        let policy = StudentLockPolicy {
            always_lock_on_boot: true,
            lock: password_lock(),
        };
        policy_at(&p, policy, "boot-A".into(), &|_| Ok(())).unwrap();
        startup_at(&p, "boot-A".into(), &|_| Ok(())).unwrap();
        assert!(load(&p).unwrap().lock.is_none());
        startup_at(&p, "boot-B".into(), &|_| Ok(())).unwrap();
        assert!(load(&p).unwrap().lock.is_some());
        assert!(attempt(&p, "Сложный пароль 🔐", 100, &|_| Ok(())).unwrap());
        startup_at(&p, "boot-B".into(), &|_| Ok(())).unwrap();
        assert!(load(&p).unwrap().lock.is_none());
        startup_at(&p, "boot-C".into(), &|_| Ok(())).unwrap();
        assert!(load(&p).unwrap().lock.is_some());
        // Disabling the policy MUST NOT unlock an existing lock.
        policy_at(&p, StudentLockPolicy::default(), "boot-C".into(), &|_| {
            Ok(())
        })
        .unwrap();
        assert!(load(&p).unwrap().lock.is_some());
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn freeze_commit_failure_rolls_back_lock_budget_and_boot_marker() {
        let d = dir();
        let p = d.join("state.json");
        save(
            &p,
            &Record {
                lock: Some(lock()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(attempt(&p, "9999", 100, &|_| bail!("commit failed")).is_err());
        assert_eq!(load(&p).unwrap().failures, 0);
        // First commit (budget) succeeds, unlock commit fails: lock remains authoritative.
        let n = std::cell::Cell::new(0);
        assert!(attempt(&p, "0420", 100, &|_| {
            n.set(n.get() + 1);
            if n.get() == 2 {
                bail!("commit failed")
            }
            Ok(())
        })
        .is_err());
        assert!(load(&p).unwrap().lock.is_some());
        let policy = StudentLockPolicy {
            always_lock_on_boot: true,
            lock: password_lock(),
        };
        policy_at(&p, policy, "A".into(), &|_| Ok(())).unwrap();
        assert!(startup_at(&p, "B".into(), &|_| bail!("commit failed")).is_err());
        assert_eq!(load(&p).unwrap().last_boot.as_deref(), Some("A"));
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn corruption_and_bad_verifiers_fail_closed() {
        let d = dir();
        let p = d.join("state.json");
        std::fs::write(&p, b"broken").unwrap();
        assert!(load(&p).is_err());
        assert!(attempt(&p, "0420", 100, &|_| Ok(())).is_err());
        let mut l = lock();
        assert!(validate(&l).is_ok());
        l.hash.truncate(4);
        assert!(validate(&l).is_err());
        let mut l = password_lock();
        l.password.as_mut().unwrap().encoded = "bad".into();
        assert!(validate_v2(&l).is_err());
        let _ = std::fs::remove_dir_all(d);
    }
}
