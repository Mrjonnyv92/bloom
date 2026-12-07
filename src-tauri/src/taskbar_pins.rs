//! Brings the apps pinned to the Windows taskbar into the dock.
//!
//! Windows keeps each taskbar pin as a shortcut in the user's
//! `Quick Launch\User Pinned\TaskBar` folder. A pin found there is added to the
//! dock once: its path is then remembered in `taskbar_pins_seen.json`, so an app
//! the user later unpins from the dock is not added back on the next scan.
//! Pins that are packaged apps without a target file are left out.

use crate::state::PINNED_FILE_LOCK;
use crate::types::AppInfo;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, PartialEq)]
struct TaskbarPin {
    name: String,
    path: String,
}

fn taskbar_pin_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar"),
    )
}

fn explorer_path() -> String {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    format!("{windir}\\explorer.exe")
}

/// The taskbar's pins, resolved to the programs they start.
fn read_taskbar_pins() -> Vec<TaskbarPin> {
    let Some(dir) = taskbar_pin_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut links: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .collect();
    links.sort();

    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
    let pins = links
        .iter()
        .filter_map(|link| {
            let name = link.file_stem()?.to_string_lossy().to_string();
            let target = crate::utils::resolve_shortcut(&link.to_string_lossy()).map(|(t, _)| t);
            pin_for(name, target)
        })
        .collect();
    if com {
        unsafe { CoUninitialize() };
    }
    pins
}

/// One taskbar shortcut as a dock pin. File Explorer's pin points into the
/// shell namespace rather than at a file, so it maps to explorer.exe.
fn pin_for(name: String, target: Option<String>) -> Option<TaskbarPin> {
    match target {
        Some(path) if path.to_ascii_lowercase().ends_with(".exe") => Path::new(&path)
            .exists()
            .then_some(TaskbarPin { name, path }),
        None if name.to_ascii_lowercase().starts_with("file explorer") => Some(TaskbarPin {
            name: "File Explorer".into(),
            path: explorer_path(),
        }),
        _ => None,
    }
}

fn exe_name(path: &str) -> Option<String> {
    let name = Path::new(path).file_name()?.to_str()?.to_ascii_lowercase();
    name.ends_with(".exe").then_some(name)
}

/// Whether the dock already has this program, by path or by executable
/// (a pin made from a running window carries its executable).
fn already_pinned(pins: &[AppInfo], pin: &TaskbarPin) -> bool {
    let exe = exe_name(&pin.path);
    pins.iter().any(|app| {
        app.path.eq_ignore_ascii_case(&pin.path)
            || exe.as_ref().is_some_and(|exe| {
                exe_name(&app.path).as_ref() == Some(exe)
                    || app
                        .executable
                        .as_ref()
                        .is_some_and(|e| e.eq_ignore_ascii_case(exe))
            })
    })
}

/// Appends taskbar pins the dock hasn't seen. Returns whether `pins` changed.
/// With `force`, pins seen before are offered again (a manual import).
fn merge(
    pins: &mut Vec<AppInfo>,
    seen: &mut HashSet<String>,
    taskbar: Vec<TaskbarPin>,
    force: bool,
) -> bool {
    let mut changed = false;
    for pin in taskbar {
        let key = pin.path.to_ascii_lowercase();
        let first_time = seen.insert(key);
        if (!first_time && !force) || already_pinned(pins, &pin) {
            continue;
        }
        pins.push(AppInfo {
            executable: exe_name(&pin.path),
            name: pin.name,
            path: pin.path,
            icon: None,
            is_running: false,
            hwnd: None,
            all_hwnds: None,
        });
        changed = true;
    }
    changed
}

/// Adds the taskbar's pins to the dock and returns the dock's pins, or `None`
/// when nothing was added.
#[tauri::command]
pub async fn import_taskbar_pins(
    app: AppHandle,
    force: bool,
) -> Result<Option<Vec<AppInfo>>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let taskbar = read_taskbar_pins();
        let pins_path = dir.join("pinned_apps.json");
        let seen_path = dir.join("taskbar_pins_seen.json");

        let _guard = PINNED_FILE_LOCK.lock().map_err(|e| e.to_string())?;
        let mut pins: Vec<AppInfo> = match std::fs::read_to_string(&pins_path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| format!("Pinned apps file is invalid; not importing: {e}"))?,
            Err(_) => Vec::new(),
        };
        let mut seen: HashSet<String> = std::fs::read_to_string(&seen_path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();

        let seen_before = seen.len();
        let changed = merge(&mut pins, &mut seen, taskbar, force);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if seen.len() != seen_before {
            let mut list: Vec<&String> = seen.iter().collect();
            list.sort();
            let json = serde_json::to_string(&list).map_err(|e| e.to_string())?;
            crate::utils::atomic_write_file(&seen_path, json.as_bytes())?;
        }
        if !changed {
            return Ok(None);
        }
        let json = serde_json::to_string(&pins).map_err(|e| e.to_string())?;
        crate::utils::atomic_write_file(&pins_path, json.as_bytes())?;
        Ok(Some(pins))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, path: &str, exe: Option<&str>) -> AppInfo {
        AppInfo {
            name: name.into(),
            path: path.into(),
            icon: None,
            is_running: false,
            hwnd: None,
            executable: exe.map(Into::into),
            all_hwnds: None,
        }
    }

    fn pin(name: &str, path: &str) -> TaskbarPin {
        TaskbarPin {
            name: name.into(),
            path: path.into(),
        }
    }

    #[test]
    fn adds_new_pins_once() {
        let mut pins = vec![];
        let mut seen = HashSet::new();
        assert!(merge(
            &mut pins,
            &mut seen,
            vec![pin("Steam", "C:\\S\\steam.exe")],
            false
        ));
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].executable.as_deref(), Some("steam.exe"));

        // Unpinned from the dock later: a normal scan leaves it out.
        pins.clear();
        assert!(!merge(
            &mut pins,
            &mut seen,
            vec![pin("Steam", "C:\\S\\steam.exe")],
            false
        ));
        assert!(pins.is_empty());

        // A manual import brings it back.
        assert!(merge(
            &mut pins,
            &mut seen,
            vec![pin("Steam", "C:\\S\\steam.exe")],
            true
        ));
        assert_eq!(pins.len(), 1);
    }

    #[test]
    fn skips_apps_already_in_the_dock() {
        let mut pins = vec![
            app("Brave Browser", "C:\\B\\brave.exe", Some("brave.exe")),
            app("Claude", "Claude_x!Claude", Some("claude.exe")),
        ];
        let mut seen = HashSet::new();
        let taskbar = vec![
            pin("Brave", "c:\\b\\BRAVE.exe"),
            pin("Claude", "C:\\Other\\claude.exe"),
        ];
        assert!(!merge(&mut pins, &mut seen, taskbar, false));
        assert_eq!(pins.len(), 2);
    }

    #[test]
    fn maps_file_explorer_and_drops_non_programs() {
        assert_eq!(
            pin_for("File Explorer (2)".into(), None).map(|p| p.name),
            Some("File Explorer".into())
        );
        assert_eq!(pin_for("Some Store App".into(), None), None);
        assert_eq!(pin_for("Doc".into(), Some("C:\\a\\notes.txt".into())), None);
    }
}
