//! Saving settings so that a crash, a power cut or a full disk can never cost them.
//!
//! A plain `fs::write` empties the file first: if the program dies in the middle, the file is
//! half-written, and a loader that "falls back to defaults" then throws everything away (and the
//! next save makes it permanent). Here the new content goes to a temporary file, is flushed to
//! disk and renamed over the old one (one step: the file is always either the old or the new
//! version); the previous version is kept as `<name>.bak`, and a file that cannot be read is
//! never silently replaced — the backup is tried, and the broken one is kept as `.corrupt`.

use serde::de::DeserializeOwned;
use std::io::Write;
use std::path::{Path, PathBuf};

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Writes `data` to `path` atomically, keeping the previous content as `<path>.bak`.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = sibling(path, &format!(".{}.tmp", std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    // Keep the last good version (a copy: the file itself stays in place until the rename).
    if path.exists() {
        let _ = std::fs::copy(path, sibling(path, ".bak"));
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Reads and parses a JSON file. A missing file is `None`; one that exists but cannot be parsed
/// is set aside as `<path>.corrupt` and the backup is used instead (`None` if that fails too).
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let main = std::fs::read_to_string(path).ok();
    if let Some(v) = main.as_deref().and_then(|s| serde_json::from_str(s).ok()) {
        return Some(v);
    }
    if main.is_some() {
        // Evidence for a person to look at; never overwritten silently.
        let _ = std::fs::rename(path, sibling(path, ".corrupt"));
    }
    let bak = std::fs::read_to_string(sibling(path, ".bak")).ok()?;
    serde_json::from_str(&bak).ok()
}

/// Maximum chat attachment size. Keep below the network frame limit in both directions.
pub const CHAT_FILE_MAX: u64 = 20 * 1024 * 1024;

/// Chat attachments are plain names, never paths or Windows device/stream names.
pub fn valid_chat_filename(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 240
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

/// Reads a regular attachment with a bounded allocation, also if the file grows while read.
pub fn read_chat_file(path: &Path) -> anyhow::Result<(String, Vec<u8>)> {
    use std::io::Read;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| valid_chat_filename(n))
        .ok_or_else(|| anyhow::anyhow!("Invalid file name"))?
        .to_string();
    let f = std::fs::File::open(path)?;
    anyhow::ensure!(f.metadata()?.is_file(), "Select a regular file");
    anyhow::ensure!(f.metadata()?.len() <= CHAT_FILE_MAX, "File exceeds 20 MiB");
    let mut data = Vec::new();
    f.take(CHAT_FILE_MAX + 1).read_to_end(&mut data)?;
    anyhow::ensure!(data.len() as u64 <= CHAT_FILE_MAX, "File exceeds 20 MiB");
    Ok((name, data))
}

/// Saves a received attachment without replacing existing files (including symlinks).
/// The caller supplies the trusted destination directory, never the remote peer.
pub fn save_chat_file(dir: &Path, name: &str, data: &[u8]) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(valid_chat_filename(name), "Invalid file name");
    anyhow::ensure!(data.len() as u64 <= CHAT_FILE_MAX, "File exceeds 20 MiB");
    std::fs::create_dir_all(dir)?;
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|s| s.to_str());
    for n in 0..10_000 {
        let filename = if n == 0 {
            name.to_string()
        } else {
            match ext {
                Some(e) => format!("{stem} ({n}).{e}"),
                None => format!("{stem} ({n})"),
            }
        };
        let path = dir.join(filename);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(data).and_then(|_| f.sync_all()) {
                    drop(f);
                    let _ = std::fs::remove_file(&path);
                    return Err(e.into());
                }
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("Too many files with this name")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!(
            "vimora-fsutil-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn write_replaces_whole_and_keeps_the_previous_as_backup() {
        let d = dir();
        let p = d.join("a.json");
        write_atomic(&p, b"{\"v\":1}").unwrap();
        write_atomic(&p, b"{\"v\":2}").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"v\":2}");
        assert_eq!(
            std::fs::read_to_string(sibling(&p, ".bak")).unwrap(),
            "{\"v\":1}"
        );
        // No temporary file is left behind.
        let left: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(left.is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_broken_file_falls_back_to_the_backup_and_is_kept_for_inspection() {
        let d = dir();
        let p = d.join("b.json");
        write_atomic(&p, b"{\"n\":7}").unwrap();
        write_atomic(&p, b"{\"n\":8}").unwrap();
        // Simulate a crash in the middle of a plain write: half a file.
        std::fs::write(&p, b"{\"n\":").unwrap();
        let v: serde_json::Value = read_json(&p).expect("backup used");
        assert_eq!(v["n"], 7);
        assert!(sibling(&p, ".corrupt").exists(), "the broken file is kept");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn attachments_reject_paths_and_windows_device_names() {
        for name in [
            "",
            "../work.txt",
            "..\\work.txt",
            "C:work.txt",
            "CON",
            "nul.txt",
            "COM1.log",
            "LPT9",
            "work.",
            "work ",
            "a\nb.txt",
        ] {
            assert!(!valid_chat_filename(name), "{name:?}");
        }
        for name in ["Задание ученика.txt", "report (2).pdf", "COM10.txt"] {
            assert!(valid_chat_filename(name), "{name:?}");
        }
    }

    #[test]
    fn attachments_roundtrip_without_overwriting_collisions() {
        let d = dir();
        let first = save_chat_file(&d, "Задание.txt", b"first").unwrap();
        let second = save_chat_file(&d, "Задание.txt", b"second").unwrap();
        assert_ne!(first, second);
        assert_eq!(
            read_chat_file(&first).unwrap(),
            ("Задание.txt".into(), b"first".to_vec())
        );
        assert_eq!(std::fs::read(second).unwrap(), b"second");
        assert!(save_chat_file(&d, "../outside.txt", b"no").is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn attachments_enforce_size_limit_before_saving_or_reading() {
        let d = dir();
        let oversized = vec![0; CHAT_FILE_MAX as usize + 1];
        assert!(save_chat_file(&d, "too-large.bin", &oversized).is_err());
        assert!(!d.join("too-large.bin").exists());
        let file = d.join("large.bin");
        std::fs::File::create(&file)
            .unwrap()
            .set_len(CHAT_FILE_MAX + 1)
            .unwrap();
        assert!(read_chat_file(&file).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn missing_everywhere_is_none() {
        let d = dir();
        assert!(read_json::<serde_json::Value>(&d.join("none.json")).is_none());
        let _ = std::fs::remove_dir_all(d);
    }
}
