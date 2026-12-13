use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use vimora_core::DEFAULT_TCP_PORT;

/// What the teacher remembers about a computer that has connected before.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct KnownPc {
    pub label: String,
    pub hostname: String,
    pub user: String,
    pub os: String,
    pub ip: String,
    /// Agent version it reported last ("0.3.8"); empty for old agents.
    pub version: String,
    /// The version it had before the last change (shown as "0.3.28 → 0.3.30").
    pub prev_version: String,
    /// Hardware address (12 hex digits) for Wake-on-LAN.
    pub mac: String,
    /// Unix seconds of the last time it was connected.
    pub last_seen: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TeacherConfig {
    /// Name shown to students / in logs.
    pub server_name: String,
    pub port: u16,
    /// Interface language.
    pub language: vimora_ui::Lang,
    pub dark_mode: bool,
    /// Follow the operating system's light/dark setting (overrides `dark_mode`).
    pub theme_system: bool,
    /// Local colour presets and custom RGB values; included in settings backups.
    pub theme_colors: vimora_ui::ThemeColors,
    /// Play short sounds for results, warnings and student alerts.
    pub sounds: bool,
    /// Order of the computers in the grid and list.
    pub sort: SortBy,
    /// The order is reversed (Z → A, high IP first).
    pub sort_desc: bool,
    /// The teacher picked an order from a column header (until then no arrow is shown).
    pub sort_set: bool,
    /// The hand-made block lists were emptied once (they start empty again).
    pub manual_cleared: bool,
    /// Settings are saved at once (off: with the "Saqlash" button in the settings window).
    pub autosave: bool,
    /// Look for a new teacher version on GitHub at start-up (and every few hours).
    pub check_updates: bool,
    pub thumb_interval_ms: u32,
    pub live_fps: u32,
    pub live_width: u32,
    pub live_quality: u8,
    /// Cards show the computers' screens live (off: a plain icon, no pictures are sent).
    pub live_screens: bool,
    /// Computers per row in the grid (zoom).
    pub grid_columns: u32,
    pub view: ViewMode,
    /// Rooms the teacher created, in tab order.
    pub rooms: Vec<String>,
    /// Computer (system hostname) -> room.
    pub assignments: BTreeMap<String, String>,
    /// Computer (system hostname) -> name shown in the teacher.
    pub aliases: BTreeMap<String, String>,
    /// Every computer that has ever connected (key -> last name), for the "N kompyuter" count.
    pub known: BTreeMap<String, String>,
    /// Details of every computer seen before, so it stays in the list (offline) after it
    /// disconnects until the teacher removes it.
    pub known_pcs: BTreeMap<String, KnownPc>,
    /// Sites opened recently (newest first), offered again in the "Sayt" window.
    pub recent_urls: Vec<String>,
    /// Computers the teacher removed from this teacher: they are turned away if they come
    /// back, so another teacher can take them.
    pub removed: std::collections::BTreeSet<String>,
    /// Icon shown on the lock screen (a glyph of the icon font; empty = lock).
    pub lock_icon: String,
    /// Sites the teacher saved as favourites in the "Sayt" window.
    pub bookmarks: Vec<String>,
    /// Shadow mode: folders kept across restarts (one per line).
    pub persistent_folders: String,
    /// Shadow Defender password on the student PCs (empty = its default, no password).
    pub shadow_password: String,
    pub lock_title: String,
    pub lock_message: String,
    /// 4–8 digit code that opens the lock screen on a student PC without the teacher.
    pub unlock_pin: String,
    pub app_blocklist: String,
    pub web_blocklist: String,
    pub keyword_blocklist: String,
    /// Site categories ("O'yinlar", imported lists, …) and what is blocked in them.
    pub site_categories: Vec<crate::blockcat::BlockCategory>,
    /// Program categories.
    pub app_categories: Vec<crate::blockcat::BlockCategory>,
    /// Word categories (searches) — like `site_categories`.
    pub word_categories: Vec<crate::blockcat::BlockCategory>,
    pub safe_search: bool,
    /// What students may use: USB, CD/DVD, printer, camera, microphone, Bluetooth, sound.
    pub device_policy: vimora_core::DevicePolicy,
    /// Sites: 0 = listed blocked, 1 = only listed allowed, 2 = internet off.
    pub web_mode: u8,
    pub allow_sites: String,
    /// Programs: 0 = listed blocked, 1 = only listed allowed.
    pub app_mode: u8,
    pub allow_apps: String,
    /// Blocked outgoing ports ("25, 6881").
    pub blocked_ports: String,
    /// "Ekran tarixi": save every computer's picture every N minutes (0 = off).
    pub history_minutes: u32,
    /// "Jadval": things the teacher does by itself at set times.
    pub schedules: Vec<Schedule>,
    /// Administrator password (salted hash, hex). Empty = no password: everyone is admin.
    pub admin_salt: String,
    pub admin_hash: String,
    /// Code that opens the teacher program (salted hash, hex; empty = no code) and its length.
    pub app_pin_salt: String,
    pub app_pin_hash: String,
    pub app_pin_len: u8,
    /// Minutes without a touch until the program locks itself again (0 = only at start).
    pub app_lock_min: u32,
    /// Lock screen look (sent with the lock): clock 0 normal / 1 small / 2 large / 3 off,
    /// no logo, brand name, typeface 0 Mona Sans / 1 Mono, accent RGB (zero = default).
    pub lock_clock: u8,
    pub lock_no_logo: bool,
    pub lock_brand: String,
    pub lock_font: u8,
    pub lock_accent: [u8; 3],
    pub update_policy: vimora_core::UpdatePolicy,
    /// Per computer (key): automatic updates set in the Updates drawer. Computers without an
    /// entry follow `update_policy`.
    pub update_policies: BTreeMap<String, vimora_core::UpdatePolicy>,
    /// Per-computer offline unlock codes, keyed by stable hardware identity. No plaintext.
    #[serde(default)]
    pub student_unlock_pins: BTreeMap<String, StudentUnlockPin>,
    /// Persistent-lock passwords: only Argon2id verifiers are stored or backed up.
    pub lock_password: Option<vimora_core::PasswordVerifier>,
    pub student_lock_passwords: BTreeMap<String, vimora_core::PasswordVerifier>,
    /// Explicit per-PC boot policy; false entries allow retrying a disable request.
    pub student_lock_on_boot: BTreeMap<String, bool>,
    /// Explicitly launched shortcuts; never executed automatically.
    pub favorite_commands: Vec<FavoriteCommand>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum FavoriteKind {
    #[default]
    Website,
    Program,
    PowerShell,
    Cmd,
    Bash,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct FavoriteCommand {
    pub name: String,
    pub kind: FavoriteKind,
    pub value: String,
    pub args: String,
    pub toolbar: bool,
    pub context_menu: bool,
}

/// An offline code stored only as its salted hash.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StudentUnlockPin {
    pub salt: Vec<u8>,
    pub hash: Vec<u8>,
    pub digits: u8,
}

impl StudentUnlockPin {
    pub fn new(pin: &str) -> Option<Self> {
        if !vimora_core::pin::valid(pin) {
            return None;
        }
        let salt = vimora_core::auth::nonce();
        let hash = vimora_core::pin::hash(&salt, pin);
        Some(Self {
            salt,
            hash,
            digits: pin.len() as u8,
        })
    }

    pub fn valid(&self) -> bool {
        self.salt.len() == 32 && self.hash.len() == 32 && (4..=8).contains(&self.digits)
    }
}

/// The language chosen in Vimora's setup window (Windows: HKLM\SOFTWARE\Vimora "Language").
fn installed_language() -> Option<vimora_ui::Lang> {
    #[cfg(windows)]
    {
        let out = std::process::Command::new("reg")
            .args(["query", r"HKLM\SOFTWARE\Vimora", "/v", "Language"])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
        let code = text.split_whitespace().last()?.to_string();
        match code.as_str() {
            "uz" | "en" => Some(vimora_ui::Lang::En),
            "ru" => Some(vimora_ui::Lang::Ru),
            _ => None,
        }
    }
    #[cfg(not(windows))]
    None
}

/// Default lock-screen title and text in each language (the teacher can edit them).
pub fn default_lock(l: vimora_ui::Lang) -> (&'static str, &'static str) {
    use vimora_ui::Lang;
    match l.supported() {
        Lang::Uz | Lang::En => (
            "Attention! The screen is locked",
            "Please listen to your teacher.",
        ),
        Lang::Ru => (
            "Внимание! Экран заблокирован",
            "Пожалуйста, слушайте учителя.",
        ),
    }
}

impl Default for TeacherConfig {
    fn default() -> Self {
        let language = installed_language()
            .unwrap_or(vimora_ui::Lang::Ru)
            .supported();
        let (lock_title, lock_message) = default_lock(language);
        Self {
            server_name: hostname::get()
                .map(|h| h.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "Teacher".into()),
            port: DEFAULT_TCP_PORT,
            language,
            dark_mode: true,
            theme_system: true,
            theme_colors: vimora_ui::ThemeColors::default(),
            sounds: true,
            sort: SortBy::Name,
            sort_desc: false,
            sort_set: false,
            manual_cleared: false,
            autosave: true,
            check_updates: true,
            thumb_interval_ms: 2000,
            live_fps: 20,
            live_width: 1600,
            live_quality: 75,
            live_screens: true,
            grid_columns: 6,
            view: ViewMode::Grid,
            rooms: vec![],
            assignments: BTreeMap::new(),
            aliases: BTreeMap::new(),
            known: BTreeMap::new(),
            known_pcs: BTreeMap::new(),
            recent_urls: vec![],
            removed: Default::default(),
            lock_icon: String::new(),
            bookmarks: vec![],
            persistent_folders: String::new(),
            shadow_password: String::new(),
            lock_title: lock_title.into(),
            lock_message: lock_message.into(),
            unlock_pin: String::new(),
            app_blocklist: String::new(),
            web_blocklist: String::new(),
            keyword_blocklist: String::new(),
            site_categories: vec![],
            app_categories: vec![],
            word_categories: vec![],
            safe_search: true,
            device_policy: Default::default(),
            web_mode: 0,
            allow_sites: String::new(),
            app_mode: 0,
            allow_apps: String::new(),
            blocked_ports: String::new(),
            history_minutes: 0,
            schedules: vec![],
            admin_salt: String::new(),
            admin_hash: String::new(),
            app_pin_salt: String::new(),
            app_pin_hash: String::new(),
            app_pin_len: 0,
            app_lock_min: 5,
            lock_clock: 0,
            lock_no_logo: false,
            lock_brand: String::new(),
            lock_font: 0,
            lock_accent: [0; 3],
            student_unlock_pins: BTreeMap::new(),
            lock_password: None,
            student_lock_passwords: BTreeMap::new(),
            student_lock_on_boot: BTreeMap::new(),
            favorite_commands: Vec::new(),
            update_policies: BTreeMap::new(),
            update_policy: vimora_core::UpdatePolicy {
                os: vimora_core::OsUpdateMode::Manual,
                apps_auto: false,
                vimora: true,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum SortBy {
    /// Natural order of the shown names (PC-2 before PC-10).
    #[default]
    Name,
    /// By IP address (follows the physical network layout in many rooms).
    Ip,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ViewMode {
    /// Cards with screen thumbnails.
    #[default]
    Grid,
    /// Compact table, one computer per row.
    List,
}

fn path() -> Option<PathBuf> {
    if std::env::var_os("VIMORA_DEMO").is_some() {
        // Windows' known-folder API does not honor XDG_CONFIG_HOME/APPDATA overrides.
        return std::env::var_os("VIMORA_DEMO_CONFIG")
            .map(PathBuf::from)
            .map(|d| d.join("server.json"));
    }
    dirs::config_dir().map(|d| d.join("vimora").join("server.json"))
}

/// The teacher's secret identity. Kept in its own file next to the config: if it were lost,
/// already paired student PCs would refuse the new teacher.
pub fn identity() -> vimora_core::auth::Identity {
    use vimora_core::auth::Identity;
    let path = path().map(|p| p.with_file_name("identity.key"));
    if let Some(id) = path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| Identity::from_hex(&s))
    {
        // A key written by an older build may be readable by others: close it.
        #[cfg(unix)]
        if let Some(p) = &path {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600));
        }
        return id;
    }
    let id = Identity::generate();
    if let Some(p) = &path {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        // Created private from the start (no moment when others could read it).
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        if let Ok(mut f) = opts.open(p) {
            use std::io::Write;
            let _ = f.write_all(id.to_hex().as_bytes());
        }
    }
    id
}

pub fn load() -> TeacherConfig {
    // A file that cannot be read is never taken for "no settings": the backup is used and the
    // broken file is kept (see `fsutil`).
    let mut c: TeacherConfig = path()
        .and_then(|p| vimora_core::fsutil::read_json(&p))
        .unwrap_or_default();
    c.normalize_language();
    // Once: the lists typed in by hand start empty (the ready-made categories are untouched).
    if !c.manual_cleared {
        c.web_blocklist.clear();
        c.keyword_blocklist.clear();
        c.app_blocklist.clear();
        c.manual_cleared = true;
    }
    c
}

pub fn save(cfg: &TeacherConfig) {
    if let Some(p) = path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = vimora_core::fsutil::write_atomic(
            &p,
            serde_json::to_string_pretty(cfg)
                .unwrap_or_default()
                .as_bytes(),
        ) {
            tracing::warn!("cannot save config {}: {e}", p.display());
        }
    }
}

impl TeacherConfig {
    /// Keep old settings readable without offering the retired interface language.
    /// Only untouched starter lock texts migrate; teacher-written messages stay intact.
    pub fn normalize_language(&mut self) {
        if self.language == vimora_ui::Lang::Uz {
            let (title, message) = default_lock(vimora_ui::Lang::En);
            if self.lock_title == "Diqqat! Ekran qulflangan" {
                self.lock_title = title.into();
            }
            if self.lock_message == "Iltimos, o'qituvchini tinglang." {
                self.lock_message = message.into();
            }
        }
        self.language = self.language.supported();
    }

    /// Individual code takes precedence over the pre-hashed global fallback.
    pub fn unlock_pin_of(
        &self,
        key: &str,
        global: Option<&StudentUnlockPin>,
    ) -> Option<StudentUnlockPin> {
        self.student_unlock_pins
            .get(key)
            .filter(|pin| pin.valid())
            .or(global)
            .cloned()
    }

    /// Individual credentials override global credentials, including legacy PIN overrides.
    /// Malformed explicit password verifiers fail closed, never falling back to a weaker PIN.
    pub fn persistent_lock_of(&self, key: &str) -> Option<vimora_core::StudentLockV2> {
        let mut lock = vimora_core::StudentLock {
            title: self.lock_title.clone(),
            message: self.lock_message.clone(),
            icon: self.lock_icon.clone(),
            look: vimora_core::LockLook {
                clock: self.lock_clock,
                no_logo: self.lock_no_logo,
                brand: if self.lock_brand.trim().is_empty() {
                    vimora_ui::PRODUCT_NAME_UPPER.into()
                } else {
                    self.lock_brand.clone()
                },
                font: self.lock_font,
                accent: self.lock_accent,
            },
            ..Default::default()
        };
        let password = if let Some(password) = self.student_lock_passwords.get(key) {
            Some(password)
        } else if self
            .student_unlock_pins
            .get(key)
            .is_some_and(StudentUnlockPin::valid)
        {
            None
        } else {
            self.lock_password.as_ref()
        };
        if let Some(password) = password {
            return password.valid().then(|| vimora_core::StudentLockV2 {
                lock,
                password: Some(password.clone()),
            });
        }
        let global = StudentUnlockPin::new(&self.unlock_pin);
        let pin = self.unlock_pin_of(key, global.as_ref())?;
        lock.salt = pin.salt;
        lock.hash = pin.hash;
        lock.digits = pin.digits;
        Some(vimora_core::StudentLockV2 {
            lock,
            password: None,
        })
    }

    /// The update policy of one computer.
    pub fn policy_of(&self, key: &str) -> vimora_core::UpdatePolicy {
        self.update_policies
            .get(key)
            .copied()
            .unwrap_or(self.update_policy)
    }
}

/// Splits on commas, semicolons and new lines (spaces are kept: keywords may be phrases).
pub fn split_list(s: &str) -> Vec<String> {
    s.split([',', '\n', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// Items of a block list that are switched on (a leading `#` switches an item off but keeps it).
pub fn active_list(s: &str) -> Vec<String> {
    split_list(s)
        .into_iter()
        .filter(|i| !i.starts_with('#'))
        .collect()
}

/// Folder with `server.json` and the teacher identity.
pub fn dir() -> Option<PathBuf> {
    path().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

/// Opens a web page or folder with the system's default handler.
pub fn open(target: &str) {
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(target).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(target).spawn();
    if let Err(e) = r {
        tracing::warn!("cannot open {target}: {e}");
    }
}

/// Opens Windows' own "Connect" panel (Miracast displays).
#[cfg(windows)]
pub fn open_wireless_display() {
    if let Err(e) = std::process::Command::new("explorer")
        .arg("ms-settings-connectabledevices:devicediscovery")
        .spawn()
    {
        tracing::warn!("cannot open the wireless display list: {e}");
    }
}

#[cfg(test)]
mod language_tests {
    use super::*;
    use vimora_ui::Lang;

    #[test]
    fn legacy_language_migrates_without_changing_other_settings() {
        let mut cfg: TeacherConfig = serde_json::from_str(
            r#"{"language":"uz","server_name":"Room A","port":12345,"lock_title":"Diqqat! Ekran qulflangan","lock_message":"Iltimos, o'qituvchini tinglang."}"#,
        )
        .unwrap();
        cfg.normalize_language();
        assert_eq!(cfg.language, Lang::En);
        assert_eq!(
            (cfg.lock_title.as_str(), cfg.lock_message.as_str()),
            default_lock(Lang::En)
        );
        assert_eq!(cfg.server_name, "Room A");
        assert_eq!(cfg.port, 12345);
        assert!(serde_json::to_string(&cfg)
            .unwrap()
            .contains(r#""language":"en""#));
    }

    #[test]
    fn legacy_language_keeps_teacher_written_lock_text() {
        let mut cfg = TeacherConfig {
            language: Lang::Uz,
            lock_title: "Custom lesson title".into(),
            lock_message: String::new(),
            ..Default::default()
        };
        cfg.normalize_language();
        assert_eq!(cfg.language, Lang::En);
        assert_eq!(cfg.lock_title, "Custom lesson title");
        assert!(cfg.lock_message.is_empty());
    }

    #[test]
    fn lock_starters_never_choose_uzbek() {
        assert_eq!(default_lock(Lang::Uz), default_lock(Lang::En));
        assert_ne!(default_lock(Lang::Ru), default_lock(Lang::En));
    }
}

/// One scheduled action ("Jadval"): at `time` on the ticked weekdays (Monday first).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Schedule {
    pub on: bool,
    /// "08:30"
    pub time: String,
    pub days: [bool; 7],
    /// See `app::admin::ACTIONS`.
    pub action: u8,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            on: true,
            time: "08:00".into(),
            days: [true, true, true, true, true, true, false],
            action: 0,
        }
    }
}

#[cfg(test)]
mod student_pin_tests {
    use super::*;

    #[test]
    fn old_theme_gets_secondary_default_and_custom_color_roundtrips() {
        let old: TeacherConfig =
            serde_json::from_slice(br#"{"theme_colors":{"preset":"custom","accent":[10,20,30]}}"#)
                .unwrap();
        assert_eq!(old.theme_colors.accent, [10, 20, 30]);
        assert_eq!(
            old.theme_colors.secondary,
            vimora_ui::ThemeColors::default().secondary
        );
        let mut changed = old;
        changed.theme_colors.secondary = [90, 80, 70];
        let restored: TeacherConfig =
            serde_json::from_slice(&serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_eq!(restored.theme_colors, changed.theme_colors);
    }

    #[test]
    fn old_config_has_no_individual_codes() {
        let cfg: TeacherConfig = serde_json::from_str(r#"{"server_name":"Classroom"}"#).unwrap();
        assert!(cfg.student_unlock_pins.is_empty());
        assert!(cfg.unlock_pin_of("hardware-a", None).is_none());
    }

    #[test]
    fn individual_code_roundtrips_without_plaintext() {
        let pin = StudentUnlockPin::new("864209").unwrap();
        let other = StudentUnlockPin::new("864209").unwrap();
        assert_ne!(pin.salt, other.salt);
        assert!(pin.valid());
        assert!(vimora_core::pin::verify(&pin.salt, &pin.hash, "864209"));
        let mut cfg = TeacherConfig::default();
        cfg.student_unlock_pins
            .insert("hardware-a".into(), pin.clone());
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(!json.contains("864209"));
        let restored: TeacherConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.student_unlock_pins.get("hardware-a"), Some(&pin));
    }

    #[test]
    fn individual_precedes_global_and_removal_restores_fallback() {
        let global = StudentUnlockPin::new("1234").unwrap();
        let individual = StudentUnlockPin::new("987654").unwrap();
        let mut cfg = TeacherConfig::default();
        cfg.student_unlock_pins
            .insert("hardware-a".into(), individual.clone());
        assert_eq!(
            cfg.unlock_pin_of("hardware-a", Some(&global)),
            Some(individual)
        );
        assert_eq!(
            cfg.unlock_pin_of("hardware-b", Some(&global)),
            Some(global.clone())
        );
        cfg.student_unlock_pins.remove("hardware-a");
        assert_eq!(
            cfg.unlock_pin_of("hardware-a", Some(&global)),
            Some(global.clone())
        );
        let malformed = StudentUnlockPin {
            salt: vec![],
            hash: vec![0; 32],
            digits: 4,
        };
        cfg.student_unlock_pins
            .insert("hardware-a".into(), malformed);
        assert_eq!(cfg.unlock_pin_of("hardware-a", Some(&global)), Some(global));
        assert!(cfg.unlock_pin_of("hardware-a", None).is_none());
        assert!(StudentUnlockPin::new("12a4").is_none());
        assert!(StudentUnlockPin::new("123").is_none());
    }
}

#[cfg(test)]
mod persistent_lock_tests {
    use super::*;
    use vimora_core::PasswordVerifier;

    #[test]
    fn old_config_keeps_boot_lock_opt_in() {
        let cfg: TeacherConfig = serde_json::from_str(r#"{"unlock_pin":"1234"}"#).unwrap();
        assert!(cfg.lock_password.is_none());
        assert!(cfg.student_lock_passwords.is_empty());
        assert!(cfg.student_lock_on_boot.is_empty());
        assert!(cfg.persistent_lock_of("pc").unwrap().password.is_none());
    }

    #[test]
    fn unicode_passwords_roundtrip_as_verifiers_only() {
        let password = "Учитель 密碼";
        let individual = "Shaxsiy парол";
        let global = PasswordVerifier::new(password).unwrap();
        let personal = PasswordVerifier::new(individual).unwrap();
        let mut cfg = TeacherConfig {
            lock_password: Some(global.clone()),
            ..Default::default()
        };
        cfg.student_lock_passwords
            .insert("pc".into(), personal.clone());
        cfg.student_lock_on_boot.insert("pc".into(), true);
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(!json.contains(password));
        assert!(!json.contains(individual));
        let cfg: TeacherConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(
            cfg.persistent_lock_of("pc").unwrap().password,
            Some(personal)
        );
        assert_eq!(
            cfg.persistent_lock_of("other").unwrap().password,
            Some(global)
        );
        assert_eq!(cfg.student_lock_on_boot.get("pc"), Some(&true));
    }

    #[test]
    fn individual_password_then_individual_pin_then_global_password_then_global_pin() {
        let password = PasswordVerifier::new("global password").unwrap();
        let individual = PasswordVerifier::new("individual password").unwrap();
        let pin = StudentUnlockPin::new("9876").unwrap();
        let mut cfg = TeacherConfig {
            lock_password: Some(password.clone()),
            unlock_pin: "1234".into(),
            ..Default::default()
        };
        cfg.student_unlock_pins.insert("pc".into(), pin.clone());
        cfg.student_lock_passwords
            .insert("pc".into(), individual.clone());
        assert_eq!(
            cfg.persistent_lock_of("pc").unwrap().password,
            Some(individual)
        );
        cfg.student_lock_passwords.remove("pc");
        let lock = cfg.persistent_lock_of("pc").unwrap();
        assert!(lock.password.is_none());
        assert_eq!(lock.lock.hash, pin.hash);
        cfg.student_unlock_pins.remove("pc");
        let lock = cfg.persistent_lock_of("pc").unwrap();
        assert_eq!(lock.password, Some(password));
        assert!(lock.lock.hash.is_empty());
        assert_eq!(lock.lock.digits, 0);
        cfg.lock_password = None;
        let lock = cfg.persistent_lock_of("pc").unwrap();
        assert!(lock.password.is_none());
        assert!(vimora_core::pin::verify(
            &lock.lock.salt,
            &lock.lock.hash,
            "1234"
        ));
        cfg.unlock_pin.clear();
        assert!(cfg.persistent_lock_of("pc").is_none());
    }

    #[test]
    fn invalid_explicit_password_does_not_fall_back_to_pin() {
        let mut cfg = TeacherConfig {
            unlock_pin: "1234".into(),
            lock_password: Some(PasswordVerifier {
                encoded: "invalid".into(),
            }),
            ..Default::default()
        };
        assert!(cfg.persistent_lock_of("pc").is_none());
        cfg.lock_password = None;
        cfg.student_lock_passwords.insert(
            "pc".into(),
            PasswordVerifier {
                encoded: "invalid".into(),
            },
        );
        assert!(cfg.persistent_lock_of("pc").is_none());
    }

    #[test]
    fn new_lock_fields_do_not_change_explicit_languages() {
        for language in ["en", "uz", "ru"] {
            let cfg: TeacherConfig =
                serde_json::from_str(&format!(r#"{{"language":"{language}"}}"#)).unwrap();
            let serialized = serde_json::to_value(&cfg).unwrap();
            assert_eq!(serialized["language"], language);
        }
    }
}

#[cfg(test)]
mod color_config_tests {
    use super::*;
    use vimora_ui::{ColorPreset, ThemeColors};

    #[test]
    fn older_settings_use_original_colors() {
        let cfg: TeacherConfig =
            serde_json::from_str(r#"{"dark_mode":false,"theme_system":false}"#).unwrap();
        assert_eq!(cfg.theme_colors, ThemeColors::default());
        assert!(!cfg.dark_mode);
        assert!(!cfg.theme_system);
    }

    #[test]
    fn custom_colors_roundtrip_in_settings_and_backups() {
        let cfg = TeacherConfig {
            theme_colors: ThemeColors {
                preset: ColorPreset::Custom,
                dark_bg: [10, 20, 30],
                dark_surface: [25, 35, 45],
                light_bg: [240, 245, 250],
                light_surface: [255, 250, 245],
                accent: [80, 140, 220],
                secondary: [180, 80, 200],
            },
            ..Default::default()
        };
        let json = serde_json::to_string_pretty(&cfg).unwrap();
        let restored: TeacherConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, cfg);
        // Selecting another preset does not discard the teacher's custom RGB values.
        let mut preset = restored.clone();
        preset.theme_colors.preset = ColorPreset::Slate;
        let restored: TeacherConfig =
            serde_json::from_str(&serde_json::to_string(&preset).unwrap()).unwrap();
        assert_eq!(restored.theme_colors.accent, cfg.theme_colors.accent);
        assert_eq!(restored.theme_colors.dark_bg, cfg.theme_colors.dark_bg);
    }
}
