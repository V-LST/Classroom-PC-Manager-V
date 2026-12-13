//! UI-side data: per-frame student snapshots, dialogs, actions and small formatting helpers.

use super::*;
#[allow(unused_imports)]
use vimora_ui::{tf, tr};

/// Snapshot of a student for one UI frame (so the hub lock isn't held while drawing).
#[derive(Clone)]
pub(super) struct View {
    pub(super) id: u64,
    pub(super) number: usize,
    /// Stable identity (hardware id; rooms and aliases are keyed by it).
    pub(super) key: String,
    /// System computer name.
    pub(super) hostname: String,
    /// Shown name: the teacher's alias, else the agent's display name / hostname.
    pub(super) label: String,
    pub(super) user: String,
    pub(super) os: String,
    pub(super) ip: String,
    pub(super) status: StudentStatus,
    pub(super) reply: Option<(vimora_core::StudentReply, bool)>,
    pub(super) help: Option<String>,
    pub(super) alert: Option<String>,
    pub(super) room: Option<String>,
    pub(super) frame_size: (u32, u32),
    pub(super) online_secs: u64,
    /// Connected right now. Offline entries are computers seen before.
    pub(super) online: bool,
    /// Unix seconds of the last connection (offline entries).
    pub(super) last_seen: u64,
    /// Agent version, if known.
    pub(super) version: String,
    /// Pointer shape on the student's screen.
    pub(super) cursor: u8,
    /// Battery charge (None = no battery or unknown).
    pub(super) battery: Option<vimora_core::BatteryInfo>,
}

impl View {
    pub(super) fn reply_color(&self) -> Option<Color32> {
        use vimora_core::StudentReply;
        self.reply.map(|(reply, _)| match reply {
            StudentReply::Done => Color32::from_rgb(46, 180, 85),
            StudentReply::Problem => Color32::from_rgb(230, 65, 65),
            StudentReply::NeedHelp => Color32::from_rgb(245, 202, 66),
        })
    }

    pub(super) fn reply_label(&self) -> Option<String> {
        self.reply.map(|(reply, accepted)| {
            let text = match reply {
                vimora_core::StudentReply::Done => tr("Javob: bajardim"),
                vimora_core::StudentReply::Problem => tr("Javob: muammo"),
                vimora_core::StudentReply::NeedHelp => tr("Javob: yordam"),
            };
            if accepted {
                format!("{text} · {}", tr("Holat qabul qilindi"))
            } else {
                text.into()
            }
        })
    }
}

/// What the power window can do: the three remote actions, or switching computers on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PowerChoice {
    Shutdown,
    Restart,
    Logoff,
    /// Wake-on-LAN for offline computers.
    Wake,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum RoomTab {
    All,
    Unassigned,
    Room(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NetTab {
    Domains,
    Keywords,
    /// Programs closed as soon as they start.
    Apps,
    Search,
    /// USB, CD/DVD, printer, camera, microphone, Bluetooth, sound.
    Devices,
}

#[derive(Clone)]
pub(super) enum Dialog {
    /// Telegram-style chat drawer.
    Message {
        text: String,
        send: bool,
    },
    Launch {
        web: bool,
        /// The "Terminal" tab (then `web` is off): shell (0 PowerShell, 1 CMD, 2 Bash), the
        /// command, and "run it now" (set by the button, taken after the frame).
        terminal: bool,
        shell: u8,
        code: String,
        run: bool,
        url: String,
        program: String,
        args: String,
        /// Favourite sites (a working copy; saved to the config when it changes).
        bookmarks: Vec<String>,
        /// Recently opened sites (same).
        recent: Vec<String>,
    },
    File(String),
    /// "Bloklash": websites, keywords, programs and safe search in one drawer.
    Net {
        tab: NetTab,
        domains: String,
        keywords: String,
        /// Blocked programs (process names), one per line; '#' = switched off.
        apps: String,
        /// Site / program categories with their items (see `blockcat`).
        site_cats: Vec<crate::blockcat::BlockCategory>,
        app_cats: Vec<crate::blockcat::BlockCategory>,
        word_cats: Vec<crate::blockcat::BlockCategory>,
        /// The category opened in the accordion.
        open_cat: Option<String>,
        devices: vimora_core::DevicePolicy,
        /// Allow-lists, internet off, ports.
        extra: NetExtra,
        safe: bool,
        /// The "add" box.
        entry: String,
        /// Asked to import a text file into the current tab.
        import: bool,
    },
    Power(PowerChoice),
    Settings(SettingsTab),
    /// Create a room (`rename: None`) or rename one.
    Room {
        name: String,
        rename: Option<String>,
    },
    /// Event log (drawer, no footer).
    Activity,
    /// Unfinished processes (updates, installs, freezes) on the computers.
    Jobs,
    /// Wireless displays (Google Cast): the list, connect / disconnect.
    Cast,
    Rename {
        id: u64,
        key: String,
        alias: String,
        system: bool,
        system_name: String,
        /// Working copy; saved with the dialog, never contains the plaintext PIN.
        unlock_pin: Option<config::StudentUnlockPin>,
    },
    Freeze {
        tab: ShadowTab,
        /// Computers the drawer acts on (ticked in its list).
        chosen: std::collections::BTreeSet<u64>,
        /// Persistent folders, one per line.
        folders: String,
        request: Option<ShadowRequest>,
        /// Paths ticked for commit.
        picked: std::collections::BTreeSet<String>,
        /// A path typed by hand (platforms that cannot list the overlay).
        manual: String,
        /// Shadow Defender password for the Windows student PCs.
        password: String,
    },
    /// "Skanerlash": computers that belong to no teacher (new installs, or removed from a
    /// teacher), found by a network scan; `add` = keys to add now.
    FreePcs {
        add: Vec<String>,
        /// When the current scan started (results keep coming afterwards too).
        started: std::time::Instant,
        /// Last scan datagram sent; repeated every few seconds while the drawer is open.
        sent: Option<std::time::Instant>,
        /// "Qayta skanerlash" pressed.
        rescan: bool,
    },
    /// "Dars": files, attendance, polls, tests, timer.
    Lesson(Box<Lesson>),
    /// "Kompyuter holati": one computer's load, battery, disks and processes.
    Machine {
        id: u64,
        tab: MachineTab,
        filter: String,
        sort: ProcSort,
        /// "End task" pressed: (pid, name), confirmed by the app.
        kill: Option<(u32, String)>,
        request: Option<MachineRequest>,
    },
    /// Three tabs (programs, Windows and drivers, Vimora), one accordion per computer in each.
    Updates {
        tab: UpdateTab,
        /// The computer whose accordion is open.
        open: Option<u64>,
        request: Option<UpdateRequest>,
    },
}

/// Something only done after the teacher said "yes" in the confirmation window.
#[derive(Clone)]
pub(crate) enum ConfirmAction {
    DisablePersistentProtection {
        keys: Vec<String>,
        ids: Vec<u64>,
    },
    /// Remove computers (keys) from this teacher; `ids` are the connected ones to unpair.
    Forget {
        keys: Vec<String>,
        ids: Vec<u64>,
    },
    DeleteRoom(String),
    /// Delete a saved test.
    DeleteTest(String),
    /// Remove Vimora from these computers: (keys, online ids).
    RemoveVimora {
        keys: Vec<String>,
        ids: Vec<u64>,
    },
    /// Restart these computers now (a change takes effect after a restart).
    Restart(Vec<u64>),
    /// Close every open program window on these computers.
    CloseWindows(Vec<u64>),
    /// Uninstall a program on a student PC: (computer, program id).
    UninstallApp {
        id: u64,
        app: String,
    },
    /// UAC on / off on a student PC.
    SetUac {
        id: u64,
        on: bool,
    },
    /// Start / stop a service on a student PC.
    ServiceControl {
        id: u64,
        name: String,
        start: bool,
    },
    /// End a process on a student PC.
    KillProcess {
        id: u64,
        pid: u32,
        name: String,
    },
    Favorite {
        command: crate::config::FavoriteCommand,
        ids: Vec<u64>,
    },
    #[allow(dead_code)]
    RestoreRemoved,
}

#[derive(Clone)]
pub(crate) struct Confirm {
    pub(super) title: String,
    pub(super) text: String,
    /// Label of the "yes" button.
    pub(super) yes: String,
    /// Label of the "no" button.
    pub(super) no: String,
    pub(super) action: ConfirmAction,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UpdateTab {
    Apps,
    System,
    Vimora,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum UpdateRequest {
    /// Automatic updates of one kind (the tab's) on / off for one computer.
    Auto { id: u64, kind: UpdateTab, on: bool },
    /// Install these system updates / drivers on one computer.
    InstallIds { id: u64, ids: Vec<String> },
    /// Update these programs on one computer.
    UpgradeApps { id: u64, ids: Vec<String> },
    /// One program's updates on / off on one computer (held back where they are off).
    AppAuto { id: u64, app: String, on: bool },
    /// Update Vimora now on these computers.
    Vimora(Vec<u64>),
    /// Look for updates (Windows and programs) on these computers.
    Check(Vec<u64>),
    /// Ask these computers for their programs.
    ListApps(Vec<u64>),
    /// Restart a computer (installed updates wait for it).
    Restart(u64),
}

pub(super) struct Viewer {
    pub(super) id: u64,
    /// Stable authenticated machine identity, unlike the per-connection id.
    pub(super) key: String,
    pub(super) control: bool,
    pub(super) last_move: Option<(f32, f32)>,
}

impl Viewer {
    pub(super) fn session_for<'a>(
        &self,
        online: impl Iterator<Item = (u64, &'a str)>,
    ) -> Option<u64> {
        online
            .filter(|(_, key)| *key == self.key)
            .map(|(id, _)| id)
            .next()
    }
}

#[cfg(test)]
mod viewer_identity_tests {
    use super::*;
    #[test]
    fn reconnect_follows_only_the_same_machine_not_a_reused_session_id() {
        let viewer = Viewer {
            id: 1,
            key: "selected".into(),
            control: true,
            last_move: None,
        };
        assert_eq!(viewer.session_for([(1, "other")].into_iter()), None);
        assert_eq!(
            viewer.session_for([(1, "other"), (7, "selected")].into_iter()),
            Some(7)
        );
        assert_eq!(viewer.session_for(std::iter::empty()), None);
    }
}

#[derive(Clone)]
pub(super) enum Action {
    Assign(u64, Option<String>),
    NewRoomFor(u64),
    /// Click on an item (Explorer semantics: plain / Ctrl / Shift).
    Click(u64, egui::Modifiers),
    View(u64, bool),
    Lock(u64),
    PersistentLock(u64),
    DisablePersistentProtection(u64),
    Unlock(u64),
    Message(u64),
    ClearHelp(u64),
    Rename(u64),
    /// Open the "Kompyuter holati" drawer.
    Machine(u64),
    /// Block (true) or free the keyboard and mouse.
    InputLock(u64, bool),
    /// Right click: open the context menu for this computer (anchor rect, pointer x).
    OpenMenu(u64, Rect, f32),
    /// Remove an offline computer from the list.
    Forget(u64),
    /// Remove Vimora from the computer (and from this list).
    RemoveVimora(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ShadowTab {
    /// Shadow Defender (Windows) / overlayroot (Ubuntu).
    Protection,
    Commit,
    Settings,
    /// Unified Write Filter (Windows 10/11 Enterprise and Education).
    Uwf,
}

/// Which write filter a computer uses right now, from the tag the agent puts at the start of
/// its note: 1 = Shadow Defender, 2 = UWF, 0 = untagged (Ubuntu, older agents).
pub(super) fn engine_of(v: &View) -> u8 {
    match v.status.shield_note.as_deref() {
        Some(n) if n.starts_with("[UWF]") => 2,
        Some(n) if n.starts_with("[SD]") => 1,
        _ => 0,
    }
}

/// Inline actions inside the Shadow drawer (they don't close it).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ShadowRequest {
    /// Turn the filter of the open tab on / off on one computer.
    Set {
        id: u64,
        on: bool,
    },
    /// Commit the ticked paths.
    Commit,
    SaveFolders,
}

/// Entries kept for actions that have no navbar button right now (program launch, file send).
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    /// Locks the targets.
    Lock,
    /// Unlocks the targets.
    Unlock,
    Show,
    Message,
    Web,
    Program,
    File,
    Net,
    Apps,
    Freeze,
    Updates,
    /// The "Dars" drawer.
    Lesson,
    /// The settings drawer.
    Settings,
    Power,
    Activity,
}

pub(super) fn natural_key(s: &str) -> Vec<(String, u64)> {
    let mut out = vec![];
    let mut text = String::new();
    let mut num = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else {
            if !num.is_empty() {
                out.push((std::mem::take(&mut text), num.parse().unwrap_or(0)));
                num.clear();
            }
            text.push(c);
        }
    }
    out.push((text, num.parse().unwrap_or(0)));
    out
}

pub(super) fn card_height(w: f32) -> f32 {
    // thumbnail + name line + badge line; every card gets exactly this height
    let tw = w - CARD_PAD * 2.0;
    CARD_PAD + (tw * 9.0 / 16.0).round() + 6.0 + 18.0 + CARD_PAD
}

/// 6 per row = 100%, 3 per row = 200%.
pub(super) fn zoom_percent(cols: u32) -> u32 {
    (DEFAULT_COLUMNS as f32 / cols as f32 * 100.0).round() as u32
}

pub(super) fn freeze_label(f: FreezeState) -> &'static str {
    match f {
        // One word each; the colour carries the rest (see `freeze_color`).
        FreezeState::Unknown => "—",
        FreezeState::Unsupported => tr("Mavjud emas"),
        FreezeState::Thawed => tr("O'chiq"),
        FreezeState::Frozen => tr("Yoniq"),
        FreezeState::FreezePending => tr("Yoqiladi"),
        FreezeState::ThawPending => tr("O'chadi"),
        FreezeState::Maintenance => tr("Xizmat"),
    }
}

pub(super) fn freeze_color(p: &Palette, f: FreezeState) -> Color32 {
    match f {
        FreezeState::Frozen => p.accent_ink,
        FreezeState::Thawed => p.muted,
        FreezeState::Unsupported | FreezeState::Unknown => p.faint,
        _ => p.warning,
    }
}

pub(super) fn updates_label(s: &StudentStatus) -> String {
    if let Some(b) = &s.busy {
        return b.clone();
    }
    match (s.os_updates, s.app_updates) {
        (None, None) => tr("tekshirilmagan").into(),
        (o, a) => tf!(
            "tizim {v0}, dasturlar {v1}",
            v0 = o.map_or("?".into(), |n| n.to_string()),
            v1 = a.map_or("?".into(), |n| n.to_string())
        ),
    }
}

pub(super) fn fmt_dur(s: u64) -> String {
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        tf!("{v0} daq", v0 = s / 60)
    } else {
        tf!("{v0} soat {v1} daq", v0 = s / 3600, v1 = (s % 3600) / 60)
    }
}

/// Columns of the list view.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Col {
    Num,
    Thumb,
    Name,
    Status,
    Shadow,
    Flags,
    Room,
    User,
    Ip,
    Online,
    Os,
    Version,
}

impl Col {
    pub(super) fn title(self) -> &'static str {
        match self {
            Col::Num => "#",
            Col::Thumb => tr("Ekran"),
            Col::Name => tr("Kompyuter"),
            Col::Status => tr("Holat"),
            Col::Shadow => tr("Muzlatish"),
            Col::Flags => tr("Holatlar"),
            Col::Room => tr("Xona"),
            Col::User => tr("Foydalanuvchi"),
            Col::Ip => tr("IP"),
            Col::Online => tr("Ulangan"),
            Col::Os => tr("Tizim"),
            Col::Version => tr("VIMORA"),
        }
    }

    /// Columns whose header opens a filter.
    pub(super) fn filterable(self) -> bool {
        matches!(
            self,
            Col::Name | Col::Status | Col::Shadow | Col::Room | Col::User | Col::Ip
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum StatusFilter {
    #[default]
    Any,
    Locked,
    Attention,
}

#[derive(Clone, PartialEq, Eq, Default)]
pub(super) enum RoomFilter {
    #[default]
    Any,
    Unassigned,
    Is(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ShadowFilter {
    #[default]
    Any,
    On,
    Off,
}

/// How many computers each ready-made filter option would show (the tab and the search
/// applied): options that show nothing are greyed in the filter menu.
#[derive(Clone, Copy, Default)]
pub(super) struct FilterCounts {
    pub(super) locked: usize,
    pub(super) attention: usize,
    pub(super) frozen: usize,
    pub(super) thawed: usize,
}

/// Column filters of the list view (all conditions must match).
#[derive(Clone, PartialEq, Eq, Default)]
pub(super) struct ListFilter {
    pub(super) name: String,
    pub(super) user: String,
    pub(super) ip: String,
    pub(super) room: RoomFilter,
    pub(super) status: StatusFilter,
    pub(super) shadow: ShadowFilter,
}

impl ListFilter {
    pub(super) fn active(&self, col: Col) -> bool {
        match col {
            Col::Name => !self.name.is_empty(),
            Col::User => !self.user.is_empty(),
            Col::Ip => !self.ip.is_empty(),
            Col::Room => self.room != RoomFilter::Any,
            Col::Status => self.status != StatusFilter::Any,
            Col::Shadow => self.shadow != ShadowFilter::Any,
            _ => false,
        }
    }

    pub(super) fn any(&self) -> bool {
        [
            Col::Name,
            Col::User,
            Col::Ip,
            Col::Room,
            Col::Status,
            Col::Shadow,
        ]
        .into_iter()
        .any(|c| self.active(c))
    }

    pub(super) fn matches(&self, v: &View) -> bool {
        let has = |hay: &str, needle: &str| {
            needle.is_empty() || hay.to_lowercase().contains(&needle.to_lowercase())
        };
        has(&v.label, &self.name)
            && has(&v.user, &self.user)
            && has(&v.ip, &self.ip)
            && match &self.room {
                RoomFilter::Any => true,
                RoomFilter::Unassigned => v.room.is_none(),
                RoomFilter::Is(r) => v.room.as_deref() == Some(r.as_str()),
            }
            && match self.status {
                StatusFilter::Any => true,
                StatusFilter::Locked => v.status.locked,
                StatusFilter::Attention => v.help.is_some() || v.alert.is_some(),
            }
            && {
                let on = !matches!(
                    v.status.freeze,
                    FreezeState::Unknown | FreezeState::Unsupported | FreezeState::Thawed
                );
                match self.shadow {
                    ShadowFilter::Any => true,
                    ShadowFilter::On => on,
                    ShadowFilter::Off => !on,
                }
            }
    }
}

/// What a context menu belongs to.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum CtxTarget {
    Computer(u64),
    Room(String),
}

/// The open context menu (drawn as an arrow popup next to its anchor).
#[derive(Clone)]
pub(super) struct CtxMenu {
    pub(super) target: CtxTarget,
    pub(super) anchor: Rect,
    pub(super) x: f32,
    /// Frame it opened in (the click that opened it must not close it).
    pub(super) frame: u64,
    /// "Xonaga biriktirish" list expanded.
    pub(super) rooms_open: bool,
}

/// The stricter internet / program rules of the "Bloklash" drawer.
#[derive(Clone, Default)]
pub(super) struct NetExtra {
    /// Sites: 0 = listed sites blocked, 1 = only listed sites allowed, 2 = internet off.
    pub(super) web_mode: u8,
    /// Programs: 0 = listed blocked, 1 = only listed allowed. (One list for both modes: the
    /// mode only says what the list means.)
    pub(super) app_mode: u8,
    /// Blocked outgoing ports, "25, 6881".
    pub(super) ports: String,
}

impl Dialog {
    /// The "Skanerlash" drawer, scanning from now.
    pub(super) fn scan() -> Self {
        Dialog::FreePcs {
            add: vec![],
            started: std::time::Instant::now(),
            sent: None,
            rescan: false,
        }
    }
}
