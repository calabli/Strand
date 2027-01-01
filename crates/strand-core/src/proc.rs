//! Child processes: ending them together with what they started, and never waiting on them forever.

use std::io::Read;
use std::process::{Child, Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Start the child in a process group of its own, so [`kill_tree`] reaches its grandchildren too (Windows finds them itself)
pub(crate) fn own_group(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

fn kill_pid_tree(pid: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill").args(["-KILL", "--", &format!("-{pid}")]).status();
    }
    #[cfg(windows)]
    {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &pid.to_string()]);
        crate::git_cli::hide_console(&mut c);
        let _ = c.output();
    }
}

/// End a child started with [`own_group`] and everything it started
pub(crate) fn kill_tree(child: &mut Child) {
    kill_pid_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// [`Child::wait_with_output`] with a limit; `Ok(None)` when the child was ended for running past it
pub(crate) fn output_within(child: Child, limit: Duration) -> std::io::Result<Option<Output>> {
    let pid = child.id();
    let (done, waiting) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|s| {
        let watch = s.spawn(move || {
            let late = waiting.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
            if late {
                kill_pid_tree(pid);
            }
            late
        });
        let out = child.wait_with_output();
        drop(done);
        let late = watch.join().unwrap_or(false);
        out.map(|o| (!late || o.status.success()).then_some(o))
    })
}

/// A pipe being read on a thread of its own
pub(crate) struct Drain {
    buf: Arc<Mutex<Vec<u8>>>,
    reader: std::thread::JoinHandle<()>,
}

/// Read `pipe` to its end, keeping the first `cap` bytes; `on_data` runs whenever something arrives
pub(crate) fn drain(mut pipe: impl Read + Send + 'static, cap: usize, on_data: impl Fn() + Send + 'static) -> Drain {
    let buf: Arc<Mutex<Vec<u8>>> = Arc::default();
    let kept = buf.clone();
    let reader = std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            on_data();
            let mut b = kept.lock().unwrap_or_else(|e| e.into_inner());
            let room = cap.saturating_sub(b.len()).min(n);
            b.extend_from_slice(&chunk[..room]);
        }
    });
    Drain { buf, reader }
}

impl Drain {
    /// What arrived. A process left running in the background can hold the pipe open: don't wait for it past `wait`.
    pub(crate) fn finish(self, wait: Duration) -> Vec<u8> {
        join_within(&self.reader, wait);
        std::mem::take(&mut *self.buf.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Wait for a reader thread to finish, but no longer than `wait`
pub(crate) fn join_within<T>(thread: &std::thread::JoinHandle<T>, wait: Duration) {
    let end = Instant::now() + wait;
    while !thread.is_finished() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
}
