//! Detecting system Git.
//!
//! The installer doesn't bundle Git; users install it themselves (spec §2.3, §15).
//! Detected at startup; the frontend shows a notice when it's missing or older than 2.30.

use std::process::Command;

use crate::model::GitInfo;

pub const MIN_GIT_VERSION: (u32, u32) = (2, 30);

/// A local git command running longer than this is ended. Generous: hooks run inside commit, and large repositories are slow.
const LOCAL_LIMIT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

pub fn check() -> GitInfo {
    let min_version = format!("{}.{}", MIN_GIT_VERSION.0, MIN_GIT_VERSION.1);
    let mut cmd = Command::new("git");
    cmd.arg("--version");
    hide_console(&mut cmd);
    let Ok(out) = cmd.output() else {
        return GitInfo { found: false, version: None, ok: false, min_version };
    };
    if !out.status.success() {
        return GitInfo { found: false, version: None, ok: false, min_version };
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let version = parse_version(&text);
    let ok = version
        .as_deref()
        .and_then(major_minor)
        .is_some_and(|v| v >= MIN_GIT_VERSION);
    GitInfo { found: true, version, ok, min_version }
}

/// `git version 2.45.1.windows.1` → `2.45.1.windows.1`
fn parse_version(text: &str) -> Option<String> {
    text.trim().strip_prefix("git version ").map(|s| s.split_whitespace().next().unwrap_or(s).to_string())
}

fn major_minor(v: &str) -> Option<(u32, u32)> {
    let mut it = v.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next()?.parse().ok()?;
    Some((major, minor))
}

/// Don't pop up a black console window when running command-line programs on Windows.
#[cfg(windows)]
pub(crate) fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(crate) fn hide_console(_cmd: &mut Command) {}

/// Run system git in the repository directory and return stdout. On failure returns `GIT_FAILED` with stderr in `detail.stderr`.
pub fn run(dir: &std::path::Path, args: &[&str], stdin: Option<&str>) -> crate::Result<String> {
    run_env(dir, args, stdin, &[])
}

/// Same as [`run`], also setting some environment variables (e.g. `GIT_SEQUENCE_EDITOR` for interactive rebase).
pub fn run_env(dir: &std::path::Path, args: &[&str], stdin: Option<&str>, envs: &[(&str, &str)]) -> crate::Result<String> {
    run_bytes(dir, args, stdin.map(str::as_bytes), envs)
}

/// Same as [`run_env`], accepting raw bytes on stdin (e.g. for `git hash-object --stdin`).
pub(crate) fn run_bytes(dir: &std::path::Path, args: &[&str], stdin: Option<&[u8]>, envs: &[(&str, &str)]) -> crate::Result<String> {
    run_raw(dir, args, stdin, envs).map(|b| String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// A path as a pathspec that matches only that path: `[`, `*`, `?` and a leading `:` mean nothing special.
/// (Not the `--literal-pathspecs` option: git passes that on to hooks, whose own patterns would stop working.)
pub(crate) fn literal(path: &str) -> String {
    format!(":(literal){path}")
}

/// Paths as the content of a `--pathspec-from-file` file with `--pathspec-file-nul`, each matching only itself
pub(crate) fn pathspec_file(paths: &[&str]) -> String {
    paths.iter().map(|p| literal(p) + "\0").collect()
}

/// Run a command on these paths and nothing else, handing them over on stdin: a command line holds only about
/// 32,000 characters on Windows. For commands that know `--pathspec-from-file` (add, commit, reset, restore, rm…).
pub(crate) fn run_paths(dir: &std::path::Path, args: &[&str], paths: &[&str], envs: &[(&str, &str)]) -> crate::Result<String> {
    let mut a = args.to_vec();
    a.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
    run_env(dir, &a, Some(&pathspec_file(paths)), envs)
}

/// Same as [`run_bytes`], returning stdout as it is: patches and file content may not be UTF-8
pub(crate) fn run_raw(dir: &std::path::Path, args: &[&str], stdin: Option<&[u8]>, envs: &[(&str, &str)]) -> crate::Result<Vec<u8>> {
    use std::io::Write;
    use std::process::Stdio;

    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(dir)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Never open an editor or credential prompt; interactive steps are handled by the UI.
        // Force English diagnostic messages so parsers and error classifiers work on localized systems.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("LC_MESSAGES", "C")
        .env("LANGUAGE", "C");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    hide_console(&mut cmd);
    crate::proc::own_group(&mut cmd);
    let timer = crate::console::Timer::start();
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound && dir.is_dir() {
            crate::CoreError::new(crate::ErrorCode::GitMissing, "没有找到 Git，请先安装").with_detail(serde_json::json!({ "source": e.to_string() }))
        } else {
            crate::CoreError::git("启动 Git 失败", e)
        }
    })?;
    // Write stdin on a scoped thread concurrently with draining stdout/stderr so large inputs never deadlock on small OS pipe buffers.
    let child_stdin = child.stdin.take();
    let (write_res, out_res) = std::thread::scope(|sc| {
        let wh = stdin.zip(child_stdin).map(|(input, mut s)| {
            sc.spawn(move || {
                let r = s.write_all(input);
                drop(s);
                r
            })
        });
        let out = crate::proc::output_within(child, LOCAL_LIMIT);
        let wr = wh.map(|h| h.join().unwrap_or(Ok(())));
        (wr, out)
    });
    let Some(out) = out_res.map_err(|e| crate::CoreError::git("等待 git 结束失败", e))? else {
        timer.done(args, "", "（超过 30 分钟没有结束，已停止）", false);
        return Err(crate::CoreError::new(crate::ErrorCode::GitFailed, "Git 超过 30 分钟没有结束，已停止"));
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr_raw = String::from_utf8_lossy(&out.stderr);
    timer.done(args, &stdout, &stderr_raw, out.status.success());
    if out.status.success() {
        if let Some(Err(e)) = write_res
            && e.kind() != std::io::ErrorKind::BrokenPipe
        {
            return Err(crate::CoreError::git("向 git 传递输入失败", e));
        }
        Ok(out.stdout)
    } else {
        let stderr = crate::console::mask(stderr_raw.trim());
        let stdout = crate::console::mask(&stdout);
        let masked_args: Vec<String> = args.iter().map(|a| crate::console::mask(a)).collect();
        let first = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("git 命令失败").to_string();
        Err(crate::CoreError::new(crate::ErrorCode::GitFailed, first).with_detail(serde_json::json!({
            "args": masked_args,
            "stderr": stderr,
            "stdout": stdout,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(parse_version("git version 2.55.0\n").as_deref(), Some("2.55.0"));
        assert_eq!(parse_version("git version 2.39.3 (Apple Git-146)").as_deref(), Some("2.39.3"));
        assert_eq!(parse_version("git version 2.45.1.windows.1").as_deref(), Some("2.45.1.windows.1"));
        assert_eq!(major_minor("2.45.1.windows.1"), Some((2, 45)));
        assert!(major_minor("2.29.0").unwrap() < MIN_GIT_VERSION);
        assert!(major_minor("3.0").unwrap() >= MIN_GIT_VERSION);
    }
}
