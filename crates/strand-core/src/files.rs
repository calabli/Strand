//! Writing and reading files so that a crash or a full disk never leaves half a file, and a damaged one isn't overwritten.

use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{CoreError, ErrorCode, Result};

/// Replace `path` with `data`: written to a temporary file beside it, synced, then renamed over it. The permissions of the
/// file being replaced are kept, and a symbolic link stays a link (its target is replaced).
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let target = if path.is_symlink() { std::fs::canonicalize(path)? } else { path.to_path_buf() };
    let mut name = target.file_name().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?.to_os_string();
    name.push(format!(".strand-tmp-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let tmp = target.with_file_name(name);
    let written = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        if let Ok(m) = std::fs::metadata(&target) {
            f.set_permissions(m.permissions())?;
        }
        f.sync_all()?;
        drop(f);
        // On Windows an editor or antivirus can hold the target for a moment
        let mut tries = 0;
        loop {
            match std::fs::rename(&tmp, &target) {
                Err(e) if cfg!(windows) && e.kind() == io::ErrorKind::PermissionDenied && tries < 10 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                r => return r,
            }
        }
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Read one of Strand's JSON files. Only a file that doesn't exist reads as empty: one that can't be read or parsed is an
/// error, so the next save doesn't overwrite it. A damaged file is also copied aside.
pub(crate) fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path, what: &str) -> Result<T> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(CoreError::git(format!("读取{what}失败"), e)),
    };
    serde_json::from_slice(&bytes).map_err(|e| {
        let copy = backup(path, &bytes);
        CoreError::new(ErrorCode::GitFailed, format!("{what}文件损坏了，没有改动它：{}", path.display()))
            .with_detail(serde_json::json!({ "source": e.to_string(), "copy": copy }))
    })
}

/// Copy a damaged file aside, under a name that depends on its content so reading it again doesn't pile up copies
pub(crate) fn backup(path: &Path, bytes: &[u8]) -> Option<String> {
    let id = git2::Oid::hash_object(git2::ObjectType::Blob, bytes).ok()?.to_string();
    let copy = path.with_extension(format!("corrupt-{}", &id[..8]));
    if !copy.exists() {
        write_atomic(&copy, bytes).ok()?;
    }
    Some(copy.display().to_string())
}
