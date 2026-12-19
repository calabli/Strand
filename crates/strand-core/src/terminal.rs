//! Built-in terminal: shells running in pseudo terminals (ConPTY on Windows), started in the repository folder.
//!
//! - [`Terminals::open`] starts the user's shell and passes its output on as [`TermEvent`]s; `write` sends typed keys,
//!   `resize` follows the panel's size, `close` ends it.
//! - Output goes out as text: bytes are decoded as UTF-8, and a character split across two reads is held until the rest
//!   arrives. Small reads are sent together, and reading pauses while the receiver is behind ([`Terminals::ack`]), so a
//!   program printing without end is slowed down instead of filling memory.
//! - Input goes through a queue and a thread per terminal: writing to a pseudo terminal blocks while the program in it
//!   isn't reading, and that must not hold up the UI or the other terminals.
//! - Each window is its own process, so its shells end with it (closing the pseudo terminal hangs them up).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;

use crate::{CoreError, ErrorCode, Result};

/// Reading pauses when this many bytes are waiting to be sent or haven't been shown yet
const MAX_BEHIND: usize = 512 * 1024;
/// After sending, wait this long so that the next small reads go out together
const BATCH: Duration = Duration::from_millis(4);

/// What happens in a terminal
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TermEvent {
    /// Shell output, and its size in bytes to pass to [`Terminals::ack`] once it's shown
    Data { data: String, size: usize },
    /// The shell ended (exit code when known)
    Exit { code: Option<u32> },
}

/// Output on its way from the reader thread to the receiver
#[derive(Default)]
struct Output {
    state: Mutex<OutputState>,
    changed: Condvar,
}

#[derive(Default)]
struct OutputState {
    /// Read but not sent yet
    waiting: Vec<u8>,
    /// Sent but not shown yet
    unshown: usize,
    /// The pseudo terminal closed: nothing more comes
    ended: bool,
    /// The shell ended or the terminal was closed: read what is left without waiting for the receiver
    unlimited: bool,
}

impl Output {
    fn lock(&self) -> MutexGuard<'_, OutputState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn update(&self, f: impl FnOnce(&mut OutputState)) {
        f(&mut self.lock());
        self.changed.notify_all();
    }

    fn wait_while(&self, mut f: impl FnMut(&OutputState) -> bool) -> MutexGuard<'_, OutputState> {
        self.changed.wait_while(self.lock(), |s| f(s)).unwrap_or_else(|e| e.into_inner())
    }

    /// Reader thread: take output in until the pseudo terminal closes
    fn fill(&self, mut reader: impl Read) {
        let mut buf = vec![0u8; 64 * 1024];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut s = self.wait_while(|s| !s.unlimited && s.waiting.len() + s.unshown >= MAX_BEHIND);
            s.waiting.extend_from_slice(&buf[..n]);
            drop(s);
            self.changed.notify_all();
        }
        self.update(|s| s.ended = true);
    }

    /// Sender thread: pass output on as text until it ends
    fn send_all(&self, send: impl Fn(TermEvent) -> bool) {
        let mut carry: Vec<u8> = Vec::new();
        loop {
            let mut s = self.wait_while(|s| s.waiting.is_empty() && !s.ended);
            if s.waiting.is_empty() {
                return;
            }
            let before = carry.len();
            carry.append(&mut s.waiting);
            let size = carry.len() - before;
            s.unshown += size;
            drop(s);
            let data = take_utf8(&mut carry);
            if data.is_empty() {
                // Only the start of a character: nothing to show yet
                self.update(|s| s.unshown = s.unshown.saturating_sub(size));
            } else if !send(TermEvent::Data { data, size }) {
                self.update(|s| s.unlimited = true);
                return;
            }
            std::thread::sleep(BATCH);
        }
    }
}

struct Term {
    master: Box<dyn MasterPty + Send>,
    /// Typed text for the writer thread
    input: Sender<Vec<u8>>,
    output: Arc<Output>,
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
    fn lock(&self) -> MutexGuard<'_, HashMap<u32, Term>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Start a shell in `dir`; its output and end go to `send`, which returns false when nobody listens anymore
    pub fn open(self: &Arc<Self>, dir: &Path, cols: u16, rows: u16, send: impl Fn(TermEvent) -> bool + Send + Sync + 'static) -> Result<u32> {
        let fail = |e: &dyn std::fmt::Display| CoreError::git("打开终端失败", e);
        let pair = native_pty_system().openpty(size(cols, rows)).map_err(|e| fail(&e))?;
        let mut child = pair.slave.spawn_command(shell_command(dir)).map_err(|e| fail(&e))?;
        // The child holds its own copy; dropping ours lets the reader see the end when the shell exits
        drop(pair.slave);
        let reader = pair.master.try_clone_reader().map_err(|e| fail(&e))?;
        let mut writer = pair.master.take_writer().map_err(|e| fail(&e))?;
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let thread = |what: &str| std::thread::Builder::new().name(format!("terminal-{id}-{what}"));
        let send = Arc::new(send);
        let output = Arc::new(Output::default());

        let (input, typed) = mpsc::channel::<Vec<u8>>();
        thread("write")
            .spawn(move || {
                for text in typed {
                    if writer.write_all(&text).and_then(|()| writer.flush()).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| fail(&e))?;
        let out = Arc::clone(&output);
        thread("read").spawn(move || out.fill(reader)).map_err(|e| fail(&e))?;
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let (out, pass) = (Arc::clone(&output), Arc::clone(&send));
        thread("send")
            .spawn(move || {
                out.send_all(|e| pass(e));
                let _ = done_tx.send(());
            })
            .map_err(|e| fail(&e))?;

        let term = Term { master: pair.master, input, output: Arc::clone(&output), killer: child.clone_killer(), pid: child.process_id() };
        self.lock().insert(id, term);
        // Waiter: when the shell exits, close the pseudo terminal (on Windows the reader only ends then),
        // give the last output a moment to be passed on, then report the end
        let terms = Arc::clone(self);
        thread("wait")
            .spawn(move || {
                let code = child.wait().ok().map(|s| s.exit_code());
                // Closing can wait until the remaining output is read (Windows), so let the reader go on first, and don't
                // hold the lock on the terminals meanwhile
                output.update(|s| s.unlimited = true);
                let term = terms.lock().remove(&id);
                drop(term);
                let _ = done_rx.recv_timeout(Duration::from_millis(500));
                send(TermEvent::Exit { code });
            })
            .map_err(|e| fail(&e))?;
        Ok(id)
    }

    /// Send typed text; returns at once, the terminal's writer thread passes it on in order
    pub fn write(&self, id: u32, data: &str) -> Result<()> {
        self.lock().get(&id).and_then(|t| t.input.send(data.as_bytes().to_vec()).ok()).ok_or_else(gone)
    }

    /// The receiver has shown `size` bytes of output (no error when the terminal already ended)
    pub fn ack(&self, id: u32, size: usize) {
        let output = self.lock().get(&id).map(|t| Arc::clone(&t.output));
        if let Some(o) = output {
            o.update(|s| s.unshown = s.unshown.saturating_sub(size));
        }
    }

    pub fn resize(&self, id: u32, cols: u16, rows: u16) -> Result<()> {
        let open = self.lock();
        let t = open.get(&id).ok_or_else(gone)?;
        t.master.resize(size(cols, rows)).map_err(|e| CoreError::git("调整终端大小失败", e))
    }

    /// End a shell (no error when it already ended)
    pub fn close(&self, id: u32) {
        let t = self.lock().remove(&id);
        if let Some(mut t) = t {
            t.output.update(|s| s.unlimited = true);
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
    let filter = parents.iter().map(|p| format!("ParentProcessId={p}")).collect::<Vec<_>>().join(" OR ");
    let script = format!("Get-CimInstance Win32_Process -Filter '{filter}' | ForEach-Object {{ \"$($_.ParentProcessId) $($_.Name)\" }}");
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    crate::git_cli::hide_console(&mut cmd);
    let Ok(out) = cmd.output() else { return Vec::new() };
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

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows: rows.max(2), cols: cols.max(10), pixel_width: 0, pixel_height: 0 }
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

    /// A terminal in a temporary folder, passing its events to a channel
    #[cfg(unix)]
    fn open(dir: &Path) -> (Arc<Terminals>, u32, mpsc::Receiver<TermEvent>) {
        let terms = Arc::new(Terminals::default());
        let (tx, rx) = mpsc::channel();
        let id = terms.open(dir, 80, 24, move |e| tx.send(e).is_ok()).unwrap();
        (terms, id, rx)
    }

    /// Whether `sleep` shows as running (or not) in the terminal within 15 seconds
    #[cfg(unix)]
    fn sleeping(terms: &Terminals, id: u32, want: bool) -> bool {
        (0..150).any(|_| {
            let is = terms.busy().iter().any(|b| b.id == id && b.name == "sleep") == want;
            if !is {
                std::thread::sleep(Duration::from_millis(100));
            }
            is
        })
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_runs_in_the_folder_and_reports_its_exit() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let (terms, id, rx) = open(&dir);
        terms.resize(id, 100, 30).unwrap();
        // At the prompt it isn't busy; while `sleep` runs it is
        terms.write(id, "sleep 2\n").unwrap();
        assert!(sleeping(&terms, id, true), "sleep never showed as busy");
        assert!(sleeping(&terms, id, false), "still busy after sleep ended");
        terms.write(id, "pwd; exit 3\n").unwrap();
        let mut out = String::new();
        let mut code = None;
        while let Ok(e) = rx.recv_timeout(Duration::from_secs(20)) {
            match e {
                TermEvent::Data { data, size } => {
                    terms.ack(id, size);
                    out.push_str(&data);
                }
                TermEvent::Exit { code: c } => {
                    code = c;
                    break;
                }
            }
        }
        assert!(out.contains(dir.to_str().unwrap()), "{out}");
        assert_eq!(code, Some(3));
        assert!(terms.write(id, "x").is_err());
    }

    /// Pasting more than the pseudo terminal holds while the program isn't reading: nothing waits for it, and the
    /// terminal can still be closed
    #[cfg(unix)]
    #[test]
    fn a_paste_nobody_reads_blocks_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let (terms, id, rx) = open(tmp.path());
        terms.write(id, "sleep 30\n").unwrap();
        assert!(sleeping(&terms, id, true), "sleep never showed as busy");
        let start = std::time::Instant::now();
        terms.write(id, &"# a pasted line\n".repeat(5000)).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(terms.busy().len(), 1);
        terms.close(id);
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        let end = std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(10)).ok()).any(|e| matches!(e, TermEvent::Exit { .. }));
        assert!(end, "no end reported");
    }

    /// Endless output with nobody acknowledging it stops near the limit, and goes on after an ack
    #[test]
    fn output_waits_for_the_receiver() {
        struct Endless(Arc<AtomicU32>);
        impl Read for Endless {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = buf.len().min(1024);
                buf[..n].fill(b'y');
                self.0.fetch_add(n as u32, Ordering::SeqCst);
                Ok(n)
            }
        }
        let (read, sent) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let output = Arc::new(Output::default());
        let (o, r) = (Arc::clone(&output), Arc::clone(&read));
        std::thread::spawn(move || o.fill(Endless(r)));
        let (o, n) = (Arc::clone(&output), Arc::clone(&sent));
        std::thread::spawn(move || {
            o.send_all(|e| {
                if let TermEvent::Data { size, .. } = e {
                    n.fetch_add(size as u32, Ordering::SeqCst);
                }
                // Stop the threads once the test is over
                n.load(Ordering::SeqCst) < 100 * MAX_BEHIND as u32
            })
        });
        std::thread::sleep(Duration::from_millis(500));
        let first = read.load(Ordering::SeqCst) as usize;
        assert!((MAX_BEHIND..MAX_BEHIND + 4096).contains(&first), "{first}");
        output.update(|s| s.unshown = 0);
        std::thread::sleep(Duration::from_millis(500));
        let second = read.load(Ordering::SeqCst) as usize;
        assert!((2 * MAX_BEHIND - 4096..=2 * MAX_BEHIND + 4096).contains(&second), "{second}");
    }
}
