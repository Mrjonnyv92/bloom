//! Keeps Bloom's settings and dock pins the same on several PCs through a
//! "Bloom Sync" folder in OneDrive. Each PC turns it on for itself
//! (`bloom-settings-sync`); then every few seconds a change on this PC is
//! copied to the folder and a change from another PC is copied here, where
//! the settings watcher and the dock pick it up. Settings that describe this
//! PC or are caches stay on it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::{PINNED_FILE_LOCK, SETTINGS_FILE_LOCK};

const SYNC_KEY: &str = "bloom-settings-sync";
const FOLDER_NAME: &str = "Bloom Sync";
const POLL: Duration = Duration::from_secs(3);

type Shared = BTreeMap<String, Value>;

/// Whether a setting is the same on every PC. Caches, the last panel opened,
/// monitor choices and the sync switch itself belong to one PC.
fn is_shared_key(key: &str) -> bool {
    key.starts_with("bloom-")
        && key != SYNC_KEY
        && key != "bloom-notch-last-panel"
        && !key.starts_with("bloom-weather-cached")
        && !key.contains("monitor")
}

fn shared(settings: &HashMap<String, Value>) -> Shared {
    settings
        .iter()
        .filter(|(key, _)| is_shared_key(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

#[derive(Debug, PartialEq)]
enum Step {
    InSync,
    /// This PC changed: copy it to the folder.
    Upload,
    /// Another PC changed: copy the folder's copy here.
    Download,
    /// Both changed since the last round.
    Merge,
}

/// What to do with this PC's copy and the folder's, given the copy both
/// had at the last round. On the first round the folder's copy wins, so a
/// PC that joins takes on the others' settings.
fn next_step<T: PartialEq>(local: &T, remote: Option<&T>, last: Option<&T>) -> Step {
    let Some(remote) = remote else {
        return Step::Upload;
    };
    if local == remote {
        return Step::InSync;
    }
    match last {
        None => Step::Download,
        Some(last) if remote == last => Step::Upload,
        Some(last) if local == last => Step::Download,
        Some(_) => Step::Merge,
    }
}

/// The folder's settings with the ones this PC changed since `last` kept.
fn merge(local: &Shared, remote: &Shared, last: &Shared) -> Shared {
    let mut merged = remote.clone();
    for key in local.keys().chain(last.keys()) {
        if local.get(key) != last.get(key) {
            match local.get(key) {
                Some(value) => merged.insert(key.clone(), value.clone()),
                None => merged.remove(key),
            };
        }
    }
    merged
}

/// The sync folder in this PC's OneDrive, if OneDrive is set up.
pub fn sync_folder() -> Option<PathBuf> {
    ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|dir| dir.is_dir())
        .map(|dir| dir.join(FOLDER_NAME))
}

/// Where Settings shows the sync folder; None when OneDrive isn't set up.
#[tauri::command]
pub fn get_settings_sync_folder() -> Option<String> {
    sync_folder().map(|dir| dir.to_string_lossy().into_owned())
}

fn read_json(path: &Path) -> Result<Option<Value>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map(Some)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    crate::utils::atomic_write_file(path, &text)
}

#[derive(Default)]
struct Memory {
    settings: Option<Shared>,
    pins: Option<Value>,
}

fn sync_settings(
    local_path: &Path,
    remote_path: &Path,
    last: &mut Option<Shared>,
) -> Result<(), String> {
    let remote: Option<Shared> = match read_json(remote_path)? {
        Some(value) => Some(serde_json::from_value(value).map_err(|e| e.to_string())?),
        None => None,
    };
    // Held through the write so a save from Settings can't land in between.
    let _guard = SETTINGS_FILE_LOCK.lock().map_err(|e| e.to_string())?;
    let mut all = crate::utils::read_settings_file(local_path)?;
    let local = shared(&all);
    let step = next_step(&local, remote.as_ref(), last.as_ref());
    if step != Step::InSync {
        crate::diagnostics::record("settings_sync", &format!("settings {step:?}"));
    }
    let settled = match step {
        Step::InSync => local,
        Step::Upload => {
            write_json(remote_path, &local)?;
            local
        }
        step => {
            let remote = remote.unwrap_or_default();
            let wanted = if step == Step::Merge {
                merge(&local, &remote, last.as_ref().unwrap_or(&local))
            } else {
                remote
            };
            all.retain(|key, _| !is_shared_key(key));
            all.extend(wanted.clone());
            // The settings watcher sees this write and updates every window.
            crate::utils::write_settings_file(local_path, &all)?;
            if step == Step::Merge {
                write_json(remote_path, &wanted)?;
            }
            wanted
        }
    };
    *last = Some(settled);
    Ok(())
}

fn sync_pins(
    app: &AppHandle,
    local_path: &Path,
    remote_path: &Path,
    last: &mut Option<Value>,
) -> Result<(), String> {
    let remote = read_json(remote_path)?.filter(Value::is_array);
    let _guard = PINNED_FILE_LOCK.lock().map_err(|e| e.to_string())?;
    let Some(local) = read_json(local_path)? else {
        // The dock hasn't saved its pins yet; take the folder's if it has some.
        if let Some(remote) = remote {
            write_json(local_path, &remote)?;
            *last = Some(remote);
            let _ = app.emit("pinned-apps-synced", ());
        }
        return Ok(());
    };
    // Pins are one list: when both PCs changed them, the other PC's wins.
    let step = next_step(&local, remote.as_ref(), last.as_ref());
    if step != Step::InSync {
        crate::diagnostics::record("settings_sync", &format!("pins {step:?}"));
    }
    match step {
        Step::InSync => *last = Some(local),
        Step::Upload => {
            write_json(remote_path, &local)?;
            *last = Some(local);
        }
        Step::Download | Step::Merge => {
            let remote = remote.unwrap_or_default();
            write_json(local_path, &remote)?;
            *last = Some(remote);
            let _ = app.emit("pinned-apps-synced", ());
        }
    }
    Ok(())
}

/// Runs the sync every few seconds while this PC has it turned on.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let mut memory = Memory::default();
        loop {
            std::thread::sleep(POLL);
            let enabled = crate::utils::get_setting_str(&app, SYNC_KEY).as_deref() == Some("true");
            let (Some(remote_dir), Ok(local_dir)) = (sync_folder(), app.path().app_config_dir())
            else {
                continue;
            };
            if !enabled {
                // Turning it on again starts over, taking the folder's copy.
                memory = Memory::default();
                continue;
            }
            if let Err(e) = sync_settings(
                &local_dir.join("settings.json"),
                &remote_dir.join("settings.json"),
                &mut memory.settings,
            ) {
                eprintln!("Settings sync: {e}");
            }
            if let Err(e) = sync_pins(
                &app,
                &local_dir.join("pinned_apps.json"),
                &remote_dir.join("pinned_apps.json"),
                &mut memory.pins,
            ) {
                eprintln!("Dock pin sync: {e}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(pairs: &[(&str, &str)]) -> Shared {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect()
    }

    #[test]
    fn keeps_this_pcs_own_settings_out() {
        assert!(is_shared_key("bloom-dock-magnification"));
        assert!(!is_shared_key("bloom-settings-sync"));
        assert!(!is_shared_key("bloom-weather-cached-temp"));
        assert!(!is_shared_key("bloom-notch-last-panel"));
        assert!(!is_shared_key("bloom-dock-monitor"));
        assert!(!is_shared_key("other"));
    }

    #[test]
    fn picks_the_side_that_changed() {
        let (a, b) = (map(&[("bloom-x", "1")]), map(&[("bloom-x", "2")]));
        assert_eq!(next_step(&a, None, None), Step::Upload);
        assert_eq!(next_step(&a, Some(&a), None), Step::InSync);
        // A PC joining takes the folder's copy.
        assert_eq!(next_step(&a, Some(&b), None), Step::Download);
        assert_eq!(next_step(&b, Some(&a), Some(&a)), Step::Upload);
        assert_eq!(next_step(&a, Some(&b), Some(&a)), Step::Download);
        let c = map(&[("bloom-x", "3")]);
        assert_eq!(next_step(&b, Some(&c), Some(&a)), Step::Merge);
    }

    #[test]
    fn a_merge_keeps_both_pcs_changes() {
        let last = map(&[("bloom-a", "1"), ("bloom-b", "1"), ("bloom-c", "1")]);
        let local = map(&[("bloom-a", "2"), ("bloom-b", "1")]);
        let remote = map(&[("bloom-a", "1"), ("bloom-b", "9"), ("bloom-c", "1")]);
        // This PC changed a and removed c; the other PC changed b.
        assert_eq!(
            merge(&local, &remote, &last),
            map(&[("bloom-a", "2"), ("bloom-b", "9")])
        );
    }

    #[test]
    fn syncs_settings_files_both_ways() {
        let dir = std::env::temp_dir().join(format!("bloom-sync-test-{}", std::process::id()));
        let (local, remote) = (
            dir.join("local.json"),
            dir.join("sync").join("settings.json"),
        );
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &local,
            r#"{"bloom-a":"1","bloom-weather-cached-temp":"20"}"#,
        )
        .unwrap();
        let mut last = None;

        // First PC: the folder is empty, so this PC's shared settings go up.
        sync_settings(&local, &remote, &mut last).unwrap();
        let up: Shared = serde_json::from_value(read_json(&remote).unwrap().unwrap()).unwrap();
        assert_eq!(up, map(&[("bloom-a", "1")]));

        // The other PC changes a setting; it arrives here, the cache stays.
        write_json(&remote, &map(&[("bloom-a", "2")])).unwrap();
        sync_settings(&local, &remote, &mut last).unwrap();
        let here = crate::utils::read_settings_file(&local).unwrap();
        assert_eq!(here["bloom-a"], "2");
        assert_eq!(here["bloom-weather-cached-temp"], "20");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
