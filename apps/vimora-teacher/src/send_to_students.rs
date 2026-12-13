//! Explorer requests contain paths only. File contents are read after GUI confirmation.
use std::path::PathBuf;
use std::sync::Mutex;

static REQUESTS: Mutex<std::collections::VecDeque<PathBuf>> =
    Mutex::new(std::collections::VecDeque::new());

fn enqueue(path: PathBuf) -> anyhow::Result<()> {
    anyhow::ensure!(path.is_absolute(), "An absolute file path is required");
    let mut requests = REQUESTS.lock().unwrap();
    anyhow::ensure!(requests.len() < 8, "Too many pending file requests");
    requests.push_back(path);
    Ok(())
}

pub fn take() -> Option<PathBuf> {
    REQUESTS.lock().unwrap().pop_front()
}

/// Only this exact action consumes arguments. `--` protects option-like file names.
pub fn argument() -> anyhow::Result<Option<PathBuf>> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("send-to-students")) {
        return Ok(None);
    }
    anyhow::ensure!(
        args.next().as_deref() == Some(std::ffi::OsStr::new("--")),
        "Expected -- before file path"
    );
    let path = PathBuf::from(
        args.next()
            .ok_or_else(|| anyhow::anyhow!("Missing file path"))?,
    );
    anyhow::ensure!(
        args.next().is_none() && path.is_absolute(),
        "Expected one absolute file path"
    );
    Ok(Some(path))
}

pub fn start(ctx: eframe::egui::Context, initial: Option<PathBuf>) {
    if let Some(path) = initial {
        if let Err(e) = enqueue(path) {
            tracing::warn!("Explorer request rejected: {e}");
        }
    }
    #[cfg(windows)]
    imp::start(ctx);
    #[cfg(not(windows))]
    let _ = ctx;
}

pub fn forward(path: &std::path::Path, wait: std::time::Duration) -> anyhow::Result<()> {
    #[cfg(windows)]
    return imp::forward(path, wait);
    #[cfg(not(windows))]
    {
        let _ = (path, wait);
        anyhow::bail!("Explorer file action is only supported on Windows")
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use anyhow::{Context, Result};
    use std::time::{Duration, Instant};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const MAX_PATH_FRAME: usize = 64 * 1024;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn identity() -> Result<(String, String)> {
        unsafe {
            let mut token = std::ptr::null_mut();
            anyhow::ensure!(
                OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0,
                "Cannot identify Windows account"
            );
            let result = (|| -> Result<String> {
                let mut size = 0;
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size);
                anyhow::ensure!(size > 0, "Cannot inspect Windows account");
                let mut buf = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
                anyhow::ensure!(
                    GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size, &mut size)
                        != 0,
                    "Cannot inspect Windows account"
                );
                let user = &*buf.as_ptr().cast::<TOKEN_USER>();
                let mut text = std::ptr::null_mut();
                anyhow::ensure!(
                    ConvertSidToStringSidW(user.User.Sid, &mut text) != 0,
                    "Cannot identify Windows SID"
                );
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
            anyhow::ensure!(
                ProcessIdToSessionId(std::process::id(), &mut session) != 0,
                "Cannot identify Windows session"
            );
            let scope = if std::env::var_os("VIMORA_DEMO").is_some() {
                "-demo"
            } else {
                ""
            };
            Ok((
                format!(r"\\.\pipe\vimora-teacher-files-{sid}-{session}{scope}"),
                format!("D:P(A;;GA;;;SY)(A;;GA;;;{sid})"),
            ))
        }
    }

    fn create(name: &str, sddl: &str) -> Result<NamedPipeServer> {
        unsafe {
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            anyhow::ensure!(
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    wide(sddl).as_ptr(),
                    SDDL_REVISION_1,
                    &mut sd,
                    std::ptr::null_mut()
                ) != 0,
                "Cannot restrict local file requests"
            );
            let mut attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let result = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    name,
                    (&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
                );
            LocalFree(sd);
            Ok(result?)
        }
    }

    pub(super) fn start(ctx: eframe::egui::Context) {
        std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                rt.block_on(async move {
                    let (name, sddl) = identity()?;
                    let mut pipe = create(&name, &sddl)?;
                    loop {
                        pipe.connect().await?;
                        let result = tokio::time::timeout(Duration::from_secs(3), async {
                            let path = pipe_read_request(&mut pipe).await?;
                            enqueue(path)?;
                            crate::single::show_window(&ctx);
                            Ok::<(), anyhow::Error>(())
                        })
                        .await;
                        let accepted = matches!(result, Ok(Ok(())));
                        // Acknowledgement never includes paths or file contents.
                        let _ = tokio::time::timeout(Duration::from_secs(1), async {
                            pipe.write_u8(u8::from(accepted)).await?;
                            // DisconnectNamedPipe discards unread bytes; wait until the
                            // caller has consumed our acknowledgement before disconnecting.
                            pipe.read_u8().await
                        })
                        .await;
                        pipe.disconnect()?;
                    }
                    #[allow(unreachable_code)]
                    Ok::<(), anyhow::Error>(())
                })
            })();
            if let Err(e) = result {
                tracing::warn!("Explorer request listener unavailable: {e}");
            }
        });
    }

    async fn pipe_read_request(pipe: &mut NamedPipeServer) -> Result<PathBuf> {
        let size = pipe.read_u32().await? as usize;
        anyhow::ensure!(
            size > 0 && size <= MAX_PATH_FRAME,
            "Invalid local file request size"
        );
        let mut bytes = vec![0; size];
        pipe.read_exact(&mut bytes).await?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    #[cfg(test)]
    mod pipe_tests {
        use super::*;

        #[tokio::test]
        async fn unicode_path_roundtrips_over_restricted_local_pipe() {
            let (name, sddl) = identity().unwrap();
            let name = format!(
                "{name}-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            let mut server = create(&name, &sddl).unwrap();
            let path = PathBuf::from(r"C:\Test Files\-Задание 1.txt");
            let expected = path.clone();
            let task = tokio::spawn(async move {
                server.connect().await.unwrap();
                let received = pipe_read_request(&mut server).await.unwrap();
                assert_eq!(received, expected);
                server.write_u8(1).await.unwrap();
                assert_eq!(server.read_u8().await.unwrap(), 1);
            });
            let mut caller = ClientOptions::new().open(&name).unwrap();
            let body = serde_json::to_vec(&path).unwrap();
            caller.write_u32(body.len() as u32).await.unwrap();
            caller.write_all(&body).await.unwrap();
            assert_eq!(caller.read_u8().await.unwrap(), 1);
            caller.write_u8(1).await.unwrap();
            task.await.unwrap();
        }

        #[tokio::test]
        async fn oversized_path_request_is_rejected_before_payload_allocation() {
            let (name, sddl) = identity().unwrap();
            let name = format!("{name}-limit-test-{}", std::process::id());
            let mut server = create(&name, &sddl).unwrap();
            let task = tokio::spawn(async move {
                server.connect().await.unwrap();
                assert!(pipe_read_request(&mut server).await.is_err());
            });
            let mut caller = ClientOptions::new().open(&name).unwrap();
            caller.write_u32(MAX_PATH_FRAME as u32 + 1).await.unwrap();
            task.await.unwrap();
        }
    }

    pub(super) fn forward(path: &std::path::Path, wait: Duration) -> Result<()> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(async {
            let (name, _) = identity()?;
            let end = Instant::now() + wait;
            let mut pipe = loop {
                match ClientOptions::new().open(&name) {
                    Ok(pipe) => break pipe,
                    Err(_) if Instant::now() < end => {
                        tokio::time::sleep(Duration::from_millis(50)).await
                    }
                    Err(e) => return Err(e).context("Teacher file request listener unavailable"),
                }
            };
            let bytes = serde_json::to_vec(path)?;
            anyhow::ensure!(bytes.len() <= MAX_PATH_FRAME, "File path is too long");
            tokio::time::timeout(Duration::from_secs(4), async {
                pipe.write_u32(bytes.len() as u32).await?;
                pipe.write_all(&bytes).await?;
                let accepted = pipe.read_u8().await?;
                pipe.write_u8(1).await?;
                anyhow::ensure!(accepted == 1, "Teacher rejected the file request");
                Ok::<(), anyhow::Error>(())
            })
            .await??;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn relative_paths_are_rejected_without_reading_files() {
        assert!(super::enqueue("-not-a-path".into()).is_err());
    }
}
