//! The settings every window shares: a file in the app data folder that mirrors a few UI storage keys
//! (`strand.settings`, `strand.lang`, `strand.keys`…) as a JSON object of strings. Each window is its own process, so the
//! WebView's storage events don't reach the others; a window writes its key on every change, and every process watches
//! the file.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use crate::{CoreError, ErrorCode, Result, file_lock};

/// The shared keys and their values; empty before any window has written them. 0.1.16 stored the settings object
/// itself, without keys: read as `strand.settings`. An error means the file is there but can't be read now.
pub fn read(file: &Path) -> Result<BTreeMap<String, String>> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData) => return Ok(BTreeMap::new()),
        Err(e) => return Err(CoreError::git("读取设置失败", e)),
    };
    // Written whole, so unreadable JSON means a damaged file: start over, and the windows write their values again
    let Ok(map) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&text) else { return Ok(BTreeMap::new()) };
    if !map.is_empty() && !map.keys().any(|k| k.starts_with("strand.")) {
        return Ok([("strand.settings".to_string(), text)].into());
    }
    Ok(map.into_iter().filter_map(|(k, v)| Some((k, v.as_str()?.to_string()))).collect())
}

/// Save one shared key (a `strand.` storage key, at most 128 KB), keeping the others. Windows take turns, so two saving
/// at once don't undo each other; written to a temporary file and renamed into place, so a window reading at the same
/// moment never sees half a file.
pub fn set(file: &Path, key: String, value: String) -> Result<()> {
    if !key.starts_with("strand.") || key.len() > 64 || value.len() > 128 << 10 {
        return Err(CoreError::new(ErrorCode::InvalidRange, "设置的格式不对"));
    }
    let fail = |e: std::io::Error| CoreError::git("保存设置失败", e);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let _turn = match file_lock::lock_within(&file.with_extension("json.lock"), Duration::from_millis(500)) {
        Ok(Some(turn)) => Some(turn),
        Ok(None) => return Err(CoreError::new(ErrorCode::RepoBusy, "另一个窗口正在保存设置")),
        // No file locks here (some network folders): sharing without taking turns is better than not at all
        Err(_) => None,
    };
    let mut map = read(file)?;
    if map.get(&key) == Some(&value) {
        return Ok(());
    }
    map.insert(key, value);
    let json = serde_json::to_string(&map).map_err(|e| CoreError::git("保存设置失败", e))?;
    // Its own name per window, in case they save without taking turns
    let tmp = file.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, json).map_err(fail)?;
    std::fs::rename(&tmp, file).map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_saving_at_once_keep_each_others_keys() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("app/settings.json");
        std::thread::scope(|s| {
            for w in 0..8 {
                let file = &file;
                s.spawn(move || {
                    for n in 0..5 {
                        set(file, format!("strand.k{w}"), n.to_string()).unwrap();
                    }
                });
            }
        });
        let map = read(&file).unwrap();
        assert_eq!(map.len(), 8);
        assert!(map.values().all(|v| v == "4"), "{map:?}");
    }

    /// The lock can't be taken (here a folder is in its place): the setting is saved all the same
    #[test]
    fn saves_where_locks_do_not_work() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("settings.json");
        std::fs::create_dir(d.path().join("settings.json.lock")).unwrap();
        set(&file, "strand.lang".into(), "en".into()).unwrap();
        assert_eq!(read(&file).unwrap()["strand.lang"], "en");
    }

    #[test]
    fn old_format_damaged_file_and_bad_keys() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("settings.json");
        assert!(read(&file).unwrap().is_empty());
        std::fs::write(&file, r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(read(&file).unwrap()["strand.settings"], r#"{"theme":"dark"}"#);
        std::fs::write(&file, "{").unwrap();
        assert!(read(&file).unwrap().is_empty());
        set(&file, "strand.lang".into(), "en".into()).unwrap();
        assert_eq!(read(&file).unwrap()["strand.lang"], "en");
        assert!(set(&file, "other".into(), "x".into()).is_err());
        // A file that can't be read isn't taken for an empty one and overwritten
        let folder = d.path().join("folder.json");
        std::fs::create_dir(&folder).unwrap();
        assert!(set(&folder, "strand.lang".into(), "en".into()).is_err());
    }
}
