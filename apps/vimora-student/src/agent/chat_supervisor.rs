//! Keeps the student's chat panel alive and forwards messages and attachments.

use super::*;
use crate::chat::{ChatIn, ChatOut};
use std::io::{BufRead, Write};
use std::process::{Child, ChildStdin};

pub(super) struct ChatProc {
    child: Child,
    stdin: ChildStdin,
}

pub(super) type SharedChat = Arc<Mutex<Option<ChatProc>>>;

fn frame(msg: &ChatIn) -> Result<Vec<u8>> {
    let body = bincode::serialize(msg)?;
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend(body);
    Ok(out)
}

fn spawn(ctx: &Ctx) -> Result<ChatProc> {
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.arg("chat").stdin(Stdio::piped()).stdout(Stdio::piped());
    #[cfg(all(unix, not(target_os = "macos")))]
    if std::env::var_os("DISPLAY").is_some() {
        cmd.env_remove("WAYLAND_DISPLAY");
    }
    let mut child = cmd.spawn()?;
    let stdin = child.stdin.take().context("no stdin")?;
    let stdout = child.stdout.take().context("no stdout")?;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
        {
            if line.trim() == "READ" {
                if let Some(tx) = ctx.uplink.lock().unwrap().as_ref() {
                    let _ = tx.try_send(StudentMsg::ChatRead);
                }
                continue;
            }
            let Ok(action) = serde_json::from_str::<ChatOut>(&line) else {
                continue;
            };
            let result = forward(&ctx, action);
            if let Err(e) = result {
                let _ = send_input(
                    &ctx,
                    &ChatIn::Notice(format!(
                        "{}: {e}",
                        crate::layout::text("Not sent", "Не отправлено")
                    )),
                );
            }
        }
    });
    Ok(ChatProc { child, stdin })
}

fn forward(ctx: &Ctx, action: ChatOut) -> Result<()> {
    anyhow::ensure!(
        super::chat_allowed(ctx),
        "{}",
        crate::layout::text(
            "Chat is unavailable while locked or disconnected",
            "Чат недоступен при блокировке или отсутствии связи"
        )
    );
    let tx = ctx
        .uplink
        .lock()
        .unwrap()
        .clone()
        .context(crate::layout::text(
            "No connection to the teacher",
            "Нет связи с учителем",
        ))?;
    let (msg, text, path) = match action {
        ChatOut::Text(text) => {
            let text = text.trim().to_string();
            anyhow::ensure!(
                !text.is_empty() && text.len() <= 16 * 1024,
                "{}",
                crate::layout::text(
                    "Message is empty or too long",
                    "Сообщение пустое или слишком длинное"
                )
            );
            (StudentMsg::Chat { text: text.clone() }, text, None)
        }
        ChatOut::QuickReply(reply) => {
            let text = reply
                .text(crate::layout::text("en", "ru") == "ru")
                .to_string();
            // Preserve a readable chat reply for teachers predating structured statuses.
            tx.blocking_send(StudentMsg::Chat { text: text.clone() })
                .context(crate::layout::text(
                    "Connection to the teacher was lost",
                    "Связь с учителем потеряна",
                ))?;
            (StudentMsg::QuickReply(reply), text, None)
        }
        ChatOut::File(path) => {
            let (name, data) = vimora_core::fsutil::read_chat_file(&path)?;
            let text = format!("{}: {name}", crate::layout::text("File", "Файл"));
            (StudentMsg::ChatFile { name, data }, text, Some(path))
        }
    };
    // Reading an attachment may take time: recheck all effective locks before enqueueing.
    anyhow::ensure!(
        super::chat_allowed(ctx),
        "{}",
        crate::layout::text(
            "Chat is unavailable while locked or disconnected",
            "Чат недоступен при блокировке или отсутствии связи"
        )
    );
    tx.blocking_send(msg).context(crate::layout::text(
        "Connection to the teacher was lost",
        "Связь с учителем потеряна",
    ))?;
    send_input(
        ctx,
        &ChatIn::Own {
            text,
            path,
            time: crate::chat::now_hhmm(),
        },
    )
}

fn send_input(ctx: &Ctx, input: &ChatIn) -> Result<()> {
    let msg = frame(input)?;
    let mut slot = ctx.chat.lock().unwrap();
    let alive = slot
        .as_mut()
        .is_some_and(|c| matches!(c.child.try_wait(), Ok(None)));
    if !alive {
        *slot = Some(spawn(ctx)?);
    }
    let proc_ = slot.as_mut().expect("chat process");
    if proc_
        .stdin
        .write_all(&msg)
        .and_then(|_| proc_.stdin.flush())
        .is_err()
    {
        let mut fresh = spawn(ctx)?;
        fresh.stdin.write_all(&msg)?;
        fresh.stdin.flush()?;
        *slot = Some(fresh);
    }
    Ok(())
}

pub(super) fn deliver(ctx: &Ctx, text: &str) -> Result<()> {
    send_input(
        ctx,
        &ChatIn::Teacher {
            text: text.to_string(),
            time: crate::chat::now_hhmm(),
        },
    )
}

pub(super) fn deliver_file(ctx: &Ctx, name: &str, data: &[u8]) -> Result<()> {
    let path = vimora_core::fsutil::save_chat_file(&crate::layout::files_dir(), name, data)?;
    send_input(
        ctx,
        &ChatIn::File {
            name: name.to_string(),
            path,
            time: crate::chat::now_hhmm(),
        },
    )
}

pub(super) fn end(ctx: &Ctx) {
    if let Some(mut c) = ctx.chat.lock().unwrap().take() {
        if let Ok(f) = frame(&ChatIn::End) {
            let _ = c.stdin.write_all(&f).and_then(|_| c.stdin.flush());
        }
        drop(c.stdin);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let _ = c.child.kill();
            let _ = c.child.wait();
        });
    }
}

/// Register the saved shortcut and accept changes from the student's settings window.
pub(super) fn start(ctx: Ctx) {
    std::thread::spawn(move || {
        let show = || {
            let allowed = super::chat_allowed(&ctx) && ctx.state.lock().unwrap().connected;
            if allowed {
                if let Err(e) = send_input(&ctx, &ChatIn::Show) {
                    warn!("chat hotkey: {e}");
                }
            }
        };
        hotkey_loop(show);
    });
}

fn replace_registration<R>(
    slot: &mut Option<R>,
    active: &mut Option<crate::config::ChatHotkey>,
    requested: crate::config::ChatHotkey,
    register: impl FnOnce() -> Result<R>,
    persist: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if *active == Some(requested) {
        return persist();
    }
    let candidate = register()?;
    persist()?;
    *slot = Some(candidate);
    *active = Some(requested);
    Ok(())
}

fn hotkey_loop(show: impl Fn()) {
    use crate::config::{self, ChatHotkeyStatus};
    let initial = config::chat_hotkey();
    let mut status = ChatHotkeyStatus {
        active: None,
        error: None,
        request: None,
        updated_ms: 0,
    };
    let mut registered = match hotkey::Registered::new(initial, 1) {
        Ok(r) => {
            status.active = Some(initial);
            Some(r)
        }
        Err(e) => {
            status.error = Some(format!("{e:#}"));
            None
        }
    };
    let mut id = 1;
    loop {
        if let Some(request) =
            config::pending_chat_hotkey().filter(|r| status.request.as_ref() != Some(&r.id))
        {
            status.request = Some(request.id);
            let result = (|| -> Result<()> {
                anyhow::ensure!(
                    request.hotkey.valid(),
                    "{}",
                    crate::layout::text("Invalid shortcut", "Недопустимое сочетание клавиш")
                );
                let changed = status.active != Some(request.hotkey);
                let next_id = if id == 1 { 2 } else { 1 };
                // The old registration stays alive until both registration and persistence succeed.
                replace_registration(
                    &mut registered,
                    &mut status.active,
                    request.hotkey,
                    || hotkey::Registered::new(request.hotkey, next_id),
                    || config::save_chat_hotkey(request.hotkey),
                )?;
                if changed {
                    id = next_id;
                }
                Ok(())
            })();
            status.error = result.err().map(|e| format!("{e:#}"));
        }
        if status.updated_ms == 0
            || config::hotkey_now_ms().saturating_sub(status.updated_ms) >= 500
        {
            if let Err(e) = config::publish_chat_hotkey_status(&mut status) {
                warn!("chat hotkey status: {e}");
            }
        }
        if let Some(registration) = &registered {
            match registration.triggered() {
                Ok(true) => show(),
                Ok(false) => {}
                Err(e) => {
                    status.active = None;
                    status.error = Some(format!("{e:#}"));
                    status.updated_ms = 0;
                    registered = None;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(windows)]
mod hotkey {
    use crate::config::ChatHotkey;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY};

    pub struct Registered {
        id: i32,
    }

    impl Registered {
        pub fn new(hotkey: ChatHotkey, id: i32) -> anyhow::Result<Self> {
            let mut modifiers = MOD_NOREPEAT;
            if hotkey.ctrl {
                modifiers |= MOD_CONTROL;
            }
            if hotkey.alt {
                modifiers |= MOD_ALT;
            }
            if hotkey.shift {
                modifiers |= MOD_SHIFT;
            }
            if unsafe { RegisterHotKey(std::ptr::null_mut(), id, modifiers, hotkey.key as u32) }
                == 0
            {
                anyhow::bail!(
                    "{} {}: {}",
                    hotkey.label(),
                    crate::layout::text(
                        "is unavailable (another program may be using it)",
                        "недоступно (возможно, используется другой программой)"
                    ),
                    std::io::Error::last_os_error()
                );
            }
            Ok(Self { id })
        }

        pub fn triggered(&self) -> anyhow::Result<bool> {
            let mut hit = false;
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(
                    &mut msg,
                    std::ptr::null_mut(),
                    WM_HOTKEY,
                    WM_HOTKEY,
                    PM_REMOVE,
                ) != 0
                {
                    hit |= msg.wParam == self.id as usize;
                }
            }
            Ok(hit)
        }
    }

    impl Drop for Registered {
        fn drop(&mut self) {
            unsafe {
                UnregisterHotKey(std::ptr::null_mut(), self.id);
            }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod hotkey {
    use crate::config::ChatHotkey;
    use anyhow::Context;
    use x11rb::connection::Connection;
    use x11rb::protocol::{
        xproto::{ConnectionExt, GrabMode, ModMask},
        Event,
    };
    use x11rb::rust_connection::RustConnection;

    // Each candidate owns its connection: a partial grab failure automatically releases all
    // candidate grabs, without disturbing the still-live previous connection.
    pub struct Registered {
        connection: RustConnection,
    }

    impl Registered {
        pub fn new(hotkey: ChatHotkey, _id: i32) -> anyhow::Result<Self> {
            let result = (|| -> anyhow::Result<Self> {
                let (c, screen) = x11rb::connect(None)?;
                let setup = c.setup();
                let mapping = c
                    .get_keyboard_mapping(
                        setup.min_keycode,
                        setup.max_keycode - setup.min_keycode + 1,
                    )?
                    .reply()?;
                let keysym = if (0x70..=0x7b).contains(&hotkey.key) {
                    0xffbe + u32::from(hotkey.key - 0x70)
                } else {
                    u32::from(hotkey.key.to_ascii_lowercase())
                };
                let key = mapping
                    .keysyms
                    .chunks(mapping.keysyms_per_keycode as usize)
                    .position(|syms| syms.contains(&keysym))
                    .context("Key not present in the keyboard layout")?
                    as u8
                    + setup.min_keycode;
                let root = setup.roots[screen].root;
                let mut modifiers = ModMask::default();
                if hotkey.ctrl {
                    modifiers |= ModMask::CONTROL;
                }
                if hotkey.alt {
                    modifiers |= ModMask::M1;
                }
                if hotkey.shift {
                    modifiers |= ModMask::SHIFT;
                }
                for extra in [
                    ModMask::default(),
                    ModMask::LOCK,
                    ModMask::M2,
                    ModMask::LOCK | ModMask::M2,
                ] {
                    c.grab_key(
                        false,
                        root,
                        modifiers | extra,
                        key,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                    )?
                    .check()?;
                }
                c.flush()?;
                Ok(Self { connection: c })
            })();
            result.with_context(|| {
                format!(
                    "{} {}",
                    hotkey.label(),
                    crate::layout::text(
                        "could not be registered (conflict or no X11 display)",
                        "не удалось зарегистрировать (конфликт или нет дисплея X11)"
                    )
                )
            })
        }

        pub fn triggered(&self) -> anyhow::Result<bool> {
            let mut hit = false;
            while let Some(event) = self.connection.poll_for_event()? {
                hit |= matches!(event, Event::KeyPress(_));
            }
            Ok(hit)
        }
    }
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
mod hotkey {
    pub struct Registered;
    impl Registered {
        pub fn new(_: crate::config::ChatHotkey, _: i32) -> anyhow::Result<Self> {
            anyhow::bail!(
                "{}",
                crate::layout::text(
                    "Global chat shortcuts are not supported on this platform",
                    "Глобальные сочетания чата не поддерживаются на этой платформе"
                )
            )
        }
        pub fn triggered(&self) -> anyhow::Result<bool> {
            Ok(false)
        }
    }
}

#[cfg(test)]
mod hotkey_tests {
    use super::replace_registration;
    use crate::config::ChatHotkey;

    #[test]
    fn hotkey_conflict_preserves_previous_registration_and_setting() {
        let previous = ChatHotkey::default();
        let requested = ChatHotkey {
            key: b'J',
            ..previous
        };
        let mut slot = Some(1);
        let mut active = Some(previous);
        let result = replace_registration(
            &mut slot,
            &mut active,
            requested,
            || anyhow::bail!("conflict"),
            || panic!("must not persist a conflict"),
        );
        assert!(result.is_err());
        assert_eq!(slot, Some(1));
        assert_eq!(active, Some(previous));
    }

    #[test]
    fn hotkey_save_failure_preserves_previous_registration_and_setting() {
        let previous = ChatHotkey::default();
        let requested = ChatHotkey {
            key: b'J',
            ..previous
        };
        let mut slot = Some(1);
        let mut active = Some(previous);
        let result = replace_registration(
            &mut slot,
            &mut active,
            requested,
            || Ok(2),
            || anyhow::bail!("disk full"),
        );
        assert!(result.is_err());
        assert_eq!(slot, Some(1));
        assert_eq!(active, Some(previous));
    }

    #[test]
    fn hotkey_success_replaces_registration_and_actual_label() {
        let requested = ChatHotkey {
            key: b'J',
            ..ChatHotkey::default()
        };
        let mut slot = Some(1);
        let mut active = Some(ChatHotkey::default());
        replace_registration(&mut slot, &mut active, requested, || Ok(2), || Ok(())).unwrap();
        assert_eq!(slot, Some(2));
        assert_eq!(active.unwrap().label(), "Ctrl+Alt+J");
    }

    #[test]
    fn hotkey_unchanged_does_not_register_twice() {
        let requested = ChatHotkey::default();
        let mut slot = Some(1);
        let mut active = Some(requested);
        replace_registration(
            &mut slot,
            &mut active,
            requested,
            || panic!("already registered"),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(slot, Some(1));
    }
}
