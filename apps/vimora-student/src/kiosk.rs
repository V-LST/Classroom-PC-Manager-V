//! While the lock screen is up, the PC is "frozen": the service (SYSTEM) switches off the system
//! ways out that no keyboard hook can stop.
//!
//! Windows: Ctrl+Alt+Del is handled by Windows itself, so it can't be swallowed — but every
//! choice on that screen can be turned off by policy (Task Manager, lock, change password,
//! sign out, switch user, shut down). What's left is a screen with only "Cancel". The policies
//! are applied to every signed-in user and taken back exactly as they were on unlock: values the
//! administrator had set before are never touched.
//!
//! Other systems: nothing to do here (the lock screen's own input grab covers them).

use anyhow::Result;

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::sh;
    use std::path::PathBuf;
    use windows_sys::Win32::System::Registry::*;

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }

    fn open(key: &str, write: bool) -> Result<Key> {
        let (root, path) = if let Some(path) = key.strip_prefix("HKU\\") {
            (HKEY_USERS, path)
        } else if let Some(path) = key.strip_prefix("HKLM\\") {
            (HKEY_LOCAL_MACHINE, path)
        } else {
            anyhow::bail!("Unsupported registry root");
        };
        let path = wide(path);
        let mut handle = std::ptr::null_mut();
        let status = unsafe {
            if write {
                RegCreateKeyExW(
                    root,
                    path.as_ptr(),
                    0,
                    std::ptr::null(),
                    0,
                    KEY_QUERY_VALUE | KEY_SET_VALUE,
                    std::ptr::null(),
                    &mut handle,
                    std::ptr::null_mut(),
                )
            } else {
                RegOpenKeyExW(root, path.as_ptr(), 0, KEY_QUERY_VALUE, &mut handle)
            }
        };
        if status != 0 {
            return Err(std::io::Error::from_raw_os_error(status as i32).into());
        }
        Ok(Key(handle))
    }

    fn write_dword(key: &str, name: &str, value: u32) -> Result<()> {
        if dword(key, name) == Some(value) {
            return Ok(());
        }
        let key = open(key, true)?;
        let name = wide(name);
        let bytes = value.to_le_bytes();
        let status =
            unsafe { RegSetValueExW(key.0, name.as_ptr(), 0, REG_DWORD, bytes.as_ptr(), 4) };
        if status != 0 {
            return Err(std::io::Error::from_raw_os_error(status as i32).into());
        }
        Ok(())
    }

    fn delete_value(key: &str, name: &str) {
        if let Ok(key) = open(key, true) {
            let name = wide(name);
            unsafe {
                RegDeleteValueW(key.0, name.as_ptr());
            }
        }
    }

    const SYSTEM: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\System";
    const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    /// (per-user key, value) switched to 1 while locked.
    const USER: &[(&str, &str)] = &[
        (SYSTEM, "DisableTaskMgr"),
        (SYSTEM, "DisableLockWorkstation"),
        (SYSTEM, "DisableChangePassword"),
        (EXPLORER, "NoLogoff"),
        (EXPLORER, "NoClose"),
    ];
    const MACHINE: (&str, &str) = (
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        "HideFastUserSwitching",
    );

    /// Values Vimora created (full key, name), so unlocking removes only those.
    fn state_path() -> PathBuf {
        PathBuf::from(std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into()))
            .join("Vimora")
            .join("kiosk.json")
    }

    fn load() -> Vec<(String, String)> {
        std::fs::read_to_string(state_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save(v: &[(String, String)]) {
        let p = state_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if v.is_empty() {
            let _ = std::fs::remove_file(p);
        } else if let Ok(j) = serde_json::to_string(v) {
            let _ = std::fs::write(p, j);
        }
    }

    /// Signed-in users' hives (HKU\S-1-5-21-…, without the _Classes twins).
    fn user_hives() -> Vec<String> {
        let mut hives = Vec::new();
        let mut index = 0;
        loop {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let status = unsafe {
                RegEnumKeyExW(
                    HKEY_USERS,
                    index,
                    name.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if status != 0 {
                break;
            }
            let name = String::from_utf16_lossy(&name[..len as usize]);
            if name.starts_with("S-1-5-21-") && !name.ends_with("_Classes") {
                hives.push(format!(r"HKU\{name}"));
            }
            index += 1;
        }
        hives
    }

    fn exists(key: &str, name: &str) -> bool {
        let Ok(key) = open(key, false) else {
            return false;
        };
        let name = wide(name);
        unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == 0
        }
    }

    pub fn set(on: bool, transition: bool) -> Result<()> {
        let mut ours = load();
        if on {
            let mut targets: Vec<(String, String)> = user_hives()
                .iter()
                .flat_map(|h| {
                    USER.iter()
                        .map(move |(k, n)| (format!(r"{h}\{k}"), n.to_string()))
                })
                .collect();
            targets.push((MACHINE.0.to_string(), MACHINE.1.to_string()));
            for (key, name) in targets {
                let mine = ours.iter().any(|(k, n)| *k == key && *n == name);
                if !mine && exists(&key, &name) {
                    continue; // set by the administrator: leave it alone
                }
                write_dword(&key, &name, 1)?;
                if !mine {
                    ours.push((key, name));
                }
            }
        } else {
            for (key, name) in &ours {
                delete_value(key, name);
            }
            ours.clear();
        }
        save(&ours);
        gestures(on);
        // Enumerating/disabling PnP devices is expensive and may stall their drivers.
        // A periodic policy reassertion must not repeat it for an unchanged lock state.
        if transition {
            touchpad(on);
        }
        Ok(())
    }

    /// Windows' own touchpad gestures (three / four finger swipes switch virtual desktops and
    /// show the task view — the lock screen would slide away with the desktop): off while the
    /// lock screen is up, put back exactly as they were (a value that did not exist is removed).
    const GESTURE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad";
    const GESTURES: [&str; 5] = [
        "ThreeFingerSlideEnabled",
        "ThreeFingerTapEnabled",
        "FourFingerSlideEnabled",
        "FourFingerTapEnabled",
        "ThreeFingerDoubleTapEnabled",
    ];

    fn gestures_state() -> PathBuf {
        state_path().with_file_name("kiosk-gestures.json")
    }

    /// The current DWORD of a registry value, if it exists.
    fn dword(key: &str, name: &str) -> Option<u32> {
        let key = open(key, false).ok()?;
        let name = wide(name);
        let mut value = 0u32;
        let mut len = 4u32;
        let mut kind = 0u32;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                std::ptr::null(),
                &mut kind,
                (&mut value as *mut u32).cast(),
                &mut len,
            )
        };
        (status == 0 && kind == REG_DWORD && len == 4).then_some(value)
    }

    fn gestures(on: bool) {
        let path = gestures_state();
        // (full key, name, original value or none)
        let mut saved: Vec<(String, String, Option<u32>)> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if on {
            for hive in user_hives() {
                let key = format!(r"{hive}\{GESTURE_KEY}");
                for name in GESTURES {
                    if !saved.iter().any(|(k, n, _)| *k == key && n == name) {
                        saved.push((key.clone(), name.to_string(), dword(&key, name)));
                    }
                    let _ = write_dword(&key, name, 0);
                }
            }
            if let Ok(j) = serde_json::to_string(&saved) {
                let _ = std::fs::write(&path, j);
            }
        } else {
            for (key, name, original) in &saved {
                match original {
                    Some(v) => {
                        let _ = write_dword(key, name, *v);
                    }
                    None => delete_value(key, name),
                }
            }
            let _ = std::fs::remove_file(&path);
        }
    }

    /// Touchpads that Vimora switched off (PnP instance ids), so unlocking (or the next service
    /// start after a crash) switches exactly those on again.
    fn touchpad_state() -> PathBuf {
        state_path().with_file_name("kiosk-touchpad.txt")
    }

    /// Touchpad gestures (three/four-finger swipes: desktop, task view, app switching) are
    /// handled by Windows itself, past every hook — so the touchpad is off while the lock screen
    /// is up (the pointer is blocked then anyway). Touchpads are found by their standard HID
    /// usage (digitizer / touch pad), whatever the Windows language.
    fn touchpad(on: bool) {
        let path = touchpad_state();
        if on {
            const SCRIPT: &str = r#"
# Touchpads: by the standard HID usage (digitizer / touch pad), and by name (the mouse-class
# entries of Synaptics / ELAN / Alps / Precision pads) — never a touch screen.
$ids = Get-CimInstance Win32_PnPEntity | Where-Object {
  $_.Status -eq 'OK' -and (
    ($_.CompatibleID -contains 'HID_DEVICE_UP:000D_U:0005') -or ($_.HardwareID -contains 'HID_DEVICE_UP:000D_U:0005') -or
    (($_.PNPClass -in 'Mouse','HIDClass') -and ($_.Name -match 'touch ?pad|precision|synaptics|elan|alps') -and ($_.Name -notmatch 'screen|keyboard|pen'))
  )
} | ForEach-Object { $_.PNPDeviceID }
foreach ($id in $ids) { try { Disable-PnpDevice -InstanceId $id -Confirm:$false -ErrorAction Stop; $id } catch {} }
"#;
            match sh::script(SCRIPT) {
                Ok((_, out)) => {
                    let mut ids: Vec<String> = std::fs::read_to_string(&path)
                        .unwrap_or_default()
                        .lines()
                        .map(str::to_string)
                        .collect();
                    ids.extend(
                        out.lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(str::to_string),
                    );
                    ids.sort();
                    ids.dedup();
                    if !ids.is_empty() {
                        let _ = std::fs::write(&path, ids.join("\n"));
                    }
                }
                Err(e) => tracing::debug!("touchpad off: {e:#}"),
            }
        } else {
            let Ok(text) = std::fs::read_to_string(&path) else {
                return;
            };
            let ids: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            let list = ids
                .iter()
                .map(|i| format!("'{}'", i.replace('\'', "''")))
                .collect::<Vec<_>>()
                .join(",");
            let script = format!(
                "foreach ($id in @({list})) {{ try {{ Enable-PnpDevice -InstanceId $id -Confirm:$false -ErrorAction Stop }} catch {{}} }}"
            );
            match sh::script(&script) {
                Ok(_) => {
                    let _ = std::fs::remove_file(&path);
                }
                Err(e) => tracing::warn!("touchpad on: {e:#}"),
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn set(_on: bool, _transition: bool) -> Result<()> {
        Ok(())
    }
}

/// Freeze (`true`) or release (`false`) the system ways out of the lock screen.
pub fn set(on: bool) -> Result<()> {
    // Serialize startup/IPC requests: concurrent snapshots can lose the original settings
    // that must be restored on unlock.
    static APPLIED: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);
    let mut applied = APPLIED.lock().unwrap_or_else(|e| e.into_inner());
    imp::set(on, *applied != Some(on))?;
    *applied = Some(on);
    Ok(())
}
