//! Which repositories are open in Strand windows, so the next launch can bring them all back, and quitting that asks
//! about unsaved edits first.
//!
//! Every window is its own process (see `open_new_window`). Each one keeps a small file in the app data folder,
//! `windows/<pid>.json` = { path, seen, focused }, rewritten every few seconds while it runs ("seen"). A file whose
//! "seen" is old belongs to a window that is no longer running: it's what the last session left open.
//! - Quitting (⌘Q, the Dock, logging out) keeps the file, so the window comes back.
//! - Closing a window while other Strand windows are open removes it (that repository was put away).
//! - Closing the last window keeps it (on Windows and Linux that is how the app is quit).
//!
//! A plain launch (no folder in the arguments) takes the files left behind: the most recently focused repository
//! opens in this window, every other one in a new window.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use strand_core::file_lock::{self, FileLock};
use tauri::{AppHandle, Emitter, Manager};

/// How often a running window rewrites its file, and when a file counts as left behind
const BEAT: Duration = Duration::from_secs(3);
const STALE_SECS: u64 = 10;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Entry {
    path: String,
    /// Unix seconds: last heartbeat
    seen: u64,
    /// Unix seconds: last time the window had focus
    focused: u64,
    /// Explicitly closed during quit/restart so an immediate relaunch (< STALE_SECS) still restores it
    #[serde(default)]
    closed: bool,
}

#[derive(Default)]
pub struct WindowSession {
    entry: Mutex<Option<Entry>>,
    /// Quitting: windows closing now are kept for the next launch
    pub quitting: AtomicBool,
    /// This window is gone (or put away): stop the heartbeat
    stopped: AtomicBool,
    restored: AtomicBool,
    /// This window is the one that checks for updates on startup and shows the prompt: the lock between windows, held
    /// until the window goes
    checks_updates: Mutex<Option<FileLock>>,
    /// This window is downloading or installing an update
    installing_update: AtomicBool,
}

/// Held while an update is downloaded or installed: the lock between windows, and this window's own mark
pub struct UpdateInstallGuard {
    app: AppHandle,
    /// None when the system can't lock files there: updating goes on without it
    _lock: Option<FileLock>,
}

impl Drop for UpdateInstallGuard {
    fn drop(&mut self) {
        self.app.state::<WindowSession>().installing_update.store(false, Ordering::SeqCst);
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn own_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        format!("{}-{:x}.json", std::process::id(), nanos)
    })
}

fn dir(app: &AppHandle) -> Option<PathBuf> {
    // Debug builds (development and self-tests) keep their own records, so they never reopen windows in the
    // installed app, which shares the same app data folder
    let d = app.path().app_data_dir().ok()?.join(if cfg!(debug_assertions) { "windows-dev" } else { "windows" });
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

fn own_file(app: &AppHandle) -> Option<PathBuf> {
    Some(dir(app)?.join(own_name()))
}

fn write(app: &AppHandle, e: &Entry) {
    if let Some(f) = own_file(app) {
        // Write then rename, so a reader never sees half a file (serialized by caller holding `self.entry`)
        let tmp = f.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec(e).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &f);
        }
    }
}

/// All window files except this process's own: (file, entry)
fn others(app: &AppHandle) -> Vec<(PathBuf, Entry)> {
    let Some(d) = dir(app) else { return Vec::new() };
    let own = own_name();
    std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().ends_with(".json") && f.file_name().to_string_lossy() != own)
        .filter_map(|f| {
            let e: Entry = serde_json::from_slice(&std::fs::read(f.path()).ok()?).ok()?;
            Some((f.path(), e))
        })
        .collect()
}

fn live(e: &Entry) -> bool {
    if e.closed {
        return false;
    }
    let t = now();
    // Guard against backward clock jumps keeping dead entries alive indefinitely
    e.seen <= t.saturating_add(5) && t.saturating_sub(e.seen) < STALE_SECS
}

fn norm_key(path: &str) -> String {
    let p = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let s = p.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

impl WindowSession {
    /// Start the heartbeat; call once at startup
    pub fn start(app: &AppHandle) {
        let app = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(BEAT);
            let s = app.state::<WindowSession>();
            let mut g = s.entry.lock().unwrap_or_else(|e| e.into_inner());
            if s.stopped.load(Ordering::SeqCst) {
                break;
            }
            if let Some(e) = g.as_mut() {
                e.seen = now();
                write(&app, e);
            }
        });
    }

    /// Whether this window is the one that checks for updates on startup: the first to ask, until it closes
    pub fn claim_auto_update(&self, app: &AppHandle) -> bool {
        let mut held = self.checks_updates.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_some() {
            return true;
        }
        let Some(d) = dir(app) else { return true };
        match file_lock::try_lock(&d.join("update-check.lock")) {
            Ok(Some(l)) => {
                *held = Some(l);
                true
            }
            Ok(None) => false,
            // No file locks here: a second prompt is better than none
            Err(_) => true,
        }
    }

    /// Whether another Strand window is downloading or installing an update now
    pub fn is_update_installing_elsewhere(&self, app: &AppHandle) -> bool {
        !self.installing_update.load(Ordering::SeqCst) && dir(app).is_some_and(|d| matches!(file_lock::try_lock(&d.join("update-install.lock")), Ok(None)))
    }

    /// Take the lock to download or install an update; None while another window (or this one) is at it
    pub fn try_lock_update_install(&self, app: &AppHandle) -> Option<UpdateInstallGuard> {
        if self.installing_update.swap(true, Ordering::SeqCst) {
            return None;
        }
        let guard = |lock| UpdateInstallGuard { app: app.clone(), _lock: lock };
        // Another window's check holds it for a moment too, so ask for a little while
        match dir(app).map(|d| file_lock::lock_within(&d.join("update-install.lock"), Duration::from_millis(200))) {
            Some(Ok(Some(l))) => Some(guard(Some(l))),
            Some(Ok(None)) => {
                self.installing_update.store(false, Ordering::SeqCst);
                None
            }
            Some(Err(_)) | None => Some(guard(None)),
        }
    }

    /// The repositories open in other running Strand windows
    pub fn open_elsewhere(app: &AppHandle) -> Vec<String> {
        others(app).into_iter().filter(|(_, e)| live(e)).map(|(_, e)| e.path).collect()
    }

    /// The window opened a repository (or switched to another one)
    pub fn register(&self, app: &AppHandle, path: String) {
        let mut g = self.entry.lock().unwrap_or_else(|e| e.into_inner());
        let e = Entry { path, seen: now(), focused: now(), closed: false };
        if !self.stopped.load(Ordering::SeqCst) {
            write(app, &e);
        }
        *g = Some(e);
    }

    pub fn focused(&self, app: &AppHandle) {
        let mut g = self.entry.lock().unwrap_or_else(|e| e.into_inner());
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        if let Some(e) = g.as_mut() {
            e.focused = now();
            e.seen = now();
            write(app, e);
        }
    }

    /// Mark this window as cleanly closing for a quit or auto-update restart so the next launch restores it immediately
    pub fn prepare_exit(&self, app: &AppHandle) {
        self.quitting.store(true, Ordering::SeqCst);
        let mut g = self.entry.lock().unwrap_or_else(|e| e.into_inner());
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(e) = g.as_mut() {
            e.closed = true;
            write(app, e);
        }
        // Let another window check for updates
        self.checks_updates.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    /// The window is going away. Kept for the next launch when quitting or when it's the last Strand window.
    pub fn leave(&self, app: &AppHandle) {
        let mut g = self.entry.lock().unwrap_or_else(|e| e.into_inner());
        self.stopped.store(true, Ordering::SeqCst);
        let keep = self.quitting.load(Ordering::SeqCst) || !others(app).iter().any(|(_, e)| live(e));
        if keep {
            if let Some(e) = g.as_mut() {
                e.closed = true;
                write(app, e);
            }
        } else if let Some(f) = own_file(app) {
            let _ = std::fs::remove_file(f);
        }
        // Let another window check for updates
        self.checks_updates.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    /// At startup (once): the repositories the last session left open. Returns the one for this window and opens the
    /// rest in new windows; with `reopen` false only forgets them. Left-behind files are removed either way (the
    /// windows opened now register again).
    pub fn restore(&self, app: &AppHandle, reopen: bool) -> Option<String> {
        if self.restored.swap(true, Ordering::SeqCst) {
            return None;
        }
        let all = others(app);
        let open_now: Vec<String> = all.iter().filter(|(_, e)| live(e)).map(|(_, e)| norm_key(&e.path)).collect();
        let mut left: Vec<Entry> = Vec::new();
        let mut left_keys: Vec<String> = Vec::new();
        for (f, e) in all.into_iter().filter(|(_, e)| !live(e)) {
            // Only the startup instance that wins removing the file claims its repository
            if std::fs::remove_file(&f).is_err() {
                continue;
            }
            let key = norm_key(&e.path);
            // Once per repository, skipping ones already open in a running window and folders that are gone
            if !open_now.contains(&key) && !left_keys.contains(&key) && std::path::Path::new(&e.path).is_dir() {
                left_keys.push(key);
                left.push(e);
            }
        }
        if !reopen || left.is_empty() {
            return None;
        }
        left.sort_by_key(|e| std::cmp::Reverse(e.focused));
        if let Ok(exe) = std::env::current_exe() {
            for e in &left[1..] {
                let target = std::fs::canonicalize(&e.path).unwrap_or_else(|_| PathBuf::from(&e.path));
                let _ = crate::spawn_reaped(std::process::Command::new(&exe).arg("--repo").arg(&target));
            }
        }
        Some(left[0].path.clone())
    }
}

/// Ask the window to quit: it checks for unsaved edits first, then calls `app_quit`
pub fn request_quit(app: &AppHandle) {
    let _ = app.emit("quit_requested", ());
}
