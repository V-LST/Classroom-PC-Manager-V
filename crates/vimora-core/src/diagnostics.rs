//! Bounded local diagnostics. No protocol or application data is collected here.
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const ARCHIVES: usize = 3;

struct FileLog {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    max: u64,
    archives: usize,
}

impl FileLog {
    fn open(path: PathBuf, max: u64, archives: usize) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = Self::append(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path,
            file: Some(file),
            size,
            max,
            archives,
        })
    }

    fn append(path: &Path) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Readers are allowed, but concurrent processes must use separate log slots.
            options.share_mode(1); // FILE_SHARE_READ
        }
        options.open(path)
    }

    fn archive(&self, index: usize) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(format!(".{index}"));
        name.into()
    }

    fn rotate(&mut self) -> io::Result<()> {
        // Close before renaming: Windows must not retain an active file handle.
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        let result = (|| {
            for index in (1..=self.archives).rev() {
                let from = if index == 1 {
                    self.path.clone()
                } else {
                    self.archive(index - 1)
                };
                let to = self.archive(index);
                match std::fs::remove_file(&to) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
                match std::fs::rename(from, to) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        })();
        // Always try to recover the active file, even if rotation failed.
        let file = Self::append(&self.path)?;
        self.size = file.metadata()?.len();
        self.file = Some(file);
        result
    }

    fn write_all_bounded(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            if self.size >= self.max {
                self.rotate()?;
            }
            let count = bytes.len().min((self.max - self.size) as usize);
            self.file
                .as_mut()
                .ok_or_else(|| io::Error::other("log unavailable"))?
                .write_all(&bytes[..count])?;
            self.size += count as u64;
            bytes = &bytes[count..];
        }
        Ok(())
    }
}

/// Cloneable tracing writer; failed disk diagnostics must never stop the application.
#[derive(Clone)]
pub struct Writer {
    file: Option<Arc<Mutex<FileLog>>>,
    stderr: bool,
}

impl Writer {
    pub fn new(path: Option<PathBuf>, stderr: bool) -> Self {
        let file = path.and_then(|path| {
            let mut last_error = None;
            // Fixed slots bound total storage even when several windows share a role.
            for slot in 0..8 {
                let candidate = if slot == 0 {
                    path.clone()
                } else {
                    let mut name = path.as_os_str().to_owned();
                    name.push(format!("-slot{slot}"));
                    PathBuf::from(name)
                };
                match FileLog::open(candidate, MAX_BYTES, ARCHIVES) {
                    Ok(file) => return Some(Arc::new(Mutex::new(file))),
                    Err(error) => {
                        last_error = Some(error.kind());
                        // Only a sharing violation warrants another process slot.
                        if !cfg!(windows) || error.raw_os_error() != Some(32) {
                            break;
                        }
                    }
                }
            }
            eprintln!("Diagnostic file unavailable: {last_error:?}");
            None
        });
        Self {
            stderr: stderr || file.is_none(),
            file,
        }
    }
}

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut failed = false;
        if let Some(file) = &self.file {
            failed = match file.lock() {
                Ok(mut log) => log.write_all_bounded(bytes).is_err(),
                Err(_) => true,
            };
        }
        if self.stderr || failed {
            let _ = io::stderr().write_all(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(file) = &self.file {
            if let Ok(mut log) = file.lock() {
                if let Some(file) = log.file.as_mut() {
                    let _ = file.flush();
                }
            }
        }
        if self.stderr {
            let _ = io::stderr().flush();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory() -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("classroom-logs-{}-{nonce}", std::process::id()))
    }

    #[test]
    fn rotates_during_writes_and_bounds_every_file() {
        let dir = directory();
        let path = dir.join("test.log");
        let mut log = FileLog::open(path.clone(), 16, 3).unwrap();
        log.write_all_bounded(&[b'x'; 100]).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 4);
        for index in 1..=3 {
            assert_eq!(std::fs::metadata(log.archive(index)).unwrap().len(), 16);
        }
        assert!(!log.archive(4).exists());
        drop(log);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn existing_full_log_rotates_and_preserves_latest_text() {
        let dir = directory();
        let path = dir.join("test.log");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, b"old contents").unwrap();
        let mut log = FileLog::open(path.clone(), 8, 3).unwrap();
        log.write_all_bounded(b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read(log.archive(1)).unwrap(), b"old contents");
        drop(log);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn concurrent_writers_use_separate_bounded_slots() {
        let dir = directory();
        let path = dir.join("test.log");
        let mut first = Writer::new(Some(path.clone()), false);
        let mut second = Writer::new(Some(path.clone()), false);
        first.write_all(b"first process").unwrap();
        second.write_all(b"second process").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"first process");
        assert_eq!(
            std::fs::read(dir.join("test.log-slot1")).unwrap(),
            b"second process"
        );
        drop((first, second));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unavailable_destination_does_not_break_writer() {
        let dir = directory();
        std::fs::create_dir_all(&dir).unwrap();
        let mut writer = Writer::new(Some(dir.clone()), false);
        assert!(writer.file.is_none());
        writer.write_all(b"diagnostic fallback test\n").unwrap();
        writer.flush().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
