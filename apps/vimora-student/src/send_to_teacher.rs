//! Explorer's file action uses the running student's authenticated connection, never a second
//! connection or a new pairing. The local pipe is restricted to this user and Windows session.

use anyhow::{Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use tokio::sync::mpsc;
use vimora_core::StudentMsg;
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const MENU_KEY: &str = r"HKLM\SOFTWARE\Classes\*\shell\VimoraSendToTeacher";
const MAX_LOCAL_FRAME: usize = 64 * 1024;
const WAIT: Duration = Duration::from_secs(30);
type Uplink = Arc<Mutex<Option<mpsc::Sender<StudentMsg>>>>;
type Allowed = dyn Fn() -> bool + Send + Sync;

#[derive(Debug, Serialize, Deserialize)]
struct Reply {
    ok: bool,
    message: String,
}

fn shell_command(exe: &str) -> String {
    // Both the executable and the selected file are quoted; no command interpreter is involved.
    format!("\"{exe}\" send-to-teacher -- \"%1\"")
}

/// Called by student setup (also when an update moves the installation).
pub fn register(exe: &str) -> Result<()> {
    let command = format!(r"{MENU_KEY}\command");
    for (key, name, value) in [
        (
            MENU_KEY,
            "MUIVerb",
            crate::layout::text("Send to teacher", "Отправить учителю").to_string(),
        ),
        (MENU_KEY, "Icon", format!("\"{exe}\",0")),
        (MENU_KEY, "MultiSelectModel", "Single".to_string()),
        (command.as_str(), "", shell_command(exe)),
    ] {
        let mut args = vec!["add", key];
        if name.is_empty() {
            args.push("/ve");
        } else {
            args.extend(["/v", name]);
        }
        args.extend(["/t", "REG_SZ", "/d", &value, "/f", "/reg:64"]);
        crate::sh::run_ok("reg", &args).context(crate::layout::text(
            "Could not register the Explorer action. Run repair-explorer from an elevated terminal.",
            "Не удалось добавить пункт Проводника. Запустите repair-explorer в терминале от администратора.",
        ))?;
    }
    check_registration(exe)?;
    notify_explorer();
    Ok(())
}

/// Read back the native registry view, including the exact executable and quoted arguments.
/// A stale entry from a previous installation must not be reported as healthy.
pub fn check_registration(exe: &str) -> Result<()> {
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY,
    };
    let key = wide(r"SOFTWARE\Classes\*\shell\VimoraSendToTeacher\command");
    let mut bytes = 0;
    let flags = RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY;
    unsafe {
        let status = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            std::ptr::null(),
            flags,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut bytes,
        );
        anyhow::ensure!(
            status == 0,
            "{}: {}",
            crate::layout::text(
                "Explorer action is missing or inaccessible",
                "Пункт Проводника отсутствует или недоступен"
            ),
            std::io::Error::from_raw_os_error(status as i32)
        );
        anyhow::ensure!(
            bytes > 0 && bytes <= 64 * 1024 && bytes % 2 == 0,
            "Invalid Explorer command size"
        );
        let mut value = vec![0u16; bytes as usize / 2];
        let status = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            std::ptr::null(),
            flags,
            std::ptr::null_mut(),
            value.as_mut_ptr().cast(),
            &mut bytes,
        );
        anyhow::ensure!(status == 0, "Could not read Explorer command: {status}");
        let actual = String::from_utf16(&value[..bytes as usize / 2])?;
        anyhow::ensure!(actual.trim_end_matches('\0') == shell_command(exe), "{}", crate::layout::text(
            "Explorer action points to another installation; run repair-explorer as administrator",
            "Пункт Проводника указывает на другую установку; запустите repair-explorer от администратора"
        ));
    }
    Ok(())
}

fn notify_explorer() {
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
}

/// Explicit repair does not install a service or change pairing/lock policy.
pub fn repair(check_only: bool) -> Result<()> {
    let exe = std::env::current_exe()?.to_string_lossy().into_owned();
    if check_only {
        check_registration(&exe)?;
    } else {
        anyhow::ensure!(
            unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() } != 0,
            "{}",
            crate::layout::text(
                "Run the terminal as administrator",
                "Запустите терминал от имени администратора"
            )
        );
        register(&exe)?;
    }
    println!("{}", crate::layout::text(
        "Explorer action verified. Windows 11: right-click a file > Show more options > Send to teacher.",
        "Пункт Проводника проверен. Windows 11: ПКМ по файлу > Показать дополнительные параметры > Отправить учителю."
    ));
    Ok(())
}

pub fn unregister() {
    let _ = crate::sh::run("reg", &["delete", MENU_KEY, "/f", "/reg:64"]);
    notify_explorer();
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// A SID (not a user-supplied username) identifies the account; sessions remain separate.
fn pipe_identity() -> Result<(String, String)> {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let result = (|| -> Result<String> {
            let mut size = 0;
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size);
            anyhow::ensure!(
                size > 0,
                "{}",
                crate::layout::text(
                    "Could not identify the Windows account",
                    "Не удалось определить пользователя Windows"
                )
            );
            // TOKEN_USER contains pointers: the buffer must be aligned, not a Vec<u8>.
            let mut buf = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
            if GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size, &mut size) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut text = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
            Ok(sid)
        })();
        CloseHandle(token);
        let sid = result?;
        let mut session = 0;
        if ProcessIdToSessionId(std::process::id(), &mut session) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok((
            format!(r"\\.\pipe\vimora-student-send-{sid}-{session}"),
            format!("D:P(A;;GA;;;SY)(A;;GA;;;{sid})"),
        ))
    }
}

fn create_pipe(name: &str, sddl: &str) -> Result<NamedPipeServer> {
    unsafe {
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(sddl).as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let result = ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                name,
                (&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
            );
        LocalFree(descriptor);
        Ok(result?)
    }
}

async fn write_local<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, value: &T) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    anyhow::ensure!(
        body.len() <= MAX_LOCAL_FRAME,
        crate::layout::text("Request is too large", "Запрос слишком большой")
    );
    w.write_u32(body.len() as u32).await?;
    w.write_all(&body).await?;
    w.flush().await?;
    Ok(())
}

async fn read_local<R: AsyncRead + Unpin, T: DeserializeOwned>(r: &mut R) -> Result<T> {
    let size = r.read_u32().await? as usize;
    anyhow::ensure!(
        size <= MAX_LOCAL_FRAME,
        crate::layout::text("Request is too large", "Запрос слишком большой")
    );
    let mut body = vec![0; size];
    r.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

async fn send_file(path: PathBuf, uplink: &Uplink, allowed: &Allowed) -> Result<String> {
    anyhow::ensure!(
        allowed(),
        "{}",
        crate::layout::text(
            "Sending is unavailable while locked or disconnected",
            "Отправка недоступна при блокировке или без подключения"
        )
    );
    // Take the current sender once. A disconnect never redirects this file to a later session.
    let tx = uplink.lock().unwrap().clone().context(crate::layout::text(
        "No teacher connection. Wait for a connection and try again.",
        "Нет связи с учителем. Дождитесь подключения и повторите попытку.",
    ))?;
    anyhow::ensure!(
        path.is_absolute(),
        "{}",
        crate::layout::text(
            "The file path must be absolute",
            "Требуется полный путь к файлу"
        )
    );
    let (name, data) =
        tokio::task::spawn_blocking(move || vimora_core::fsutil::read_chat_file(&path)).await??;
    anyhow::ensure!(
        allowed(),
        "{}",
        crate::layout::text(
            "Sending is unavailable while locked or disconnected",
            "Отправка недоступна при блокировке или без подключения"
        )
    );
    tokio::time::timeout(
        Duration::from_secs(5),
        tx.send(StudentMsg::ChatFile { name, data }),
    )
    .await
    .context(crate::layout::text(
        "The send queue is busy. Try again.",
        "Очередь отправки занята. Повторите попытку.",
    ))?
    .context(crate::layout::text(
        "Teacher disconnected. Try again.",
        "Связь с учителем прервана. Повторите попытку.",
    ))?;
    Ok(crate::layout::text(
        "File queued for sending to the teacher.",
        "Файл добавлен в очередь отправки учителю.",
    )
    .into())
}

/// Lifetime of the existing student process; it neither opens a network connection nor pairs.
pub async fn serve(uplink: Uplink, allowed: Arc<Allowed>) {
    let (name, sddl) = match pipe_identity() {
        Ok(identity) => identity,
        Err(e) => {
            tracing::warn!("file menu: {e:#}");
            return;
        }
    };
    loop {
        let mut pipe = match create_pipe(&name, &sddl) {
            Ok(pipe) => pipe,
            Err(e) => {
                tracing::warn!("file menu: {e:#}");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        if let Err(e) = pipe.connect().await {
            tracing::warn!("file menu: {e}");
            continue;
        }
        let _ = tokio::time::timeout(WAIT, async {
            let result = match read_local::<_, PathBuf>(&mut pipe).await {
                Ok(path) => send_file(path, &uplink, allowed.as_ref()).await,
                Err(e) => Err(e),
            };
            let reply = match result {
                Ok(message) => Reply { ok: true, message },
                Err(e) => Reply {
                    ok: false,
                    message: format!("{e:#}"),
                },
            };
            write_local(&mut pipe, &reply).await?;
            // Keep the pipe open until Explorer consumed the reply, without a blocking Windows
            // FlushFileBuffers call on the runtime thread.
            pipe.read_u8().await?;
            Ok::<_, anyhow::Error>(())
        })
        .await;
    }
}

async fn request(path: &Path) -> Result<Reply> {
    let (name, _) = pipe_identity()?;
    let start = std::time::Instant::now();
    let mut pipe = loop {
        match ClientOptions::new().open(&name) {
            Ok(pipe) => break pipe,
            Err(e) if e.raw_os_error() == Some(231) && start.elapsed() < Duration::from_secs(2) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(_) => anyhow::bail!(
                "{}",
                crate::layout::text(
                    "The student program is not running or is busy. Try again.",
                    "Программа ученика не запущена или занята. Повторите попытку."
                )
            ),
        }
    };
    write_local(&mut pipe, &path).await?;
    let reply = read_local(&mut pipe).await?;
    pipe.write_u8(1).await?;
    Ok(reply)
}

/// Short-lived Explorer command: never enters single-instance takeover or starts another student.
pub fn run(path: PathBuf) -> Result<()> {
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            tokio::time::timeout(WAIT, request(&path))
                .await
                .context(crate::layout::text(
                    "File sending timed out. Try again.",
                    "Время ожидания отправки истекло. Повторите попытку.",
                ))?
        });
    let (ok, message) = match result {
        Ok(reply) => (reply.ok, reply.message),
        Err(e) => (
            false,
            format!(
                "{}\n{e:#}",
                crate::layout::text("Could not send the file.", "Не удалось отправить файл.")
            ),
        ),
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK,
    };
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(&message).as_ptr(),
            wide(&format!(
                "{} — {}",
                vimora_ui::PRODUCT_NAME,
                crate::layout::text("Send to teacher", "Отправить учителю")
            ))
            .as_ptr(),
            MB_OK | if ok { MB_ICONINFORMATION } else { MB_ICONERROR },
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_command_quotes_paths_and_ends_option_parsing() {
        assert_eq!(
            shell_command(r"C:\Program Files (x86)\Vimora\vimora-student.exe"),
            r#""C:\Program Files (x86)\Vimora\vimora-student.exe" send-to-teacher -- "%1""#
        );
    }

    #[tokio::test]
    async fn local_frame_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let path = PathBuf::from(r"C:\Topshiriqlar\O'zbekcha hujjat.txt");
        write_local(&mut a, &path).await.unwrap();
        assert_eq!(read_local::<_, PathBuf>(&mut b).await.unwrap(), path);
    }

    #[tokio::test]
    async fn oversized_local_frame_is_rejected_before_allocation() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_u32(MAX_LOCAL_FRAME as u32 + 1).await.unwrap();
        assert!(read_local::<_, PathBuf>(&mut b).await.is_err());
    }

    #[tokio::test]
    async fn disconnected_student_does_not_read_or_queue_file() {
        let uplink = Arc::new(Mutex::new(None));
        let error = send_file(PathBuf::from(r"C:\missing.txt"), &uplink, &|| true)
            .await
            .unwrap_err();
        assert!(error.to_string().contains(crate::layout::text(
            "No teacher connection",
            "Нет связи с учителем"
        )));
    }

    #[tokio::test]
    async fn locked_student_cannot_read_or_queue_a_file() {
        let (tx, mut rx) = mpsc::channel(1);
        let uplink = Arc::new(Mutex::new(Some(tx)));
        let error = send_file(PathBuf::from(r"C:\missing.txt"), &uplink, &|| false)
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains(crate::layout::text("unavailable", "недоступна")));
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn sends_only_to_the_existing_uplink() {
        let dir = std::env::temp_dir().join(format!("vimora-send-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.txt");
        std::fs::write(&path, b"homework").unwrap();
        let (tx, mut rx) = mpsc::channel(1);
        let uplink = Arc::new(Mutex::new(Some(tx)));
        send_file(path, &uplink, &|| true).await.unwrap();
        match rx.recv().await.unwrap() {
            StudentMsg::ChatFile { name, data } => {
                assert_eq!(name, "test.txt");
                assert_eq!(data, b"homework");
            }
            _ => panic!("unexpected message"),
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
