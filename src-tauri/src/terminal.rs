//! Built-in terminal: shells running in pseudo terminals (ConPTY on Windows), started in the repository folder.
//!
//! - `term_open` starts the user's shell and streams its output to the frontend through a channel; `term_write` sends typed keys,
//!   `term_resize` follows the panel's size, `term_close` ends it.
//! - Output goes out as text: bytes are decoded as UTF-8, and a character split across two reads is held until the rest arrives.
//! - Each window is its own process, so its shells end with it (closing the pseudo terminal hangs them up).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use strand_core::{CoreError, ErrorCode};
use tauri::ipc::Channel;

type CmdResult<T> = Result<T, CoreError>;

/// What the frontend receives for a terminal
#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TermEvent {
    /// Shell output
    Data { data: String },
    /// The shell ended (exit code when known)
    Exit { code: Option<u32> },
}

struct Term {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// The shell's process id
    pid: Option<u32>,
}

/// A terminal running a program (not just the shell waiting at its prompt)
#[derive(Clone, Serialize)]
pub struct Busy {
    pub id: u32,
    /// The program's name, e.g. "node" or "vim"
    pub name: String,
}

#[derive(Default)]
pub struct Terminals {
    next: AtomicU32,
    open: Mutex<HashMap<u32, Term>>,
}

impl Terminals {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u32, Term>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Start a shell in `dir`; output and the end go to `events`
    pub fn open(self: &Arc<Self>, dir: &Path, cols: u16, rows: u16, events: Channel<TermEvent>) -> CmdResult<u32> {
        let fail = |e: Box<dyn std::fmt::Display>| CoreError::git("打开终端失败", e);
        let pair = native_pty_system()
            .openpty(PtySize { rows: rows.max(2), cols: cols.max(10), pixel_width: 0, pixel_height: 0 })
            .map_err(|e| fail(Box::new(e)))?;
        let mut child = pair.slave.spawn_command(shell_command(dir)).map_err(|e| fail(Box::new(e)))?;
        // The child holds its own copy; dropping ours lets the reader see the end when the shell exits
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| fail(Box::new(e)))?;
        let writer = pair.master.take_writer().map_err(|e| fail(Box::new(e)))?;
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let pid = child.process_id();
        self.lock().insert(id, Term { master: pair.master, writer, killer: child.clone_killer(), pid });

        // Reader: forward output until the pseudo terminal closes
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let out = events.clone();
        std::thread::Builder::new()
            .name(format!("terminal-{id}-read"))
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                let mut carry: Vec<u8> = Vec::new();
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    carry.extend_from_slice(&buf[..n]);
                    let text = take_utf8(&mut carry);
                    if !text.is_empty() && out.send(TermEvent::Data { data: text }).is_err() {
                        break;
                    }
                }
                let _ = done_tx.send(());
            })
            .map_err(|e| fail(Box::new(e)))?;
        // Waiter: when the shell exits, close the pseudo terminal (on Windows the reader only ends then),
        // give the reader a moment to pass on the last output, then report the end
        let terms = Arc::clone(self);
        std::thread::Builder::new()
            .name(format!("terminal-{id}-wait"))
            .spawn(move || {
                let code = child.wait().ok().map(|s| s.exit_code());
                drop(terms.lock().remove(&id));
                let _ = done_rx.recv_timeout(std::time::Duration::from_millis(500));
                let _ = events.send(TermEvent::Exit { code });
            })
            .map_err(|e| fail(Box::new(e)))?;
        Ok(id)
    }

    pub fn write(&self, id: u32, data: &str) -> CmdResult<()> {
        let mut open = self.lock();
        let t = open.get_mut(&id).ok_or_else(gone)?;
        t.writer.write_all(data.as_bytes()).and_then(|_| t.writer.flush()).map_err(|e| CoreError::git("写入终端失败", e))
    }

    pub fn resize(&self, id: u32, cols: u16, rows: u16) -> CmdResult<()> {
        let open = self.lock();
        let t = open.get(&id).ok_or_else(gone)?;
        t.master
            .resize(PtySize { rows: rows.max(2), cols: cols.max(10), pixel_width: 0, pixel_height: 0 })
            .map_err(|e| CoreError::git("调整终端大小失败", e))
    }

    /// End a shell (no error when it already ended)
    pub fn close(&self, id: u32) {
        let t = self.lock().remove(&id);
        if let Some(mut t) = t {
            let _ = t.killer.kill();
        }
    }
}

impl Terminals {
    /// Terminals whose shell is running a program, so closing them would end it: asked before closing a terminal,
    /// the window or quitting. On Unix that's a foreground process group other than the shell's;
    /// on Windows a process started by the shell (one query for all terminals).
    pub fn busy(&self) -> Vec<Busy> {
        #[cfg(unix)]
        {
            let fg: Vec<(u32, i32)> = self
                .lock()
                .iter()
                .filter_map(|(&id, t)| {
                    let g = t.master.process_group_leader()?;
                    (t.pid != Some(g as u32) && g > 0).then_some((id, g))
                })
                .collect();
            let mut out: Vec<Busy> = fg.into_iter().map(|(id, g)| Busy { id, name: process_name(g as u32) }).collect();
            out.sort_by_key(|b| b.id);
            out
        }
        #[cfg(windows)]
        {
            let shells: Vec<(u32, u32)> = self.lock().iter().filter_map(|(&id, t)| Some((id, t.pid?))).collect();
            if shells.is_empty() {
                return Vec::new();
            }
            let mut out: Vec<Busy> = Vec::new();
            for (ppid, name) in child_processes(&shells.iter().map(|&(_, p)| p).collect::<Vec<_>>()) {
                if let Some(&(id, _)) = shells.iter().find(|&&(_, p)| p == ppid)
                    && !out.iter().any(|b| b.id == id)
                {
                    out.push(Busy { id, name });
                }
            }
            out.sort_by_key(|b| b.id);
            out
        }
    }
}

/// A process's name without its folder (its id when it can't be read)
#[cfg(unix)]
fn process_name(pid: u32) -> String {
    std::process::Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| s.rsplit('/').next().unwrap_or(&s).trim_start_matches('-').to_string())
        .unwrap_or_else(|| pid.to_string())
}

/// (parent id, name) of the processes whose parent is one of `parents`, leaving out console hosts
#[cfg(windows)]
fn child_processes(parents: &[u32]) -> Vec<(u32, String)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let filter = parents.iter().map(|p| format!("ParentProcessId={p}")).collect::<Vec<_>>().join(" OR ");
    let script = format!("Get-CimInstance Win32_Process -Filter '{filter}' | ForEach-Object {{ \"$($_.ParentProcessId) $($_.Name)\" }}");
    let Ok(out) = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (ppid, name) = l.trim().split_once(' ')?;
            let ppid: u32 = ppid.parse().ok()?;
            let name = name.trim();
            let lower = name.to_ascii_lowercase();
            if lower == "conhost.exe" || lower == "openconsole.exe" {
                return None;
            }
            Some((ppid, name.trim_end_matches(".exe").to_string()))
        })
        .collect()
}

fn gone() -> CoreError {
    CoreError::new(ErrorCode::NotFound, "终端已经结束")
}

/// Take the longest valid UTF-8 prefix out of `buf`, leaving an unfinished character at the end for the next read.
/// Invalid bytes become U+FFFD so one bad byte can't stall the output.
fn take_utf8(buf: &mut Vec<u8>) -> String {
    let mut out = String::new();
    let mut rest: &[u8] = buf;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                out.push_str(s);
                rest = &[];
                break;
            }
            Err(e) => {
                let (good, after) = rest.split_at(e.valid_up_to());
                out.push_str(std::str::from_utf8(good).unwrap_or_default());
                match e.error_len() {
                    Some(bad) => {
                        out.push('\u{FFFD}');
                        rest = &after[bad..];
                    }
                    // Incomplete character at the end: keep it
                    None => {
                        rest = after;
                        break;
                    }
                }
            }
        }
    }
    *buf = rest.to_vec();
    out
}

/// The user's shell, started in `dir` with a terminal type programs recognize
fn shell_command(dir: &Path) -> CommandBuilder {
    let shell = shell();
    #[cfg(windows)]
    let powershell = shell.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("pwsh.exe") || n.eq_ignore_ascii_case("powershell.exe"));
    let mut cmd = CommandBuilder::new(&shell);
    #[cfg(unix)]
    cmd.arg("-l");
    #[cfg(windows)]
    if powershell {
        cmd.arg("-NoLogo");
    }
    cmd.cwd(dir);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "Strand");
    // Apps started from Finder have no locale, and shells then show Chinese file names as escapes
    #[cfg(target_os = "macos")]
    if std::env::var_os("LANG").is_none() && std::env::var_os("LC_ALL").is_none() && std::env::var_os("LC_CTYPE").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
    cmd
}

#[cfg(unix)]
fn shell() -> PathBuf {
    if let Some(s) = std::env::var_os("SHELL").filter(|s| !s.is_empty()) {
        return PathBuf::from(s);
    }
    if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" }.into()
}

/// PowerShell 7 when installed, else Windows PowerShell, else the command prompt
#[cfg(windows)]
fn shell() -> PathBuf {
    for name in ["pwsh.exe", "powershell.exe"] {
        if let Some(p) = find_in_path(name) {
            return p;
        }
    }
    std::env::var_os("ComSpec").map(PathBuf::from).unwrap_or_else(|| "cmd.exe".into())
}

#[cfg(windows)]
fn find_in_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_characters_wait_for_the_rest() {
        let bytes = "提交".as_bytes();
        let mut buf = bytes[..4].to_vec();
        assert_eq!(take_utf8(&mut buf), "提");
        assert_eq!(buf, bytes[3..4]);
        buf.extend_from_slice(&bytes[4..]);
        assert_eq!(take_utf8(&mut buf), "交");
        assert!(buf.is_empty());
    }

    #[test]
    fn bad_bytes_do_not_stall_output() {
        let mut buf = b"a\xffb".to_vec();
        assert_eq!(take_utf8(&mut buf), "a\u{FFFD}b");
        assert!(buf.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_runs_in_the_folder_and_reports_its_exit() {
        use std::sync::mpsc;
        let dir = std::env::temp_dir().join(format!("strand-term-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let terms = Arc::new(Terminals::default());
        let (tx, rx) = mpsc::channel::<TermEvent>();
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(s) = body {
                let v: serde_json::Value = serde_json::from_str(&s).unwrap();
                let e = if v["kind"] == "data" { TermEvent::Data { data: v["data"].as_str().unwrap().into() } } else { TermEvent::Exit { code: v["code"].as_u64().map(|c| c as u32) } };
                let _ = tx.send(e);
            }
            Ok(())
        });
        let id = terms.open(&dir, 80, 24, channel).unwrap();
        terms.resize(id, 100, 30).unwrap();
        // At the prompt it isn't busy; while `sleep` runs it is
        let wait_for = |want: bool| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
            while std::time::Instant::now() < end {
                let b = terms.busy();
                if b.iter().any(|b| b.id == id && b.name == "sleep") == want {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            false
        };
        terms.write(id, "sleep 2\n").unwrap();
        assert!(wait_for(true), "sleep never showed as busy");
        assert!(wait_for(false), "still busy after sleep ended");
        terms.write(id, "pwd; exit 3\n").unwrap();
        let mut out = String::new();
        let mut code = None;
        while let Ok(e) = rx.recv_timeout(std::time::Duration::from_secs(20)) {
            match e {
                TermEvent::Data { data } => out.push_str(&data),
                TermEvent::Exit { code: c } => {
                    code = c;
                    break;
                }
            }
        }
        assert!(out.contains(dir.to_str().unwrap()), "{out}");
        assert_eq!(code, Some(3));
        assert!(terms.write(id, "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
