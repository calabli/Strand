//! Locks between processes (every Strand window is its own process), using the operating system's file locks.
//!
//! A lock lasts as long as its [`FileLock`] and the system releases it when the process ends, even in a crash, so there
//! is nothing to renew and no leftover to recognize. The lock file itself stays: deleting it would let one process lock
//! the deleted file while another locks the new one.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// Holds a lock until dropped
#[derive(Debug)]
pub struct FileLock {
    file: File,
}

impl Drop for FileLock {
    /// Unlock rather than only close the file: a process being started at this moment (a git command, say) briefly has the
    /// file open too, and the lock would last until it closes it
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// Take the lock on `path` (created if needed) without waiting; `Ok(None)` when someone else holds it
pub fn try_lock(path: &Path) -> io::Result<Option<FileLock>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(FileLock { file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Take the lock, waiting up to `wait` for another holder; `Ok(None)` when it's still held then
pub fn lock_within(path: &Path, wait: Duration) -> io::Result<Option<FileLock>> {
    let end = Instant::now() + wait;
    loop {
        if let Some(l) = try_lock(path)? {
            return Ok(Some(l));
        }
        if Instant::now() >= end {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn one_holder_at_a_time_and_free_after_drop() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("sub/x.lock");
        let first = try_lock(&f).unwrap().expect("free");
        assert!(try_lock(&f).unwrap().is_none());
        assert!(lock_within(&f, Duration::from_millis(30)).unwrap().is_none());
        drop(first);
        assert!(try_lock(&f).unwrap().is_some());
    }

    /// As when a process started meanwhile has inherited the file
    #[test]
    fn free_after_drop_even_if_open_elsewhere() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("x.lock");
        let lock = try_lock(&f).unwrap().expect("free");
        let _inherited = lock.file.try_clone().unwrap();
        drop(lock);
        assert!(try_lock(&f).unwrap().is_some());
    }

    /// Many asking at the same moment, with and without a file left by an earlier version or a crash
    #[test]
    fn only_one_wins_a_race() {
        let d = tempfile::tempdir().unwrap();
        for round in 0..200 {
            let f = d.path().join(format!("{round}.lock"));
            if round % 2 == 0 {
                std::fs::write(&f, r#"{"owner":"1-a.json","seen":100}"#).unwrap();
            }
            let (start, end, won) = (Barrier::new(4), Barrier::new(4), AtomicUsize::new(0));
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| {
                        start.wait();
                        let l = try_lock(&f).unwrap();
                        won.fetch_add(l.is_some() as usize, Ordering::SeqCst);
                        // Keep it until everyone has tried
                        end.wait();
                    });
                }
            });
            assert_eq!(won.load(Ordering::SeqCst), 1, "round {round}");
        }
    }
}
