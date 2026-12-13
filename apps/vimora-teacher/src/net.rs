//! Teacher networking: LAN beacon, TCP listener, per-student sessions and the
//! "show teacher screen" broadcaster.

use crate::config::TeacherConfig;
use anyhow::{bail, Result};
use eframe::egui;
use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tracing::{info, warn};
#[allow(unused_imports)]
use vimora_core::ClipData;
use vimora_core::{
    auth, capture,
    net::{read_msg, read_msg_max, write_msg},
    Beacon, StreamConfig, StudentInfo, StudentMsg, StudentStatus, TeacherMsg, DISCOVERY_PORT,
    MIN_PROTOCOL_VERSION, PROTOCOL_VERSION,
};
use vimora_ui::{tf, tr};

pub struct Student {
    /// Rung when the same computer connects again: this (old, maybe dead) session ends at once.
    pub kick: Arc<tokio::sync::Notify>,
    pub addr: SocketAddr,
    pub info: StudentInfo,
    pub status: StudentStatus,
    pub frame: Option<egui::ColorImage>,
    pub frame_seq: u64,
    pub frame_size: (u32, u32),
    pub tx: mpsc::Sender<TeacherMsg>,
    pub input: crate::net_input::InputQueue,
    pub connected_at: Instant,
    pub help: Option<String>,
    /// Last alert (e.g. blocked keyword searched) and when it happened.
    pub alert: Option<(String, Instant)>,
    /// Session binding for signed privileged commands.
    pub student_nonce: Vec<u8>,
    pub priv_counter: u64,
    /// Last reported installed applications.
    pub apps: Option<Vec<vimora_core::AppInfo>>,
    /// Shadow overlay content as last reported.
    pub changes: Option<Vec<vimora_core::ChangeInfo>>,
    /// Agent version (empty until it says so; old agents never do).
    pub version: String,
    /// Pointer shape on the student's screen (live view).
    pub cursor: u8,
    /// Battery as last reported (None = none / not reported yet).
    pub battery: Option<vimora_core::BatteryInfo>,
    /// Last technical report ("Kompyuter holati" drawer) and when it arrived.
    pub sysinfo: Option<(vimora_core::SystemInfo, Instant)>,
    /// Antivirus, firewall, hardware, services (asked for when the drawer's tab opens).
    pub security: Option<vimora_core::SecurityInfo>,
    /// Last command result from this computer (ok, text).
    pub last_result: Option<(bool, String)>,
    /// Installed updates wait for a restart.
    pub reboot_needed: bool,
    /// The system and its pending updates, as last reported.
    pub updates: Option<vimora_core::UpdatesInfo>,
    /// Vimora version before the last change ("" = not known).
    pub prev_version: String,
}

/// A Vimora update the teacher started on a computer.
#[derive(Clone)]
pub struct VimoraJob {
    pub at: Instant,
    /// Why it failed, as the computer reported it.
    pub failed: Option<String>,
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Ok,
    Warn,
}

/// A short result message shown over the teacher (command outcomes).
/// Results of one command that arrived from several computers: shown as one notification.
pub struct ResultGroup {
    pub ok: bool,
    pub message: String,
    pub labels: Vec<String>,
    pub at: Instant,
    /// The notification text now on screen for this group.
    pub shown: String,
}

pub struct Toast {
    pub ok: bool,
    pub text: String,
    pub at: Instant,
}

pub struct LogEntry {
    pub time: String,
    pub level: Level,
    pub text: String,
}

/// One message in the teacher ↔ students chat.
pub struct ChatMsg {
    pub time: String,
    /// Sent by the teacher (true) or a student's reply (false).
    pub outgoing: bool,
    /// Recipients ("12 ta kompyuter") for outgoing, the student's name for replies.
    pub who: String,
    pub text: String,
    /// A notice in the middle of the chat ("Chat yakunlandi").
    pub system: bool,
    /// Local attachment location; received files are saved, never opened automatically.
    pub attachment: Option<std::path::PathBuf>,
    /// Outgoing only: who it was sent to, whose panel showed it, who has seen it
    /// (Telegram's clock / one tick / two ticks).
    pub to: Vec<u64>,
    pub delivered: std::collections::BTreeSet<u64>,
    pub read: std::collections::BTreeSet<u64>,
}

/// What the student agent answers when the chat panel took the message.
pub const CHAT_DELIVERED: &str = "xabar yetkazildi";

pub struct Hub {
    /// Signs sessions and privileged commands; student PCs pin its public key.
    pub identity: Arc<auth::Identity>,
    pub students: BTreeMap<u64, Student>,
    pub log: VecDeque<LogEntry>,
    pub toasts: VecDeque<Toast>,
    /// Sounds waiting to be played by the UI thread.
    pub sounds: Vec<crate::sound::Sound>,
    pub chat: VecDeque<ChatMsg>,
    /// Computers that received a message in the current chat (they get `ChatEnd`).
    pub chat_members: std::collections::BTreeSet<u64>,
    /// Student replies not seen yet (badge on the "Xabar" menu item).
    pub unread: usize,
    pub ctx: Option<egui::Context>,
    /// Active full-size viewer; its decoded frames wake the UI immediately.
    pub viewer: Option<u64>,
    /// Removed computers already told (this run) to forget this teacher.
    pub unpaired: std::collections::HashSet<String>,
    /// A student's screen shown to the others: (source, targets). Its frames are forwarded.
    pub relay: Option<(u64, Vec<u64>)>,
    /// Today's attendance: computer key → (computer, user, first seen "HH:MM").
    pub attendance: (String, BTreeMap<String, (String, String, String)>),
    /// The poll running now.
    pub poll: Option<PollState>,
    /// The test running now.
    pub test: Option<TestRun>,
    /// Stars given today: computer key → (name, count).
    pub stars: BTreeMap<String, (String, u32)>,
    /// Computers waiting to be added: key → (info, address, last seen, still paired with this
    /// teacher). Free ones (in no teacher) announce themselves every few seconds; a computer
    /// removed here that still follows this teacher (it missed the "forget" command, or the
    /// freeze restored its pairing) knocks only every minute or two.
    /// Vimora updates started from the Updates drawer: computer key → job.
    pub vimora_jobs: BTreeMap<String, VimoraJob>,
    pub result_groups: Vec<ResultGroup>,
    pub free: BTreeMap<String, (vimora_core::StudentInfo, std::net::IpAddr, Instant, bool)>,
    /// Free computers the teacher told to join ("Qo'shish"), and when: the list shows them as
    /// "joining" until they connect, instead of making them vanish.
    pub claiming: BTreeMap<String, Instant>,
    /// Computers that just joined after being told to (shown "added" in the scan list for a
    /// moment, then gone).
    pub joined: BTreeMap<String, (Instant, vimora_core::StudentInfo, std::net::IpAddr)>,
    /// The network runtime, to let a command wait for room in a computer's queue.
    pub rt: Option<tokio::runtime::Handle>,
    /// Assignments collected in the current round: student id → number of files.
    pub collected: BTreeMap<u64, usize>,
    /// Screens being recorded (student id → video file).
    pub recording: BTreeMap<u64, (crate::avi::AviWriter, std::path::PathBuf)>,
    /// Current lesson replies, keyed by stable computer identity, not transient connection id.
    pub replies: BTreeMap<String, (vimora_core::StudentReply, bool)>,
    next_id: u64,
}

impl Hub {
    pub fn new(identity: auth::Identity) -> Self {
        Self {
            identity: Arc::new(identity),
            students: BTreeMap::new(),
            log: VecDeque::new(),
            toasts: VecDeque::new(),
            sounds: Vec::new(),
            chat: VecDeque::new(),
            chat_members: Default::default(),
            unread: 0,
            ctx: None,
            viewer: None,
            unpaired: Default::default(),
            relay: None,
            collected: BTreeMap::new(),
            free: BTreeMap::new(),
            claiming: BTreeMap::new(),
            joined: BTreeMap::new(),
            rt: None,
            vimora_jobs: BTreeMap::new(),
            result_groups: Vec::new(),
            attendance: Default::default(),
            poll: None,
            test: None,
            stars: BTreeMap::new(),
            recording: BTreeMap::new(),
            replies: BTreeMap::new(),
            next_id: 0,
        }
    }

    /// A computer's answer to a command. The same answer from several computers within a few
    /// seconds (a task given to the whole class) is one notification: "12 ta kompyuter: …".
    pub fn toast_result(&mut self, ok: bool, label: &str, message: &str) {
        let now = Instant::now();
        self.result_groups
            .retain(|g| now.duration_since(g.at) < std::time::Duration::from_secs(4));
        let clip =
            |t: String| -> String { t.lines().next().unwrap_or("").chars().take(200).collect() };
        if let Some(g) = self
            .result_groups
            .iter_mut()
            .find(|g| g.ok == ok && g.message == message && !g.labels.iter().any(|l| l == label))
        {
            g.labels.push(label.to_string());
            let text = clip(vimora_ui::tf!(
                "{n} ta kompyuter: {m}",
                n = g.labels.len(),
                m = message
            ));
            if let Some(t) = self.toasts.iter_mut().find(|t| t.text == g.shown) {
                t.text = text.clone();
                t.at = now;
            }
            g.shown = text;
            g.at = now;
            self.repaint();
            return;
        }
        let text = format!("{label}: {message}");
        self.result_groups.push(ResultGroup {
            ok,
            message: message.to_string(),
            labels: vec![label.to_string()],
            at: now,
            shown: clip(text.clone()),
        });
        self.toast(ok, text);
    }

    pub fn toast(&mut self, ok: bool, text: impl Into<String>) {
        use crate::sound::Sound;
        let snd = if ok { Sound::Ok } else { Sound::Warn };
        if self.sounds.len() < 4 && !self.sounds.contains(&snd) {
            self.sounds.push(snd);
        }
        // Short and single: the first line, and the same message again only renews the one
        // already shown.
        let text: String = text.into();
        let text: String = text
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(200)
            .collect();
        if let Some(t) = self.toasts.iter_mut().find(|t| t.text == text) {
            t.at = Instant::now();
            self.repaint();
            return;
        }
        self.toasts.push_back(Toast {
            ok,
            text,
            at: Instant::now(),
        });
        while self.toasts.len() > 5 {
            self.toasts.pop_front();
        }
        self.repaint();
    }

    pub fn log(&mut self, level: Level, text: impl Into<String>) {
        let text = text.into();
        info!("{text}");
        self.log.push_front(LogEntry {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            level,
            text,
        });
        self.log.truncate(300);
        self.repaint();
    }

    pub fn chat(&mut self, outgoing: bool, who: impl Into<String>, text: impl Into<String>) {
        self.chat.push_back(ChatMsg {
            time: chrono::Local::now().format("%H:%M").to_string(),
            outgoing,
            who: who.into(),
            text: text.into(),
            system: false,
            attachment: None,
            to: vec![],
            delivered: Default::default(),
            read: Default::default(),
        });
        while self.chat.len() > 500 {
            self.chat.pop_front();
        }
        if !outgoing {
            self.unread += 1;
        }
        self.repaint();
    }

    /// A teacher's message to `to` (delivery and read ticks are tracked per computer).
    pub fn chat_out(&mut self, who: impl Into<String>, text: impl Into<String>, to: Vec<u64>) {
        self.chat(true, who, text);
        if let Some(m) = self.chat.back_mut() {
            m.to = to;
        }
    }

    /// The oldest of `id`'s messages its panel hasn't confirmed yet is now delivered.
    fn chat_delivered(&mut self, id: u64) {
        if let Some(m) = self
            .chat
            .iter_mut()
            .find(|m| m.outgoing && m.to.contains(&id) && !m.delivered.contains(&id))
        {
            m.delivered.insert(id);
        }
        self.repaint();
    }

    /// The student saw the panel: everything sent to them so far is read.
    fn chat_read(&mut self, id: u64) {
        for m in self
            .chat
            .iter_mut()
            .filter(|m| m.outgoing && m.to.contains(&id))
        {
            m.delivered.insert(id);
            m.read.insert(id);
        }
        self.repaint();
    }

    /// Ends the chat on every student's screen (their panel closes until the next message).
    pub fn end_chat(&mut self) {
        if self.chat_members.is_empty() {
            return;
        }
        let ids: Vec<u64> = std::mem::take(&mut self.chat_members).into_iter().collect();
        self.send(&ids, &TeacherMsg::Command(vimora_core::Command::ChatEnd));
        self.chat.push_back(ChatMsg {
            time: chrono::Local::now().format("%H:%M").to_string(),
            outgoing: true,
            who: String::new(),
            text: tr("Chat yakunlandi").into(),
            system: true,
            attachment: None,
            to: vec![],
            delivered: Default::default(),
            read: Default::default(),
        });
        self.repaint();
    }

    /// Asks for a new UI frame soon. Many computers send something every second, so this asks
    /// "within 40 ms" (requests merge into the earliest one) instead of "now": the screen is
    /// redrawn at most ~25 times a second however many messages arrive, not once per message.
    pub fn repaint(&self) {
        if let Some(c) = &self.ctx {
            c.request_repaint_after(Duration::from_millis(40));
        }
    }

    /// Signs `cmd` per student (session nonce + counter) and sends it.
    pub fn send_priv(&mut self, ids: &[u64], cmd: &vimora_core::PrivCommand) -> usize {
        let Ok(payload) = bincode::serialize(cmd) else {
            return 0;
        };
        let mut n = 0;
        for id in ids {
            if let Some(s) = self.students.get_mut(id) {
                s.priv_counter += 1;
                let sig = self
                    .identity
                    .sign_priv(&s.student_nonce, s.priv_counter, &payload);
                let msg = TeacherMsg::Privileged {
                    counter: s.priv_counter,
                    payload: payload.clone(),
                    sig,
                };
                // Take the queue out of the borrow of `self.students`.
                let tx = s.tx.clone();
                if self.queue(&tx, msg, false) {
                    n += 1;
                }
            }
        }
        n
    }

    /// Sends to the given students; returns how many accepted the message.
    pub fn send(&self, ids: &[u64], msg: &TeacherMsg) -> usize {
        if let TeacherMsg::Input(event) = msg {
            return ids
                .iter()
                .filter_map(|id| self.students.get(id))
                .filter(|student| {
                    if student.input.push(event.clone()) {
                        true
                    } else {
                        // End an overloaded session instead of silently losing a release
                        // or accumulating unbounded tasks and replaying stale input later.
                        student.kick.notify_one();
                        false
                    }
                })
                .count();
        }
        // Pictures and pings may be dropped when a computer is behind.
        let droppable = matches!(msg, TeacherMsg::ShowFrame { .. } | TeacherMsg::Ping);
        ids.iter()
            .filter_map(|id| self.students.get(id))
            .filter(|s| self.queue(&s.tx, msg.clone(), droppable))
            .count()
    }

    /// Puts a message on a computer's queue. A full queue drops a droppable message and makes
    /// any other wait for room. Returns whether the message was taken.
    fn queue(&self, tx: &mpsc::Sender<TeacherMsg>, msg: TeacherMsg, droppable: bool) -> bool {
        match tx.try_send(msg) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(m)) if !droppable => match &self.rt {
                Some(rt) => {
                    let tx = tx.clone();
                    rt.spawn(async move {
                        let _ = tokio::time::timeout(Duration::from_secs(10), tx.send(m)).await;
                    });
                    true
                }
                None => false,
            },
            Err(_) => false,
        }
    }
}

pub type SharedHub = Arc<Mutex<Hub>>;
pub type SharedConfig = Arc<RwLock<TeacherConfig>>;

#[derive(Default)]
pub struct Show {
    pub active: AtomicBool,
    pub targets: Mutex<Vec<u64>>,
}

pub fn live_stream(cfg: &TeacherConfig) -> StreamConfig {
    StreamConfig {
        interval_ms: 1000u32.div_ceil(cfg.live_fps.clamp(5, 30)),
        max_width: cfg.live_width.clamp(640, 2560),
        quality: cfg.live_quality.clamp(30, 95),
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    #[test]
    fn live_fps_presets_and_untrusted_config_are_bounded() {
        for (fps, interval) in [
            (0, 200),
            (5, 200),
            (10, 100),
            (15, 67),
            (20, 50),
            (30, 34),
            (u32::MAX, 34),
        ] {
            let cfg = TeacherConfig {
                live_fps: fps,
                ..Default::default()
            };
            assert_eq!(live_stream(&cfg).interval_ms, interval);
        }
        for (width, quality, expected_width, expected_quality) in [
            (0, 0, 640, 30),
            (1600, 75, 1600, 75),
            (u32::MAX, u8::MAX, 2560, 95),
        ] {
            let cfg = TeacherConfig {
                live_width: width,
                live_quality: quality,
                ..Default::default()
            };
            let stream = live_stream(&cfg);
            assert_eq!(stream.max_width, expected_width);
            assert_eq!(stream.quality, expected_quality);
        }
    }

    #[test]
    fn live_settings_do_not_speed_up_overview_or_enable_disabled_cards() {
        let mut cfg = TeacherConfig {
            live_fps: 30,
            thumb_interval_ms: 1,
            live_screens: true,
            ..Default::default()
        };
        assert_eq!(thumb_stream(&cfg).interval_ms, 250);
        cfg.live_screens = false;
        assert_eq!(thumb_stream(&cfg).interval_ms, 0);
        assert_eq!(live_stream(&cfg).interval_ms, 34);
    }
}

pub fn thumb_stream(cfg: &TeacherConfig) -> StreamConfig {
    StreamConfig {
        // 0 = the computers send no pictures at all (the live screens are switched off).
        interval_ms: if cfg.live_screens {
            cfg.thumb_interval_ms.max(250)
        } else {
            0
        },
        ..StreamConfig::THUMBNAIL
    }
}

/// Starts all network services on a background Tokio runtime.
pub fn start(hub: SharedHub, cfg: SharedConfig, show: Arc<Show>) {
    let teacher_key = hub.lock().unwrap().identity.public();
    let hub2 = hub.clone();
    std::thread::Builder::new()
        .name("vimora-show".into())
        .spawn(move || show_loop(hub2, show))
        .expect("spawn show thread");

    std::thread::Builder::new()
        .name("vimora-net".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(async move {
                hub.lock().unwrap().rt = Some(tokio::runtime::Handle::current());
                tokio::spawn(beacon_task(cfg.clone(), teacher_key));
                if let Err(e) = listen(hub.clone(), cfg).await {
                    hub.lock().unwrap().log(
                        Level::Warn,
                        tf!("Tarmoq xatosi: {e}", e = format!("{:#}", e)),
                    );
                }
            });
        })
        .expect("spawn net thread");
}

async fn beacon_task(cfg: SharedConfig, teacher_key: auth::TeacherKey) {
    let sock = match UdpSocket::bind(("0.0.0.0", 0)).await {
        Ok(s) => s,
        Err(e) => return warn!("beacon socket: {e}"),
    };
    let _ = sock.set_broadcast(true);
    loop {
        let b = {
            let c = cfg.read().unwrap();
            Beacon {
                version: PROTOCOL_VERSION,
                server_name: c.server_name.clone(),
                tcp_port: c.port,
                teacher_key,
            }
        };
        if let Ok(pkt) = vimora_core::net::encode_beacon(&b) {
            // Every network's broadcast address, not only 255.255.255.255: computers that are
            // not paired yet find the teacher only through this.
            let mut sent = false;
            let mut last_err = None;
            for ip in vimora_core::net::broadcast_targets() {
                match sock.send_to(&pkt, (ip, DISCOVERY_PORT)).await {
                    Ok(_) => sent = true,
                    Err(e) => last_err = Some(e),
                }
            }
            if let (false, Some(e)) = (sent, last_err) {
                warn!("beacon: {e}");
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn listen(hub: SharedHub, cfg: SharedConfig) -> Result<()> {
    let port = cfg.read().unwrap().port;
    let listener = TcpListener::bind(("0.0.0.0", port)).await?;
    hub.lock()
        .unwrap()
        .log(Level::Ok, tf!("O'qituvchi tayyor: TCP {port}", port = port));
    loop {
        let (stream, addr) = listener.accept().await?;
        let (hub, cfg) = (hub.clone(), cfg.clone());
        tokio::spawn(async move {
            if let Err(e) = session(stream, addr, hub.clone(), cfg).await {
                warn!("{addr}: {e:#}");
            }
        });
    }
}

/// The signed welcome and, when the student offered its half, the encrypted channel: from the
/// message after `Secure` on, both directions are encrypted and tamper-proof.
async fn welcome<R, W>(
    rd: &mut vimora_core::secure::Reader<R>,
    wr: &mut vimora_core::secure::Writer<W>,
    identity: &vimora_core::auth::Identity,
    student_nonce: &[u8],
    teacher_nonce: &[u8],
    stream: StreamConfig,
    student_eph: Option<[u8; 32]>,
) -> Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    write_msg(
        wr,
        &TeacherMsg::Welcome {
            sig: identity.sign_welcome(student_nonce, teacher_nonce),
            stream,
        },
    )
    .await?;
    if let Some(se) = student_eph {
        let eph = vimora_core::secure::Ephemeral::new();
        let tp = eph.public();
        let sig = identity.sign_channel(student_nonce, teacher_nonce, &tp, &se);
        write_msg(
            wr,
            &TeacherMsg::Secure {
                eph: tp.to_vec(),
                sig,
            },
        )
        .await?;
        let (send, recv) = eph
            .finish(&se, &tp, &se, true)
            .ok_or_else(|| anyhow::anyhow!("invalid channel key from student"))?;
        wr.upgrade(send);
        rd.upgrade(recv);
    }
    Ok(())
}

async fn session(
    stream: TcpStream,
    addr: SocketAddr,
    hub: SharedHub,
    cfg: SharedConfig,
) -> Result<()> {
    stream.set_nodelay(true)?;
    let local_ip = stream.local_addr().ok().map(|a| a.ip());
    let (rd, wr) = stream.into_split();
    let (mut rd, mut wr) = (
        vimora_core::secure::Reader::new(rd),
        vimora_core::secure::Writer::new(wr),
    );

    let identity = hub.lock().unwrap().identity.clone();
    let teacher_nonce = auth::nonce();
    write_msg(
        &mut wr,
        &TeacherMsg::Hello {
            version: PROTOCOL_VERSION,
            nonce: teacher_nonce.clone(),
            teacher_key: identity.public(),
        },
    )
    .await?;
    let first: StudentMsg = tokio::time::timeout(
        Duration::from_secs(5),
        read_msg_max(&mut rd, vimora_core::net::MAX_PRE_AUTH_FRAME),
    )
    .await??;
    // A computer removed from its teacher says "I am free": listed until a teacher adds it.
    if let StudentMsg::Free(info) = first {
        let mut h = hub.lock().unwrap();
        // Dev aid: VIMORA_AUTOADD=1 adds every new computer at once (tests without clicking).
        if std::env::var_os("VIMORA_AUTOADD").is_some() {
            // The same path as the "Qo'shish" button (repeated until the computer is in).
            claim_retry(
                h.rt.clone(),
                hub.clone(),
                addr.ip(),
                info.key(),
                cfg.read().unwrap().port,
            );
        }
        // A hello that was already on its way when the computer joined must not bring it back
        // into the list.
        let key = info.key();
        let already = h.students.values().any(|s| s.info.key() == key)
            || h.joined
                .get(&key)
                .is_some_and(|j| j.0.elapsed().as_secs() < 15);
        if !already {
            h.free.insert(key, (info, addr.ip(), Instant::now(), false));
            h.repaint();
        }
        return Ok(());
    }
    let StudentMsg::Hello {
        version,
        nonce: student_nonce,
        info,
    } = first
    else {
        bail!("bad hello");
    };
    if version < MIN_PROTOCOL_VERSION {
        hub.lock().unwrap().log(
            Level::Warn,
            tf!(
                "{addr}: protokol versiyasi mos emas (v{version})",
                addr = addr,
                version = version
            ),
        );
        bail!("version mismatch");
    }
    // The student's half of the encrypted channel follows its hello at once. A student from
    // before the channel existed sends nothing: it simply stays on the plain stream.
    let student_eph: Option<[u8; 32]> = match tokio::time::timeout(
        Duration::from_millis(1500),
        read_msg_max::<_, StudentMsg>(&mut rd, vimora_core::net::MAX_PRE_AUTH_FRAME),
    )
    .await
    {
        Ok(Ok(StudentMsg::SecureOffer(e))) => e.try_into().ok(),
        _ => None,
    };
    // A computer the teacher removed from this teacher is not let back in (it stays free for
    // another teacher) until it is restored in the settings.
    let removed = cfg.read().unwrap().removed.contains(&info.key());
    if removed {
        // It still follows this teacher (removed while offline, or a freeze restored its
        // pairing after a restart): every time it knocks, let it in just long enough to
        // receive a signed "forget this teacher". Then it is free, shown in every teacher.
        let first = hub.lock().unwrap().unpaired.insert(info.key());
        {
            let payload = bincode::serialize(&vimora_core::PrivCommand::Unpair)?;
            let stream = thumb_stream(&cfg.read().unwrap());
            welcome(
                &mut rd,
                &mut wr,
                &identity,
                &student_nonce,
                &teacher_nonce,
                stream,
                student_eph,
            )
            .await?;
            write_msg(
                &mut wr,
                &TeacherMsg::Privileged {
                    counter: 1,
                    sig: identity.sign_priv(&student_nonce, 1, &payload),
                    payload,
                },
            )
            .await?;
            // Give the agent a moment to act on it before the connection closes.
            let _ =
                tokio::time::timeout(Duration::from_secs(3), read_msg::<_, StudentMsg>(&mut rd))
                    .await;
            if first {
                hub.lock().unwrap().log(
                    Level::Info,
                    tf!("{v0} o'qituvchidan ajratildi", v0 = info.label()),
                );
            }
        }
        // Still listed under "Skanerlash", so the teacher can add it back.
        {
            let mut h = hub.lock().unwrap();
            let paired = h.free.get(&info.key()).is_none_or(|f| f.3);
            h.free.insert(
                info.key(),
                (info.clone(), addr.ip(), Instant::now(), paired),
            );
            h.repaint();
        }
        bail!("removed computer {} turned away", info.label());
    }
    // Any agent on the network may join; the agent checks *our* signature and refuses to
    // be controlled by a teacher other than the one it paired with.
    let stream_cfg = thumb_stream(&cfg.read().unwrap());
    welcome(
        &mut rd,
        &mut wr,
        &identity,
        &student_nonce,
        &teacher_nonce,
        stream_cfg,
        student_eph,
    )
    .await?;

    let (tx, mut rx) = mpsc::channel::<TeacherMsg>(64);
    let input = crate::net_input::InputQueue::default();
    let kick = Arc::new(tokio::sync::Notify::new());
    let id = {
        let mut h = hub.lock().unwrap();
        // The same computer connecting again (its network changed, it restarted): the older
        // session is a dead one still waiting for its timeout. It goes now, so the computer is
        // never listed twice and commands never go down a dead connection.
        let key = info.key();
        let old: Vec<u64> = h
            .students
            .iter()
            .filter(|(_, s)| s.info.key() == key)
            .map(|(i, _)| *i)
            .collect();
        for i in old {
            if let Some(s) = h.students.remove(&i) {
                s.kick.notify_one();
            }
        }
        let was_listed = h.free.remove(&key).is_some() | h.claiming.remove(&key).is_some();
        if was_listed {
            h.joined
                .insert(key.clone(), (Instant::now(), info.clone(), addr.ip()));
        }
        h.next_id += 1;
        let id = h.next_id;
        h.students.insert(
            id,
            Student {
                kick: kick.clone(),
                addr,
                info: info.clone(),
                status: StudentStatus::default(),
                frame: None,
                frame_seq: 0,
                frame_size: (0, 0),
                tx: tx.clone(),
                input: input.clone(),
                connected_at: Instant::now(),
                help: None,
                alert: None,
                student_nonce: student_nonce.clone(),
                priv_counter: 0,
                apps: None,
                changes: None,
                sysinfo: None,
                security: None,
                last_result: None,
                reboot_needed: false,
                updates: None,
                prev_version: String::new(),
                version: String::new(),
                cursor: 0,
                battery: None,
            },
        );
        h.log(
            Level::Ok,
            tf!(
                "{v0} ulandi ({v1}, {v2})",
                v0 = info.label(),
                v1 = info.username,
                v2 = addr.ip()
            ),
        );
        h.mark_attendance(&info.key(), info.label(), &info.username);
        id
    };
    // Our computer's name, for the student's tray window.
    let _ = tx.try_send(TeacherMsg::Command(vimora_core::Command::TeacherInfo {
        name: cfg.read().unwrap().server_name.clone(),
    }));
    {
        // Remember every computer ever seen: it stays in the teacher (offline) after it
        // disconnects, until the teacher removes it.
        let mut c = cfg.write().unwrap();
        let entry = crate::config::KnownPc {
            label: info.label().to_string(),
            hostname: info.hostname.clone(),
            user: info.username.clone(),
            os: info.os.clone(),
            ip: addr.ip().to_string(),
            version: c
                .known_pcs
                .get(&info.key())
                .map(|k| k.version.clone())
                .unwrap_or_default(),
            prev_version: c
                .known_pcs
                .get(&info.key())
                .map(|k| k.prev_version.clone())
                .unwrap_or_default(),
            mac: info.machine_id.clone(),
            last_seen: unix_now(),
        };
        let a = c.known.insert(info.key(), info.label().to_string());
        let b = c.known_pcs.insert(info.key(), entry.clone());
        if a.is_none()
            || b.as_ref().is_none_or(|o| {
                o.label != entry.label
                    || o.ip != entry.ip
                    || o.user != entry.user
                    || o.mac != entry.mac
            })
        {
            crate::config::save(&c);
        }
    }

    let writer = tokio::spawn(async move {
        loop {
            let message = tokio::select! {
                biased;
                event = input.recv() => TeacherMsg::Input(event),
                message = rx.recv() => match message {
                    Some(message) => message,
                    None => break,
                },
            };
            if write_msg(&mut wr, &message).await.is_err() {
                break;
            }
        }
    });
    let pinger = {
        let tx = tx.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                if tx.send(TeacherMsg::Ping).await.is_err() {
                    break;
                }
            }
        })
    };

    // One pending frame per computer: slow decoding never stalls command/status reads.
    let (frame_tx, mut frame_rx) = tokio::sync::watch::channel::<Option<(u32, u32, Vec<u8>)>>(None);
    let decoder = {
        let hub = hub.clone();
        tokio::spawn(async move {
            while frame_rx.changed().await.is_ok() {
                let Some((width, height, jpeg)) = frame_rx.borrow_and_update().clone() else {
                    continue;
                };
                let started = Instant::now();
                let bytes = jpeg.len();
                let decoded = tokio::task::spawn_blocking(move || {
                    capture::decode_jpeg(&jpeg).map(|f| {
                        egui::ColorImage::from_rgba_unmultiplied(
                            [f.width as usize, f.height as usize],
                            &f.rgba,
                        )
                    })
                })
                .await;
                tracing::trace!(
                    decode_ms = started.elapsed().as_millis(),
                    bytes,
                    "screen decode"
                );
                if let Ok(Ok(img)) = decoded {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.frame = Some(img);
                        s.frame_seq += 1;
                        s.frame_size = (width, height);
                    }
                    if h.viewer == Some(id) {
                        if let Some(ctx) = &h.ctx {
                            ctx.request_repaint();
                        }
                    } else {
                        h.repaint();
                    }
                }
            }
        })
    };

    let mut net_tick = tokio::time::interval(Duration::from_secs(2));
    let mut net_misses = 0u32;
    let result: Result<()> = async {
        loop {
            // A network tick must not cancel a partially consumed message.
            let pending = tokio::time::timeout(Duration::from_secs(15), read_msg(&mut rd));
            tokio::pin!(pending);
            let read = loop {
                tokio::select! {
                    r = &mut pending => break r?,
                    _ = kick.notified() => return Ok(()), // replaced by a newer session
                    // This computer's address is gone (another network): the session is dead.
                    _ = net_tick.tick() => {
                        if local_ip.is_some_and(|ip| !vimora_core::net::local_ip_exists(ip)) {
                            net_misses += 1;
                            if net_misses >= 2 {
                                bail!("the network changed");
                            }
                        } else {
                            net_misses = 0;
                        }
                    }
                }
            };
            let msg: StudentMsg = match read {
                Ok(m) => m,
                // A newer agent's message this teacher doesn't know: skip it, stay connected.
                Err(e) if vimora_core::net::is_undecodable(&e) => continue,
                Err(e) => return Err(e),
            };
            if cfg.read().unwrap().removed.contains(&info.key()) {
                return Ok(()); // removed while connected
            }
            match msg {
                StudentMsg::Frame {
                    width,
                    height,
                    jpeg,
                } => {
                    {
                        let mut h = hub.lock().unwrap();
                        // This student's screen is shown to the class: pass the frame on.
                        if let Some((src, targets)) = h.relay.clone() {
                            if src == id {
                                h.send(
                                    &targets,
                                    &TeacherMsg::ShowFrame {
                                        width,
                                        height,
                                        jpeg: jpeg.clone(),
                                    },
                                );
                            }
                        }
                        if let Some((w, _)) = h.recording.get_mut(&id) {
                            if let Err(e) = w.frame(&jpeg) {
                                warn!("recording: {e}");
                            }
                        }
                    }
                    frame_tx.send_replace(Some((width, height, jpeg)));
                }
                StudentMsg::Status(mut st) => {
                    st.busy = st.busy.map(crate::system_message::localize);
                    st.shield_note = st.shield_note.map(crate::system_message::localize);
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.status = st;
                    }
                    h.repaint();
                }
                StudentMsg::CommandResult { ok, message } => {
                    if message.is_empty() {
                        continue;
                    }
                    // Chat delivery is a tick on the message, not a notification.
                    if ok && message == CHAT_DELIVERED {
                        hub.lock().unwrap().chat_delivered(id);
                        continue;
                    }
                    let label = info.label().to_string();
                    // An older Vimora on the computer doesn't know a newer command: say that,
                    // not the decoder's words.
                    let message = if message.contains("expected variant index") {
                        tr("VIMORA eski versiyada — avval uni yangilang").to_string()
                    } else {
                        crate::system_message::localize(message)
                    };
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.last_result = Some((ok, message.clone()));
                    }
                    // A Vimora update that failed: shown in the Updates drawer's table.
                    if !ok && message.to_lowercase().contains("vimora") {
                        if let Some(j) = h.vimora_jobs.get_mut(&info.key()) {
                            j.failed = Some(message.clone());
                        }
                    }
                    h.log(
                        if ok { Level::Info } else { Level::Warn },
                        format!("{label}: {message}"),
                    );
                    h.toast_result(ok, &label, &message);
                }
                StudentMsg::HelpRequest { text } => {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.help = Some(text.clone());
                    }
                    h.sounds.push(crate::sound::Sound::Alert);
                    h.log(
                        Level::Warn,
                        tf!(
                            "{v0} yordam so'rayapti: {text}",
                            v0 = info.label(),
                            text = text
                        ),
                    );
                }
                StudentMsg::Alert { text } => {
                    let text = crate::system_message::localize(text);
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.alert = Some((text.clone(), Instant::now()));
                    }
                    h.sounds.push(crate::sound::Sound::Alert);
                    h.log(Level::Warn, format!("{}: {text}", info.label()));
                }
                StudentMsg::PollAnswer {
                    id: pid,
                    choice,
                    text,
                } => {
                    let mut h = hub.lock().unwrap();
                    if let Some(p) = h.poll.as_mut().filter(|p| p.id == pid) {
                        p.answers.retain(|a| a.0 != id);
                        p.answers.push((
                            id,
                            info.label().to_string(),
                            choice,
                            text.chars().take(500).collect(),
                        ));
                    }
                    h.repaint();
                }
                StudentMsg::TestResult { id: tid, answers } => {
                    let mut h = hub.lock().unwrap();
                    if let Some(t) = h.test.as_mut().filter(|t| t.spec.def.id == tid) {
                        let points = t.spec.grade(&answers);
                        t.results
                            .insert(id, (info.label().to_string(), answers, points));
                    }
                    h.repaint();
                }
                StudentMsg::Collected(files) => {
                    let label = info.label().to_string();
                    let n = files.len();
                    let saved =
                        tokio::task::spawn_blocking(move || save_collected(&label, files)).await?;
                    let mut h = hub.lock().unwrap();
                    h.collected.insert(id, n);
                    match saved {
                        Ok(_) if n == 0 => {}
                        Ok(dir) => h.log(
                            Level::Ok,
                            tf!(
                                "{v0}: {n} ta fayl yig'ildi ({dir})",
                                v0 = info.label(),
                                n = n,
                                dir = dir.display().to_string()
                            ),
                        ),
                        Err(e) => h.log(
                            Level::Warn,
                            tf!("Topshiriqni saqlab bo'lmadi: {e}", e = e.to_string()),
                        ),
                    }
                    h.repaint();
                }
                // Only ever the first message of a connection (handled before the loop).
                StudentMsg::Free(_) => {}
                StudentMsg::RebootNeeded(on) => {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.reboot_needed = on;
                    }
                    h.repaint();
                }
                StudentMsg::SecurityInfo(sec) => {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.security = Some(sec);
                    }
                    h.repaint();
                }
                StudentMsg::SystemInfo(info) => {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.sysinfo = Some((info, Instant::now()));
                    }
                    h.repaint();
                }
                StudentMsg::Apps(list) => {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.apps = Some(list);
                    }
                    h.repaint();
                }
                StudentMsg::AgentVersion(v) => {
                    let v: String = v.chars().take(24).collect();
                    let mut c = cfg.write().unwrap();
                    let mut prev = String::new();
                    let mut changed = false;
                    if let Some(k) = c.known_pcs.get_mut(&info.key()) {
                        if k.version != v {
                            // Remembered: the drawer shows where it came from.
                            if !k.version.is_empty() {
                                k.prev_version = std::mem::take(&mut k.version);
                            }
                            k.version = v.clone();
                            changed = true;
                        }
                        prev = k.prev_version.clone();
                    }
                    if changed {
                        crate::config::save(&c);
                    }
                    drop(c);
                    if let Some(s) = hub.lock().unwrap().students.get_mut(&id) {
                        s.version = v.clone();
                        s.prev_version = prev;
                    }
                }
                StudentMsg::Updates(u) => {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.updates = Some(u);
                    }
                    h.repaint();
                }
                StudentMsg::SecureOffer(_) => {}
                StudentMsg::Battery(b) => {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.battery = b;
                    }
                    h.repaint();
                }
                StudentMsg::Clipboard(data) => {
                    let label = info.label().to_string();
                    let res =
                        tokio::task::spawn_blocking(move || to_clipboard(&label, data)).await?;
                    let mut h = hub.lock().unwrap();
                    match res {
                        Ok(what) => h.toast(
                            true,
                            tf!(
                                "{v0}: nusxalangan {what} sizning clipboard'ingizda",
                                v0 = info.label(),
                                what = what
                            ),
                        ),
                        Err(e) => h.log(
                            Level::Warn,
                            tf!("Clipboard'ni olib bo'lmadi: {e}", e = e.to_string()),
                        ),
                    }
                    h.repaint();
                }
                StudentMsg::Cursor(k) => {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.cursor = k;
                    }
                    h.repaint();
                }
                StudentMsg::Changes(list) => {
                    let mut h = hub.lock().unwrap();
                    if let Some(s) = h.students.get_mut(&id) {
                        s.changes = Some(list);
                    }
                    h.repaint();
                }
                StudentMsg::QuickReply(reply) => {
                    let mut h = hub.lock().unwrap();
                    h.replies.insert(info.key(), (reply, false));
                    h.repaint();
                }
                StudentMsg::Chat { text } => {
                    let mut h = hub.lock().unwrap();
                    // A reply means they have read what came before it.
                    h.chat_read(id);
                    h.chat_members.insert(id);
                    h.chat(false, info.label(), text);
                }
                StudentMsg::ChatFile { name, data } => {
                    let dir = dirs::document_dir()
                        .or_else(dirs::home_dir)
                        .unwrap_or_else(std::env::temp_dir)
                        .join("Vimora")
                        .join("Messages")
                        .join(id.to_string());
                    let name_for_save = name.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        vimora_core::fsutil::save_chat_file(&dir, &name_for_save, &data)
                    })
                    .await?;
                    let mut h = hub.lock().unwrap();
                    match result {
                        Ok(path) => {
                            h.chat_members.insert(id);
                            h.chat_read(id);
                            h.chat(false, info.label(), tf!("Fayl: {name}", name = name));
                            if let Some(m) = h.chat.back_mut() {
                                m.attachment = Some(path);
                            }
                            h.toast(
                                true,
                                tf!("{name}: chat fayli saqlandi", name = info.label()),
                            );
                        }
                        Err(e) => h.toast(false, tf!("Faylni saqlab bo'lmadi: {e}", e = e)),
                    }
                }
                StudentMsg::ChatRead => hub.lock().unwrap().chat_read(id),
                StudentMsg::Pong | StudentMsg::Hello { .. } => {}
            }
        }
    }
    .await;

    decoder.abort();
    writer.abort();
    pinger.abort();
    {
        let mut c = cfg.write().unwrap();
        if let Some(k) = c.known_pcs.get_mut(&info.key()) {
            k.last_seen = unix_now();
            crate::config::save(&c);
        }
    }
    let mut h = hub.lock().unwrap();
    // Only a session that is still the listed one reports the computer as gone (a replaced one
    // was removed when its successor came).
    if h.students.remove(&id).is_some() {
        h.log(Level::Info, tf!("{v0} uzildi", v0 = info.label()));
    }
    result
}

/// Captures the teacher's screen and streams it to the current show targets.
fn show_loop(hub: SharedHub, show: Arc<Show>) {
    let mut cap: Option<capture::Capturer> = None;
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cast: Option<crate::wayland_cast::Cast> = None;
    let mut last = Vec::new();
    #[allow(unused_mut, unused_variables)]
    let mut last_dims = (0u32, 0u32);
    let mut last_sent = Instant::now();
    // Tells the teacher why presenting stopped, in plain words, and stops it.
    let fail = |e: &anyhow::Error| {
        let s = format!("{e:#}");
        let msg = if s.contains("CAST_DENIED") {
            tr("Namoyish bekor qilindi: ekranni ulashishga ruxsat berilmadi.")
        } else if s.contains("NO_GSTREAMER") {
            tr("Namoyish uchun GStreamer kerak: sudo apt install gstreamer1.0-tools gstreamer1.0-pipewire")
        } else if s.contains("PORTAL") || s.contains("CAST_TIMEOUT") || s.contains("WAYLAND") {
            tr("Namoyish boshlanmadi: tizim ekranni ulashishga javob bermadi.")
        } else {
            tr("Namoyish to'xtadi: ekranni olib bo'lmadi.")
        };
        tracing::warn!("show capture failed: {s}");
        let mut h = hub.lock().unwrap();
        h.log(Level::Warn, msg);
        h.toast(false, msg);
        drop(h);
        show.active.store(false, Ordering::Relaxed);
    };
    let send = |width: u32, height: u32, jpeg: Vec<u8>| {
        let targets = show.targets.lock().unwrap().clone();
        hub.lock().unwrap().send(
            &targets,
            &TeacherMsg::ShowFrame {
                width,
                height,
                jpeg,
            },
        );
    };
    loop {
        if !show.active.load(Ordering::Relaxed) {
            // Not presenting: let go of the screen (ends the portal session on Wayland).
            cap = None;
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                cast = None;
            }
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let t0 = Instant::now();

        // Wayland: frames come from the desktop portal (see `wayland_cast`).
        #[cfg(all(unix, not(target_os = "macos")))]
        if crate::wayland_cast::is_wayland() {
            if cast.is_none() {
                match crate::wayland_cast::Cast::start() {
                    Ok(c) => {
                        cast = Some(c);
                        last.clear();
                    }
                    Err(e) => {
                        fail(&e);
                        continue;
                    }
                }
            }
            match cast.as_ref().unwrap().latest() {
                Ok(Some(f)) => {
                    last_sent = Instant::now();
                    last = f.jpeg.clone();
                    last_dims = (f.width, f.height);
                    send(f.width, f.height, f.jpeg);
                }
                // A still screen produces no new frames: repeat the last one for late joiners.
                Ok(None) => {
                    if !last.is_empty() && last_sent.elapsed() > Duration::from_secs(1) {
                        last_sent = Instant::now();
                        send(last_dims.0, last_dims.1, last.clone());
                    }
                }
                Err(e) => {
                    cast = None;
                    fail(&e);
                }
            }
            std::thread::sleep(Duration::from_millis(60).saturating_sub(t0.elapsed()));
            continue;
        }

        if cap.is_none() {
            match capture::Capturer::new() {
                Ok(mut c) => {
                    // The class sees where the teacher's pointer is.
                    c.set_cursor(true);
                    cap = Some(c);
                }
                Err(e) => {
                    fail(&e);
                    continue;
                }
            }
        }
        let frame = cap
            .as_mut()
            .unwrap()
            .capture()
            .and_then(|f| capture::encode_jpeg(&f, 1920, 70));
        match frame {
            Ok((width, height, jpeg)) => {
                if jpeg != last || last_sent.elapsed() > Duration::from_secs(1) {
                    last_sent = Instant::now();
                    last = jpeg.clone();
                    send(width, height, jpeg);
                }
            }
            Err(e) => {
                // Stop presenting instead of leaving students on a black screen.
                fail(&e);
                cap = None;
            }
        }
        std::thread::sleep(Duration::from_millis(100).saturating_sub(t0.elapsed()));
    }
}

/// "aabbccddeeff" (or with `:` / `-`) → six bytes.
pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 || hex == "000000000000" {
        return None;
    }
    let mut out = [0u8; 6];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Wake-on-LAN "magic packet": 6 × 0xFF, then the address 16 times.
pub fn magic_packet(mac: [u8; 6]) -> Vec<u8> {
    let mut p = vec![0xFFu8; 6];
    for _ in 0..16 {
        p.extend_from_slice(&mac);
    }
    p
}

/// Sends the magic packet to the LAN broadcast address (UDP ports 9 and 7).
pub fn wake_on_lan(mac: [u8; 6]) -> std::io::Result<()> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0")?;
    sock.set_broadcast(true)?;
    let packet = magic_packet(mac);
    let mut last = Ok(());
    for port in [9u16, 7] {
        if let Err(e) = sock.send_to(&packet, ("255.255.255.255", port)) {
            last = Err(e);
        }
    }
    last
}

#[cfg(test)]
mod wol_tests {
    use super::*;

    #[test]
    fn mac_and_packet() {
        assert_eq!(
            parse_mac("aa:bb:cc:dd:ee:ff"),
            Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff])
        );
        assert_eq!(parse_mac("AA-BB-CC-DD-EE-FF"), parse_mac("aabbccddeeff"));
        assert_eq!(parse_mac("000000000000"), None);
        assert_eq!(parse_mac("abc"), None);
        let p = magic_packet([1, 2, 3, 4, 5, 6]);
        assert_eq!(p.len(), 102);
        assert_eq!(&p[..6], &[0xFF; 6]);
        assert_eq!(&p[96..], &[1, 2, 3, 4, 5, 6]);
    }
}

/// Puts what a watched student copied onto the teacher's own clipboard. Files are saved first
/// (Documents/Vimora/Clipboard/<pc>) and then put on the clipboard as files. Returns what it
/// was, in words ("matn", "rasm", "2 ta fayl").
fn to_clipboard(label: &str, data: ClipData) -> anyhow::Result<String> {
    let mut board = arboard::Clipboard::new()?;
    Ok(match data {
        ClipData::Text(t) => {
            board.set_text(t)?;
            tr("matn").to_string()
        }
        ClipData::Image(png) => {
            let img =
                image::load_from_memory_with_format(&png, image::ImageFormat::Png)?.to_rgba8();
            board.set_image(arboard::ImageData {
                width: img.width() as usize,
                height: img.height() as usize,
                bytes: std::borrow::Cow::Owned(img.into_raw()),
            })?;
            tr("rasm").to_string()
        }
        ClipData::Files(files) => {
            let pc: String = label
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let dir = dirs::document_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(std::env::temp_dir)
                .join("Vimora")
                .join("Clipboard")
                .join(pc)
                .join(chrono::Local::now().format("%H%M%S").to_string());
            std::fs::create_dir_all(&dir)?;
            let mut paths = Vec::new();
            for (name, bytes) in &files {
                // Only the file's own name: nothing the student sent may leave the folder.
                let name = std::path::Path::new(name)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "fayl".into());
                let path = dir.join(name);
                std::fs::write(&path, bytes)?;
                paths.push(path);
            }
            board.set().file_list(&paths)?;
            tf!("{n} ta fayl", n = paths.len())
        }
    })
}

/// Documents/Vimora/Topshiriqlar/<day>: where collected assignments go (one folder per PC).
pub fn collected_root() -> std::path::PathBuf {
    dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("Vimora")
        .join("Topshiriqlar")
        .join(chrono::Local::now().format("%Y-%m-%d").to_string())
}

/// Writes one student's files under `collected_root()/<pc>/`.
fn save_collected(
    label: &str,
    files: Vec<(String, Vec<u8>)>,
) -> std::io::Result<std::path::PathBuf> {
    let pc: String = label
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = collected_root().join(pc);
    for (name, data) in files {
        let mut p = dir.clone();
        for part in name.split(['/', '\\']) {
            if part.is_empty() || part == "." || part == ".." || part.contains(':') {
                continue;
            }
            p.push(part);
        }
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&p, data)?;
    }
    Ok(dir)
}

/// A quick poll and the answers so far, in arrival order.
pub struct PollState {
    pub id: u32,
    pub question: String,
    pub options: Vec<String>,
    /// (student id, name, choice, text)
    pub answers: Vec<(u64, String, Option<u32>, String)>,
}

/// A test the teacher made: what students see, plus the right answers (teacher only).
#[derive(Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
pub struct TestSpec {
    pub def: vimora_core::TestDef,
    /// Per question: the right option's index, or accepted written answers ("a | b").
    pub correct: Vec<String>,
}

impl TestSpec {
    /// Points (one per right answer) for a student's answers.
    pub fn grade(&self, answers: &[vimora_core::TestAnswer]) -> u32 {
        let norm = |s: &str| s.trim().to_lowercase();
        answers
            .iter()
            .filter(|a| {
                let q = a.question as usize;
                let Some(right) = self.correct.get(q) else {
                    return false;
                };
                let Some(question) = self.def.questions.get(q) else {
                    return false;
                };
                if question.options.is_empty() {
                    !a.text.trim().is_empty()
                        && right
                            .split('|')
                            .any(|r| !r.trim().is_empty() && norm(r) == norm(&a.text))
                } else {
                    a.choice.map(|c| c.to_string()) == Some(right.trim().to_string())
                }
            })
            .count() as u32
    }
}

pub struct TestRun {
    pub spec: TestSpec,
    pub started: Instant,
    /// Student id → (name, answers, points).
    pub results: BTreeMap<u64, (String, Vec<vimora_core::TestAnswer>, u32)>,
    /// Students the test was sent to.
    pub sent_to: Vec<u64>,
}

fn attendance_file(day: &str) -> Option<std::path::PathBuf> {
    crate::config::dir().map(|d| d.join("attendance").join(format!("{day}.json")))
}

impl Hub {
    /// First connection of a computer today goes into the attendance list (kept on disk).
    pub fn mark_attendance(&mut self, key: &str, label: &str, user: &str) {
        let now = chrono::Local::now();
        let day = now.format("%Y-%m-%d").to_string();
        if self.attendance.0 != day {
            let loaded = attendance_file(&day)
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|j| serde_json::from_str(&j).ok())
                .unwrap_or_default();
            self.attendance = (day.clone(), loaded);
            self.stars.clear();
        }
        if self.attendance.1.contains_key(key) {
            return;
        }
        self.attendance.1.insert(
            key.to_string(),
            (
                label.to_string(),
                user.to_string(),
                now.format("%H:%M").to_string(),
            ),
        );
        if let Some(p) = attendance_file(&day) {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Ok(j) = serde_json::to_string(&self.attendance.1) {
                let _ = std::fs::write(p, j);
            }
        }
    }
}

impl Hub {
    /// Computers waiting to be added: free ones seen in the last 20 seconds, removed-but-paired
    /// ones in the last 3 minutes (they knock less often).
    pub fn free_now(&self) -> Vec<(String, vimora_core::StudentInfo, std::net::IpAddr)> {
        self.free
            .iter()
            .filter(|(_, v)| v.2.elapsed() < Duration::from_secs(if v.3 { 180 } else { 30 }))
            // One that is connected already is not waiting for anything.
            .filter(|(k, _)| !self.students.values().any(|s| s.info.key() == **k))
            .filter(|(k, _)| {
                !self
                    .claiming
                    .get(*k)
                    .is_some_and(|t| t.elapsed().as_secs() < 8)
            })
            .map(|(k, v)| (k.clone(), v.0.clone(), v.1))
            .collect()
    }

    /// The rows of the scan drawer: the free computers, the ones being added (a few seconds),
    /// and the ones that just joined (shown "added" for a moment).
    pub fn scan_rows(&self) -> Vec<ScanRow> {
        let mut rows: Vec<ScanRow> = self
            .free
            .iter()
            .filter(|(_, v)| v.2.elapsed() < Duration::from_secs(if v.3 { 180 } else { 30 }))
            .filter(|(k, _)| !self.students.values().any(|s| s.info.key() == **k))
            .map(|(k, v)| ScanRow {
                key: k.clone(),
                info: v.0.clone(),
                ip: v.1,
                state: if self
                    .claiming
                    .get(k)
                    .is_some_and(|t| t.elapsed().as_secs() < 8)
                {
                    ScanState::Joining
                } else {
                    ScanState::Free
                },
            })
            .collect();
        for (k, (t, info, ip)) in &self.joined {
            if t.elapsed().as_secs() < 3 && !rows.iter().any(|r| &r.key == k) {
                rows.push(ScanRow {
                    key: k.clone(),
                    info: info.clone(),
                    ip: *ip,
                    state: ScanState::Joined,
                });
            }
        }
        rows
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ScanState {
    /// Waiting to be added.
    Free,
    /// Told to join, not connected yet.
    Joining,
    /// Connected a moment ago.
    Joined,
}

pub struct ScanRow {
    pub key: String,
    pub info: vimora_core::StudentInfo,
    pub ip: std::net::IpAddr,
    pub state: ScanState,
}

/// "Skanerlash": asks every computer on the network that belongs to no teacher to show itself.
pub fn scan(teacher_port: u16) {
    let data = vimora_core::net::encode_scan(teacher_port);
    if let Ok(s) = std::net::UdpSocket::bind(("0.0.0.0", 0)) {
        let _ = s.set_broadcast(true);
        for ip in vimora_core::net::broadcast_targets() {
            for _ in 0..2 {
                let _ = s.send_to(&data, (ip, vimora_core::DISCOVERY_PORT));
            }
        }
    }
}

/// "Take this computer": tells a free computer to join this teacher. One round: straight to the
/// computer, and also to the network's broadcast addresses (only the computer with this key
/// acts on it) — a computer whose address was just learned may not be reachable by unicast yet
/// (ARP, a Wi-Fi power-save sleep), or a firewall may let one kind through and not the other.
pub fn claim(ip: std::net::IpAddr, key: &str, teacher_port: u16) {
    let data = vimora_core::net::encode_claim(key, teacher_port);
    if let Ok(s) = std::net::UdpSocket::bind(("0.0.0.0", 0)) {
        let _ = s.set_broadcast(true);
        for _ in 0..2 {
            let _ = s.send_to(&data, (ip, vimora_core::DISCOVERY_PORT));
        }
        for b in vimora_core::net::broadcast_targets() {
            let _ = s.send_to(&data, (b, vimora_core::DISCOVERY_PORT));
        }
    }
}

/// [`claim`] again and again (every 0.7 s, up to 10 s) until the computer is connected: a single
/// datagram that gets lost used to mean "never joins".
pub fn claim_retry(
    rt: Option<tokio::runtime::Handle>,
    hub: SharedHub,
    ip: std::net::IpAddr,
    key: String,
    port: u16,
) {
    claim(ip, &key, port);
    let Some(rt) = rt else { return };
    rt.spawn(async move {
        for _ in 0..14 {
            tokio::time::sleep(Duration::from_millis(700)).await;
            let joined = hub
                .lock()
                .unwrap()
                .students
                .values()
                .any(|s| s.info.key() == key);
            if joined {
                return;
            }
            let k = key.clone();
            let _ = tokio::task::spawn_blocking(move || claim(ip, &k, port)).await;
        }
    });
}
