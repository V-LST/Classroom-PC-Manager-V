use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Per-user chat shortcut. The key uses the common Windows virtual-key values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatHotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: u8,
}

impl Default for ChatHotkey {
    fn default() -> Self {
        Self {
            ctrl: true,
            alt: true,
            shift: false,
            key: b'H',
        }
    }
}

impl ChatHotkey {
    pub fn valid(self) -> bool {
        (self.ctrl || self.alt)
            && (self.key.is_ascii_uppercase()
                || self.key.is_ascii_digit()
                || (0x70..=0x7b).contains(&self.key))
    }

    pub fn key_label(self) -> String {
        if (0x70..=0x7b).contains(&self.key) {
            format!("F{}", self.key - 0x6f)
        } else {
            char::from(self.key).to_string()
        }
    }

    pub fn label(self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        parts.push(self.key_label());
        parts.join("+")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatHotkeyRequest {
    pub id: String,
    pub hotkey: ChatHotkey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatHotkeyStatus {
    pub active: Option<ChatHotkey>,
    pub error: Option<String>,
    pub request: Option<String>,
    pub updated_ms: u64,
}

fn hotkey_path(name: &str) -> anyhow::Result<PathBuf> {
    dirs::config_dir()
        .map(|d| d.join("vimora").join(name))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{}",
                crate::layout::text(
                    "No user configuration directory",
                    "Нет папки пользовательских настроек"
                )
            )
        })
}

fn write_hotkey_json(name: &str, value: &impl Serialize) -> anyhow::Result<()> {
    let path = hotkey_path(name)?;
    std::fs::create_dir_all(path.parent().expect("configuration parent"))?;
    vimora_core::fsutil::write_atomic(&path, &serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn read_hotkey_json<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    std::fs::read(hotkey_path(name).ok()?)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

pub fn chat_hotkey() -> ChatHotkey {
    read_hotkey_json::<ChatHotkey>("chat-hotkey.json")
        .filter(|h| h.valid())
        .unwrap_or_default()
}

pub fn save_chat_hotkey(hotkey: ChatHotkey) -> anyhow::Result<()> {
    anyhow::ensure!(
        hotkey.valid(),
        "{}",
        crate::layout::text(
            "Use Ctrl or Alt and a letter, digit or F1–F12",
            "Используйте Ctrl или Alt и букву, цифру или F1–F12"
        )
    );
    write_hotkey_json("chat-hotkey.json", &hotkey)
}

pub fn hotkey_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

pub fn chat_hotkey_status() -> Option<ChatHotkeyStatus> {
    read_hotkey_json::<ChatHotkeyStatus>("chat-hotkey-status.json")
        .filter(|s| hotkey_now_ms().saturating_sub(s.updated_ms) < 4_000)
}

/// Actual registered combination while the student is running, saved preference otherwise.
pub fn chat_hotkey_label() -> String {
    match chat_hotkey_status() {
        Some(s) => s
            .active
            .map(|h| h.label())
            .unwrap_or_else(|| crate::layout::text("Unavailable", "Недоступно").to_string()),
        None => chat_hotkey().label(),
    }
}

pub fn request_chat_hotkey(hotkey: ChatHotkey) -> anyhow::Result<String> {
    anyhow::ensure!(
        hotkey.valid(),
        "{}",
        crate::layout::text("Select Ctrl or Alt", "Выберите Ctrl или Alt")
    );
    anyhow::ensure!(
        chat_hotkey_status().is_some(),
        "{}",
        crate::layout::text(
            "The student program is not running. Start it and try again.",
            "Программа ученика не запущена. Запустите её и повторите попытку."
        )
    );
    let id = format!("{}-{}", std::process::id(), hotkey_now_ms());
    write_hotkey_json(
        "chat-hotkey-request.json",
        &ChatHotkeyRequest {
            id: id.clone(),
            hotkey,
        },
    )?;
    Ok(id)
}

pub fn pending_chat_hotkey() -> Option<ChatHotkeyRequest> {
    read_hotkey_json("chat-hotkey-request.json")
}

pub fn publish_chat_hotkey_status(status: &mut ChatHotkeyStatus) -> anyhow::Result<()> {
    status.updated_ms = hotkey_now_ms();
    write_hotkey_json("chat-hotkey-status.json", status)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Optional fixed teacher address (ip:port). Skips LAN discovery.
    pub server: Option<String>,
    /// Optional display name.
    pub name: Option<String>,
    /// Auto-unlock if the teacher is gone for this many seconds (0 = never).
    pub unlock_after_disconnect_secs: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server: None,
            name: None,
            unlock_after_disconnect_secs: 120,
        }
    }
}

impl Config {
    pub fn merge_cli(mut self, server: Option<String>, name: Option<String>) -> Self {
        if server.is_some() {
            self.server = server;
        }
        if name.is_some() {
            self.name = name;
        }
        self
    }
}

// ---------------------------------------------------------------------------------------------
// Pairing (public key of the teacher this PC follows). The authoritative copy lives with the
// privileged service; this per-user copy lets the agent pick the right teacher on the network
// and verify it even without the service (dev mode). It only holds a *public* key.

fn pin_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("vimora").join("paired-console"))
}

pub fn pin() -> Option<vimora_core::auth::TeacherKey> {
    pin_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| vimora_core::auth::key_from_hex(&s))
}

pub fn save_pin(key: &vimora_core::auth::TeacherKey) {
    if let Some(p) = pin_path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, vimora_core::auth::to_hex(key));
    }
}

/// Set once an encrypted session with the pinned teacher worked. From then on this PC refuses a
/// plain session with it, so nobody in the middle can strip the encryption off (downgrade).
fn secure_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("vimora").join("secure-teacher"))
}

pub fn secure_seen(key: &vimora_core::auth::TeacherKey) -> bool {
    secure_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| vimora_core::auth::key_from_hex(&s))
        .is_some_and(|k| &k == key)
}

pub fn set_secure_seen(key: &vimora_core::auth::TeacherKey) {
    if let Some(p) = secure_path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, vimora_core::auth::to_hex(key));
    }
}

pub fn forget_pin() -> std::io::Result<()> {
    if let Some(p) = secure_path() {
        let _ = std::fs::remove_file(p);
    }
    match pin_path() {
        Some(p) if p.exists() => std::fs::remove_file(p),
        _ => Ok(()),
    }
}

/// The teacher address that worked last time: tried first on the next start, so the agent
/// reconnects even if LAN broadcasts are blocked or slow.
fn released_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("vimora").join("released"))
}

pub fn set_released(on: bool) {
    if let Some(p) = released_path() {
        if on {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, "1");
        } else {
            let _ = std::fs::remove_file(p);
        }
    }
}

pub fn last_teacher() -> Option<String> {
    dirs::config_dir()
        .map(|d| d.join("vimora").join("last-console"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn save_last_teacher(addr: &str) {
    if let Some(p) = dirs::config_dir().map(|d| d.join("vimora").join("last-console")) {
        if last_teacher().as_deref() == Some(addr) {
            return;
        }
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, addr);
    }
}

/// System-wide location first (set by the administrator), then the per-user one.
fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    #[cfg(windows)]
    if let Some(pd) = std::env::var_os("ProgramData") {
        v.push(PathBuf::from(pd).join("Vimora").join("client.json"));
    }
    #[cfg(unix)]
    v.push(PathBuf::from("/etc/vimora/client.json"));
    if let Some(d) = dirs::config_dir() {
        v.push(d.join("vimora").join("client.json"));
    }
    v
}

pub fn load() -> Config {
    for p in candidates() {
        if let Ok(s) = std::fs::read_to_string(&p) {
            match serde_json::from_str(&s) {
                Ok(c) => {
                    tracing::info!("config: {}", p.display());
                    return c;
                }
                Err(e) => tracing::warn!("bad config {}: {e}", p.display()),
            }
        }
    }
    Config::default()
}

pub fn save(cfg: &Config) -> anyhow::Result<PathBuf> {
    let mut last_err = None;
    for p in candidates() {
        if let Some(dir) = p.parent() {
            if std::fs::create_dir_all(dir).is_err() {
                continue;
            }
        }
        match vimora_core::fsutil::write_atomic(&p, serde_json::to_string_pretty(cfg)?.as_bytes()) {
            Ok(()) => return Ok(p),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err
        .map(Into::into)
        .unwrap_or_else(|| anyhow::anyhow!("no writable config location")))
}

#[cfg(test)]
mod chat_hotkey_tests {
    use super::*;

    #[test]
    fn persisted_compatibility_names_remain_stable() {
        if let Some(path) = pin_path() {
            assert_eq!(path.file_name().unwrap(), "paired-console");
        }
        for path in candidates() {
            assert_eq!(path.file_name().unwrap(), "client.json");
        }
    }

    #[test]
    fn default_chat_shortcut_is_ctrl_alt_h() {
        let hotkey = ChatHotkey::default();
        assert!(hotkey.valid());
        assert_eq!(hotkey.label(), "Ctrl+Alt+H");
        let encoded = serde_json::to_vec(&hotkey).unwrap();
        assert_eq!(
            serde_json::from_slice::<ChatHotkey>(&encoded).unwrap(),
            hotkey
        );
    }

    #[test]
    fn shortcut_labels_cover_supported_keys_and_modifiers() {
        let hotkey = ChatHotkey {
            ctrl: false,
            alt: true,
            shift: true,
            key: 0x7b,
        };
        assert!(hotkey.valid());
        assert_eq!(hotkey.label(), "Alt+Shift+F12");
        assert_eq!(
            ChatHotkey {
                key: b'0',
                ..hotkey
            }
            .label(),
            "Alt+Shift+0"
        );
        assert_eq!(
            ChatHotkey {
                key: 0x70,
                ..hotkey
            }
            .key_label(),
            "F1"
        );
    }

    #[test]
    fn shortcuts_require_ctrl_or_alt_and_an_allowed_key() {
        assert!(!ChatHotkey {
            ctrl: false,
            alt: false,
            ..ChatHotkey::default()
        }
        .valid());
        for key in [0, b' ', b'h', 0x7c, 0xff] {
            assert!(!ChatHotkey {
                key,
                ..ChatHotkey::default()
            }
            .valid());
        }
    }
}
