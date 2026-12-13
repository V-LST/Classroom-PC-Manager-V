//! One authenticated teacher session: handshake, message loop and command execution.

use super::*;

type ScreenReceiver = tokio::sync::watch::Receiver<Option<Arc<StudentMsg>>>;

async fn next_outgoing(
    messages: &mut mpsc::Receiver<StudentMsg>,
    frames: &mut ScreenReceiver,
) -> Option<Arc<StudentMsg>> {
    loop {
        tokio::select! {
            biased;
            message = messages.recv() => return message.map(Arc::new),
            changed = frames.changed() => {
                if changed.is_err() { return None; }
                if let Some(frame) = frames.borrow_and_update().clone() {
                    return Some(frame);
                }
            }
        }
    }
}

#[cfg(test)]
mod outgoing_tests {
    use super::*;

    #[tokio::test]
    async fn control_precedes_only_the_newest_frame() {
        let (tx, mut rx) = mpsc::channel(2);
        let (pictures, mut frames) = tokio::sync::watch::channel(None);
        let old = Arc::new(StudentMsg::Frame {
            width: 1,
            height: 1,
            jpeg: vec![1],
        });
        let weak = Arc::downgrade(&old);
        pictures.send_replace(Some(old));
        for value in 2..=100 {
            pictures.send_replace(Some(Arc::new(StudentMsg::Frame {
                width: 1,
                height: 1,
                jpeg: vec![value],
            })));
        }
        assert!(
            weak.upgrade().is_none(),
            "old frames must be released, not queued"
        );
        tx.send(StudentMsg::Pong).await.unwrap();
        assert!(matches!(
            &*next_outgoing(&mut rx, &mut frames).await.unwrap(),
            StudentMsg::Pong
        ));
        match &*next_outgoing(&mut rx, &mut frames).await.unwrap() {
            StudentMsg::Frame { jpeg, .. } => assert_eq!(jpeg, &[100]),
            _ => panic!("expected newest frame"),
        }
        assert!(!frames.has_changed().unwrap());
        drop(tx);
        assert!(next_outgoing(&mut rx, &mut frames).await.is_none());
    }
}

pub(super) async fn session(
    cfg: &Config,
    addr: &str,
    ctx: &Ctx,
    ov_tx: &mpsc::Sender<OverlayReq>,
) -> Result<()> {
    let state = &ctx.state;
    // A teacher on the local network answers in milliseconds: an address that does not answer
    // within two seconds is an old one.
    let stream = tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(addr))
        .await
        .context("connect timeout")??;
    stream.set_nodelay(true)?;
    let local_ip = stream.local_addr().ok().map(|a| a.ip());
    let (rd, wr) = stream.into_split();
    let (mut rd, mut wr) = (
        vimora_core::secure::Reader::new(rd),
        vimora_core::secure::Writer::new(wr),
    );

    // --- handshake -------------------------------------------------------------------------
    let TeacherMsg::Hello {
        version,
        nonce: teacher_nonce,
        teacher_key,
    } = tokio::time::timeout(
        Duration::from_secs(5),
        read_msg_max(&mut rd, vimora_core::net::MAX_PRE_AUTH_FRAME),
    )
    .await??
    else {
        bail!("unexpected first message");
    };
    if version < MIN_PROTOCOL_VERSION {
        bail!("protocol mismatch: teacher v{version}, agent v{PROTOCOL_VERSION}");
    }
    let pinned = *ctx.pin.lock().unwrap();
    if pinned.is_some_and(|k| k != teacher_key) {
        bail!(
            "boshqa o'qituvchi ({}) — bu kompyuter boshqa o'qituvchiga bog'langan",
            auth::fingerprint(&teacher_key)
        );
    }
    let student_nonce = auth::nonce();
    let info = StudentInfo {
        hostname: system::hostname(),
        username: system::username(),
        os: std::env::consts::OS.into(),
        display_name: cfg.name.clone(),
        machine_id: system::machine_id(),
    };
    write_msg(
        &mut wr,
        &StudentMsg::Hello {
            version: PROTOCOL_VERSION,
            nonce: student_nonce.clone(),
            info,
        },
    )
    .await?;
    // Our half of the encrypted channel. A teacher from before it existed skips this message.
    let my_eph = vimora_core::secure::Ephemeral::new();
    let my_pub = my_eph.public();
    write_msg(&mut wr, &StudentMsg::SecureOffer(my_pub.to_vec())).await?;
    let TeacherMsg::Welcome {
        sig,
        stream: initial,
    } = tokio::time::timeout(
        Duration::from_secs(5),
        read_msg_max(&mut rd, vimora_core::net::MAX_PRE_AUTH_FRAME),
    )
    .await??
    else {
        bail!("unexpected welcome");
    };
    // The teacher must prove it owns the key it announced (no impersonation of a paired teacher).
    if !auth::verify_welcome(&teacher_key, &student_nonce, &teacher_nonce, &sig) {
        bail!("o'qituvchi imzosi noto'g'ri — e'tiborsiz qoldirildi");
    }
    // The service pairs on first contact (and refuses a different teacher afterwards).
    match service::call(IpcReq::VerifyServer {
        teacher_key,
        student_nonce: student_nonce.clone(),
        teacher_nonce: teacher_nonce.clone(),
        sig: sig.clone(),
    })
    .await
    {
        Ok(IpcResp::Verified(true)) | Err(_) => {}
        Ok(_) => bail!("VIMORA xizmati bu o'qituvchini rad etdi (boshqa o'qituvchiga bog'langan)"),
    }
    // --- encrypted channel ---------------------------------------------------------------------
    // The teacher's half arrives right after the welcome, signed over both halves.
    let mut carry: Option<TeacherMsg> = None;
    let mut secure = false;
    match tokio::time::timeout(Duration::from_secs(3), read_msg::<_, TeacherMsg>(&mut rd)).await {
        Ok(Ok(TeacherMsg::Secure { eph, sig })) => {
            if !auth::verify_channel(
                &teacher_key,
                &student_nonce,
                &teacher_nonce,
                &eph,
                &my_pub,
                &sig,
            ) {
                bail!("kanal imzosi noto'g'ri — ulanish rad etildi");
            }
            let eph: [u8; 32] = eph
                .try_into()
                .map_err(|_| anyhow::anyhow!("kanal kaliti noto'g'ri"))?;
            let (send, recv) = my_eph
                .finish(&eph, &eph, &my_pub, false)
                .context("kanal kaliti yaroqsiz")?;
            wr.upgrade(send);
            rd.upgrade(recv);
            secure = true;
        }
        // A teacher from before the channel existed: its first message is a normal one.
        Ok(Ok(other)) => carry = Some(other),
        Ok(Err(e)) if vimora_core::net::is_undecodable(&e) => {}
        Ok(Err(e)) => return Err(e),
        Err(_) => {}
    }
    if secure {
        crate::config::set_secure_seen(&teacher_key);
    } else if crate::config::secure_seen(&teacher_key) {
        // This teacher spoke encrypted before: a plain session now means someone is in between.
        bail!("shifrsiz ulanish rad etildi (o'qituvchi avval shifrlangan kanal ishlatgan)");
    }
    if pinned.is_none() {
        info!("paired with teacher {}", auth::fingerprint(&teacher_key));
        crate::config::save_pin(&teacher_key);
        crate::config::set_released(false);
        *ctx.pin.lock().unwrap() = Some(teacher_key);
    }
    *ctx.session.lock().unwrap() = (student_nonce.clone(), 0);
    // Kept so the service can be told about this session again if it was restarted meanwhile
    // (a restarted service knows no sessions: the commands would be turned away).
    *HANDSHAKE.lock().unwrap() = Some((
        teacher_key,
        student_nonce.clone(),
        teacher_nonce.clone(),
        sig.clone(),
    ));
    info!("authenticated with teacher {addr}");
    crate::config::save_last_teacher(addr);
    {
        let mut s = state.lock().unwrap();
        s.connected = true;
        s.disconnected_at = None;
        if let Some(n) = super::TEACHER_NAMES.lock().unwrap().get(addr) {
            s.teacher = Some(n.clone());
        }
    }

    // --- writer ----------------------------------------------------------------------------
    let (tx, mut rx) = mpsc::channel::<StudentMsg>(32);
    *ctx.uplink.lock().unwrap() = Some(tx.clone());
    if super::TAMPERED.swap(false, std::sync::atomic::Ordering::Relaxed) {
        let _ = tx.try_send(StudentMsg::Alert {
            text: "The student program was stopped and restarted".into(),
        });
    }
    // The battery for the teacher's card: now, then whenever it changes (checked every 20 s).
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut last: Option<Option<vimora_core::BatteryInfo>> = None;
            loop {
                let now = tokio::task::spawn_blocking(crate::sysmon::battery)
                    .await
                    .unwrap_or(None);
                if last.as_ref() != Some(&now) {
                    last = Some(now);
                    if tx.send(StudentMsg::Battery(now)).await.is_err() {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_secs(20)).await;
            }
        });
    }
    let (frame_tx, mut frame_rx) = tokio::sync::watch::channel::<Option<Arc<StudentMsg>>>(None);
    let writer = tokio::spawn(async move {
        while let Some(m) = next_outgoing(&mut rx, &mut frame_rx).await {
            // A teacher that stops reading must not freeze the student: reconnect on timeout.
            match tokio::time::timeout(Duration::from_secs(20), write_msg(&mut wr, &*m)).await {
                Ok(Ok(())) => {}
                _ => break,
            }
        }
    });

    // --- screen capture thread ---------------------------------------------------------------
    let stream_cfg = Arc::new(Mutex::new(initial));
    let stop = Arc::new(AtomicBool::new(false));
    {
        let (cfg, stop, tx) = (stream_cfg.clone(), stop.clone(), tx.clone());
        std::thread::spawn(move || capture_loop(cfg, stop, tx, frame_tx));
    }

    // --- remote-control thread -------------------------------------------------------------
    let (in_tx, in_rx) = std::sync::mpsc::channel::<vimora_core::InputEvent>();
    std::thread::spawn(move || {
        let mut inj: Option<input::Injector> = None;
        let mut releases = Vec::new();
        while let Ok(ev) = in_rx.recv() {
            if inj.is_none() {
                match input::Injector::new() {
                    Ok(i) => inj = Some(i),
                    Err(e) => {
                        warn!("remote control unavailable: {e:#}");
                        continue;
                    }
                }
            }
            if let Some(i) = &mut inj {
                if let Err(e) = i.inject(&ev) {
                    warn!("inject: {e:#}");
                } else {
                    let release = match &ev {
                        vimora_core::InputEvent::MouseButton { button, .. } => {
                            Some(vimora_core::InputEvent::MouseButton {
                                button: *button,
                                down: false,
                            })
                        }
                        vimora_core::InputEvent::Key { key, .. } => {
                            Some(vimora_core::InputEvent::Key {
                                key: *key,
                                down: false,
                            })
                        }
                        _ => None,
                    };
                    if let Some(release) = release {
                        releases.retain(|event| event != &release);
                        if matches!(
                            ev,
                            vimora_core::InputEvent::MouseButton { down: true, .. }
                                | vimora_core::InputEvent::Key { down: true, .. }
                        ) {
                            releases.push(release);
                        }
                    }
                }
            }
        }
        // A lost session must not leave the teacher's mouse button or special key held.
        if let Some(i) = &mut inj {
            for release in releases {
                let _ = i.inject(&release);
            }
        }
    });

    let send_status = |tx: &mpsc::Sender<StudentMsg>| {
        let st = state.lock().unwrap().status();
        let _ = tx.try_send(StudentMsg::Status(st));
    };
    send_status(&tx);
    let _ = tx.try_send(StudentMsg::AgentVersion(env!("CARGO_PKG_VERSION").into()));

    // --- privileged commands: their own worker ---------------------------------------------
    // They can take a while (a long block list, an installer): they run one after another, in
    // order (the counters must not go backwards) but apart from the read loop, so everything
    // else the teacher sends keeps being handled meanwhile.
    let goodbye = Arc::new(tokio::sync::Notify::new());
    let (ptx, mut prx) = mpsc::unbounded_channel::<(u64, Vec<u8>, Vec<u8>)>();
    let worker = {
        let (wctx, wtx, bye) = (Ctx::clone(ctx), tx.clone(), goodbye.clone());
        tokio::spawn(async move {
            while let Some((counter, payload, sig)) = prx.recv().await {
                let (ok, message) = match privileged(&wctx, counter, payload, sig).await {
                    Ok(m) => (true, m),
                    Err(e) => (false, format!("{e:#}")),
                };
                let _ = wtx.send(StudentMsg::CommandResult { ok, message }).await;
                let st = wctx.state.lock().unwrap().status();
                let _ = wtx.try_send(StudentMsg::Status(st));
                // Removed from this teacher: say goodbye (the result above still goes out).
                if *UNPAIRED.lock().unwrap() {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    bye.notify_one();
                }
            }
        })
    };

    // --- ordinary commands: also their own worker ------------------------------------------
    // One slow command (a long block list, a service call that waits seconds) must not stop the
    // read loop below from answering the teacher's pings: a teacher that hears nothing takes the
    // computer for gone. They run one after another, in order (lock, then unlock …).
    let (ctx_tx, mut crx) = mpsc::unbounded_channel::<Command>();
    let cworker = {
        let (wctx, wov, wstream, wtx) = (
            Ctx::clone(ctx),
            ov_tx.clone(),
            stream_cfg.clone(),
            tx.clone(),
        );
        tokio::spawn(async move {
            while let Some(cmd) = crx.recv().await {
                if let Some(res) = handle_command(cmd, &wctx, &wov, &wstream).await {
                    let (ok, message) = match res {
                        Ok(m) => (true, m),
                        Err(e) => (false, format!("{e:#}")),
                    };
                    let _ = wtx.send(StudentMsg::CommandResult { ok, message }).await;
                }
                let st = wctx.state.lock().unwrap().status();
                let _ = wtx.try_send(StudentMsg::Status(st));
            }
        })
    };

    let mut net_tick = tokio::time::interval(Duration::from_secs(2));
    // The address check needs two misses in a row (a list read in the middle of a change).
    let mut net_misses = 0u32;
    // --- main read loop ----------------------------------------------------------------------
    let result: Result<()> = async {
        loop {
            let msg: TeacherMsg = match if let Some(m) = carry.take() {
                Ok(m)
            } else {
                // Preserve partial framing state across periodic network checks.
                let pending = tokio::time::timeout(Duration::from_secs(15), read_msg(&mut rd));
                tokio::pin!(pending);
                loop {
                    tokio::select! {
                        r = &mut pending => {
                            break r.context("teacher timed out")?;
                        }
                        _ = goodbye.notified() => bail!("o'qituvchidan ajratildi"),
                        // The network changed under the session: it is dead, start looking again.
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
                }
            } {
                Ok(m) => m,
                // A newer teacher's message this agent doesn't know: skip it.
                Err(e) if vimora_core::net::is_undecodable(&e) => continue,
                Err(e) => return Err(e),
            };
            match msg {
                TeacherMsg::Ping => {
                    let _ = tx.try_send(StudentMsg::Pong);
                }
                TeacherMsg::Input(ev) => {
                    let _ = in_tx.send(ev);
                }
                TeacherMsg::ShowFrame { jpeg, .. } => {
                    let _ = ov_tx.try_send(OverlayReq::Frame(jpeg));
                }
                TeacherMsg::Command(Command::GetSecurityInfo) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if let Ok(info) = tokio::task::spawn_blocking(crate::secinfo::collect).await
                        {
                            let _ = tx.send(StudentMsg::SecurityInfo(info)).await;
                        }
                    });
                }
                TeacherMsg::Command(Command::CollectFiles) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if let Ok(files) =
                            tokio::task::spawn_blocking(system::collect_assignments).await
                        {
                            let _ = tx.send(StudentMsg::Collected(files)).await;
                        }
                    });
                }
                TeacherMsg::Command(Command::GetSystemInfo) => {
                    // Sampled off the async threads (the first sample waits a moment).
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if let Ok(info) = tokio::task::spawn_blocking(crate::sysmon::snapshot).await
                        {
                            let _ = tx.send(StudentMsg::SystemInfo(info)).await;
                        }
                    });
                }
                TeacherMsg::Command(Command::SetStream(config)) => {
                    // Capture settings must not wait for a slow browser/file operation.
                    set_stream(&stream_cfg, config);
                }
                TeacherMsg::Command(cmd) => {
                    let _ = ctx_tx.send(cmd);
                }
                TeacherMsg::Privileged {
                    counter,
                    payload,
                    sig,
                } => {
                    let _ = ptx.send((counter, payload, sig));
                }
                TeacherMsg::Hello { .. }
                | TeacherMsg::Welcome { .. }
                | TeacherMsg::Secure { .. } => {}
            }
        }
    }
    .await;

    stop.store(true, Ordering::Relaxed);
    writer.abort();
    worker.abort();
    cworker.abort();
    result
}

fn set_stream(stream_cfg: &Mutex<StreamConfig>, config: StreamConfig) {
    let live = config.interval_ms > 0 && config.interval_ms <= 300 && config.max_width >= 1000;
    *stream_cfg.lock().unwrap() = config;
    crate::watched::set(live);
    tracing::debug!(
        interval_ms = config.interval_ms,
        width = config.max_width,
        quality = config.quality,
        "screen stream configured"
    );
}

/// Executes a command. Returns `Some(result)` for commands whose outcome is reported back.
/// The accepted handshake of the running session: (teacher key, student nonce, teacher nonce,
/// signature).
static HANDSHAKE: Mutex<Option<Handshake>> = Mutex::new(None);

type Handshake = (vimora_core::auth::TeacherKey, Vec<u8>, Vec<u8>, Vec<u8>);

pub(super) async fn handle_command(
    cmd: Command,
    ctx: &Ctx,
    ov_tx: &mpsc::Sender<OverlayReq>,
    stream_cfg: &Arc<Mutex<StreamConfig>>,
) -> Option<Result<String>> {
    let state = &ctx.state;
    let sync = || async {
        let _ = ov_tx.send(OverlayReq::Sync).await;
    };
    match cmd {
        Command::TeacherInfo { name } => {
            state.lock().unwrap().teacher = Some(name).filter(|n| !n.trim().is_empty());
            None
        }
        Command::Lock { title, message } => {
            state.lock().unwrap().lock = Some((title, message));
            save_lock(state);
            sync().await;
            None
        }
        Command::Unlock => {
            {
                let mut s = state.lock().unwrap();
                s.lock = None;
                s.unlock = None;
            }
            save_lock(state);
            sync().await;
            None
        }
        Command::LockStyle { icon } => {
            state.lock().unwrap().lock_icon = icon;
            save_lock(state);
            sync().await;
            None
        }
        Command::LockLook(look) => {
            state.lock().unwrap().lock_look = look;
            save_lock(state);
            sync().await;
            None
        }
        Command::UnlockCode { salt, hash, digits } => {
            state.lock().unwrap().unlock =
                (!hash.is_empty()).then_some((salt, hash, digits.clamp(4, 8)));
            save_lock(state);
            sync().await;
            None
        }
        Command::ShowStart => {
            state.lock().unwrap().show = true;
            sync().await;
            None
        }
        Command::ShowStop => {
            state.lock().unwrap().show = false;
            sync().await;
            None
        }
        Command::SetStream(c) => {
            set_stream(stream_cfg, c);
            None
        }
        Command::InputLock { keyboard, mouse } => Some(crate::inputlock::set(keyboard, mouse)),
        Command::ClearHelp => {
            state.lock().unwrap().help = false;
            None
        }
        Command::SetAppAllowlist(list) => {
            let n = list.len();
            state.lock().unwrap().allow_apps = list;
            save_apps(state);
            Some(Ok(if n == 0 {
                "Application allowlist disabled".to_string()
            } else if cfg!(windows) {
                format!("Allowed applications: {n}")
            } else {
                "Application allowlist is only supported on Windows".to_string()
            }))
        }
        Command::SetAppBlocklist(list) => {
            let n = list.len();
            state.lock().unwrap().apps = list;
            save_apps(state);
            Some(Ok(format!("Blocked applications: {n}")))
        }
        Command::SetNetPolicy(_) => Some(Err(anyhow::anyhow!(
            "Outdated teacher version: update the teacher program"
        ))),
        Command::Message { text, .. } => {
            Some(chat_supervisor::deliver(ctx, &text).map(|_| "Message delivered".into()))
        }
        Command::ChatFile { name, data } => Some(
            chat_supervisor::deliver_file(ctx, &name, &data).map(|_| "Message delivered".into()),
        ),
        Command::ChatEnd => {
            chat_supervisor::end(ctx);
            None
        }
        Command::KillProcess(pid) => Some(crate::sysmon::kill(pid)),
        Command::OpenFile(name) => Some(system::open_received(&name)),
        Command::CloseWindows => Some(
            tokio::task::spawn_blocking(crate::closewin::close_all)
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!("{e}"))),
        ),
        Command::Poll {
            id,
            question,
            options,
        } => {
            lesson_supervisor::poll(ctx, id, question, options);
            None
        }
        Command::PollEnd => {
            lesson_supervisor::poll_end();
            None
        }
        Command::LessonBanner { goal, end_unix } => {
            lesson_supervisor::banner(ctx, goal, end_unix);
            None
        }
        Command::StartTest(def) => {
            lesson_supervisor::test(ctx, def);
            None
        }
        Command::EndTest => {
            lesson_supervisor::test_end();
            None
        }
        // Answered in the session loop (it needs the outgoing channel).
        Command::CollectFiles | Command::GetSecurityInfo => None,
        // Answered in the session loop (it needs the outgoing channel).
        Command::GetSystemInfo => None,
        Command::OpenUrl(url) => {
            // Off the async threads: on Windows it waits a few seconds for the browser window.
            let u = url.clone();
            let res = tokio::task::spawn_blocking(move || system::open_url(&u))
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!("{e}")));
            Some(res.map(|_| format!("Opened: {url}")))
        }
        Command::Run { program, args } => {
            Some(system::run_program(&program, &args).map(|_| format!("Started: {program}")))
        }
        Command::Power(a) => Some(system::power(a).map(|_| format!("{a:?}"))),
        Command::InstallUpdate {
            name,
            data,
            sums,
            sig,
        } => Some(install_from_teacher(name, data, sums, sig).await),
        Command::SendFile { name, data } => Some(
            tokio::task::spawn_blocking(move || system::save_file(&name, &data))
                .await
                .unwrap()
                .map(|p| format!("Saved: {}", p.display())),
        ),
    }
}

/// A Vimora installer from the teacher: saved to a temporary file and handed to the service,
/// which checks the signature itself (the agent is not trusted with that).
async fn install_from_teacher(
    name: String,
    data: Vec<u8>,
    sums: String,
    sig: String,
) -> anyhow::Result<String> {
    // Only a plain file name: nothing outside the folder.
    let name = std::path::Path::new(&name)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| anyhow::anyhow!("fayl nomi noto'g'ri"))?;
    let dir = std::env::temp_dir().join("vimora-lan-update");
    let path = dir.join(&name);
    let p2 = path.clone();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&p2, &data)
    })
    .await??;
    let res = service::call(IpcReq::InstallUpdate {
        path: path.to_string_lossy().into_owned(),
        sums,
        sig,
    })
    .await;
    let _ = std::fs::remove_file(&path);
    match res? {
        IpcResp::Done { ok: true, message } => Ok(message),
        IpcResp::Done { ok: false, message } => Err(anyhow::anyhow!(message)),
        _ => Err(anyhow::anyhow!("VIMORA xizmati noto'g'ri javob berdi")),
    }
}

/// Handles a teacher-signed privileged command: forwards it to the Vimora service, or (dev mode,
/// no service running) verifies it against the paired teacher and runs it locally.
fn requires_lock_service(command: &PrivCommand) -> bool {
    matches!(
        command,
        PrivCommand::SetStudentLock(_)
            | PrivCommand::SetStudentLockV2(_)
            | PrivCommand::SetStudentLockPolicy(_)
    )
}

#[cfg(test)]
mod persistent_service_tests {
    use super::*;
    #[test]
    fn all_persistent_lock_variants_require_the_service_even_when_unlocking() {
        for command in [
            PrivCommand::SetStudentLock(None),
            PrivCommand::SetStudentLockV2(None),
            PrivCommand::SetStudentLockPolicy(Default::default()),
        ] {
            assert!(requires_lock_service(&command));
        }
        assert!(!requires_lock_service(&PrivCommand::ListApps));
    }
}

pub(super) async fn privileged(
    ctx: &Ctx,
    counter: u64,
    payload: Vec<u8>,
    sig: Vec<u8>,
) -> Result<String> {
    let cmd: PrivCommand = bincode::deserialize(&payload)?;
    // Sound belongs to the user's session: the agent mutes it, the service does the rest.
    // (Only the signature is checked here; the counter is checked where the command runs.)
    if let PrivCommand::SetDevicePolicy(p) = &cmd {
        let genuine = {
            let key = *ctx.pin.lock().unwrap();
            let s = ctx.session.lock().unwrap();
            key.is_some_and(|k| auth::verify_priv(&k, &s.0, counter, &payload, &sig))
        };
        if genuine {
            let off = p.sound_off;
            let _ = tokio::task::spawn_blocking(move || crate::audio::set_off(off)).await;
        }
    }
    // Logging off has to happen in the user's own session.
    if cmd == PrivCommand::Power(PowerAction::Logoff) {
        verify_locally(ctx, counter, &payload, &sig)?;
        system::power(PowerAction::Logoff)?;
        return Ok("seansdan chiqarilmoqda".into());
    }
    let student_nonce = ctx.session.lock().unwrap().0.clone();
    // The service may be starting again (it is restarted within a second or two when it was
    // ended): a few tries before the command is run here without its rights.
    let mut reply = Err(anyhow::anyhow!("no try"));
    for _ in 0..4 {
        reply = service::call(IpcReq::Privileged {
            student_nonce: student_nonce.clone(),
            counter,
            payload: payload.clone(),
            sig: sig.clone(),
        })
        .await;
        // The service restarted and forgot this session: tell it again and go on.
        if matches!(&reply, Ok(IpcResp::Done { ok: false, message }) if message == "o'qituvchi sessiyasi yo'q")
        {
            let saved = HANDSHAKE.lock().unwrap().clone();
            if let Some((teacher_key, student_nonce, teacher_nonce, sig)) = saved {
                let _ = service::call(IpcReq::VerifyServer {
                    teacher_key,
                    student_nonce,
                    teacher_nonce,
                    sig,
                })
                .await;
                // The counter of the new session starts again: ours must still be higher.
                continue;
            }
        }
        if reply.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let res = match reply {
        Ok(IpcResp::Done { ok: true, message }) => Ok(message),
        Ok(IpcResp::Done { ok: false, message }) => Err(anyhow::anyhow!(message)),
        Ok(_) => Err(anyhow::anyhow!("VIMORA xizmati noto'g'ri javob berdi")),
        Err(e) if requires_lock_service(&cmd) => Err(anyhow::anyhow!(
            "{}: {e:#}",
            crate::layout::text(
                "Persistent locking requires the updated student service; the lock was not saved",
                "Для постоянной блокировки нужна обновлённая служба ученической программы; блокировка не сохранена"
            )
        )),
        Err(e) => {
            // No service: run here (works only if the agent itself has the rights).
            verify_locally(ctx, counter, &payload, &sig)?;
            let (engine, c) = (ctx.engine.clone(), cmd.clone());
            tokio::task::spawn_blocking(move || engine.execute(c))
                .await?
                .map_err(|err| {
                    // The service's problem first (the list in the teacher cuts long lines).
                    anyhow::anyhow!("VIMORA xizmatiga ulanib bo'lmadi: {e:#} — bu kompyuterda bajarilganda: {err:#}")
                })
        }
    };
    if cmd == PrivCommand::Unpair {
        // With or without a service: forget the teacher on the agent side too.
        if res.is_err() {
            verify_locally(ctx, counter, &payload, &sig)?;
        }
        let _ = crate::config::forget_pin();
        // The teacher's address is kept: the free PC tells it "I am free" directly, even where
        // broadcasts do not get through.
        // Free now: listed in every teacher until a teacher adds it.
        crate::config::set_released(true);
        *ctx.pin.lock().unwrap() = None;
        *UNPAIRED.lock().unwrap() = true;
        return Ok("Kompyuter o'qituvchidan ajratildi".into());
    }
    if res.is_ok() && matches!(cmd, PrivCommand::ListChanges | PrivCommand::CommitPaths(_)) {
        // The overlay content changed: report it to the teacher.
        let list = match service::call(IpcReq::Changes).await {
            Ok(IpcResp::Changes(l)) => l,
            _ => ctx.engine.changes(),
        };
        if let (Some(list), Some(tx)) = (list, ctx.uplink.lock().unwrap().as_ref()) {
            let _ = tx.try_send(StudentMsg::Changes(list));
        }
    }
    if res.is_ok() {
        if let PrivCommand::SetNetPolicy(p) = cmd {
            // The keyword watcher runs here, in the user's session.
            let mut p = p;
            p.keywords = p
                .keywords
                .iter()
                .map(|k| netcontrol::normalize(k))
                .filter(|k| !k.is_empty())
                .collect();
            ctx.state.lock().unwrap().net = p;
        }
    }
    res
}

pub(super) fn verify_locally(ctx: &Ctx, counter: u64, payload: &[u8], sig: &[u8]) -> Result<()> {
    let Some(key) = *ctx.pin.lock().unwrap() else {
        bail!("kompyuter hali o'qituvchiga bog'lanmagan");
    };
    let mut s = ctx.session.lock().unwrap();
    if counter <= s.1 || !auth::verify_priv(&key, &s.0, counter, payload, sig) {
        bail!("imzo noto'g'ri — buyruq rad etildi");
    }
    s.1 = counter;
    Ok(())
}
