//! Searching by content:
//! - `commit_change_matches`: when searching the log by changes, which files in the selected commit have matching changed lines (the commit detail lists only those and the diff highlights them);
//! - `project_search`: full-text search in project files (`git grep`), in the worktree (including untracked files not ignored) or at a revision.

use std::path::Path;

use serde::Serialize;

use crate::error::{CoreError, ErrorCode, Result};
use crate::git_cli;
use crate::repo::Session;

/// Maximum matches a project search returns; maximum per file
pub const MAX_HITS: usize = 2000;
pub const MAX_PER_FILE: usize = 100;
/// When a line is too long, keep only this many characters around the match
const MAX_LINE: usize = 300;

/// A file in a commit whose changed lines match
#[derive(Debug, Clone, Serialize)]
pub struct ChangeMatch {
    pub path: String,
    /// Number of matching changed lines (added plus deleted)
    pub lines: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub line: u32,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchFile {
    pub path: String,
    pub hits: Vec<SearchHit>,
    /// This file has more than MAX_PER_FILE matches; the rest aren't listed
    pub more: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectSearch {
    pub files: Vec<SearchFile>,
    /// Total matches (listed)
    pub total: usize,
    /// Over MAX_HITS, not all listed
    pub truncated: bool,
}

/// Turn search text into a regex (prefixing (?i) when case-insensitive); INVALID_REGEX when invalid
pub fn search_regex(text: &str, regex: bool, case_sensitive: bool) -> Result<regex::Regex> {
    let p = if regex { text.to_string() } else { regex::escape(text) };
    regex::RegexBuilder::new(&p)
        .case_insensitive(!case_sensitive)
        .size_limit(1 << 22)
        .build()
        .map_err(|e| CoreError::new(ErrorCode::InvalidRegex, "正则表达式写得不对").with_detail(serde_json::json!({ "source": e.to_string() })))
}

impl Session {
    /// Files in this commit (relative to its first parent) whose changed lines (added or deleted) match, sorted by path
    pub fn commit_change_matches(&self, id: &str, text: &str, regex: bool, case_sensitive: bool) -> Result<Vec<ChangeMatch>> {
        let re = search_regex(text, regex, case_sensitive)?;
        let repo = self.git2()?;
        let oid = git2::Oid::from_str(id).map_err(|_| CoreError::new(ErrorCode::NotFound, "提交不存在"))?;
        let c = repo.find_commit(oid).map_err(|_| CoreError::new(ErrorCode::NotFound, "提交不存在"))?;
        let tree = c.tree().map_err(|e| CoreError::git("读取提交内容失败", e))?;
        let parent = c.parent(0).ok().and_then(|p| p.tree().ok());
        let diff = repo.diff_tree_to_tree(parent.as_ref(), Some(&tree), None).map_err(|e| CoreError::git("读取提交差异失败", e))?;
        let mut out: Vec<ChangeMatch> = Vec::new();
        diff.foreach(
            &mut |_, _| true,
            None,
            None,
            Some(&mut |delta, _hunk, line| {
                if matches!(line.origin(), '+' | '-') && re.is_match(&String::from_utf8_lossy(line.content())) {
                    let path = delta.new_file().path().or(delta.old_file().path()).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                    match out.last_mut() {
                        Some(m) if m.path == path => m.lines += 1,
                        _ => out.push(ChangeMatch { path, lines: 1 }),
                    }
                }
                true
            }),
        )
        .map_err(|e| CoreError::git("读取提交差异失败", e))?;
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }
}

/// Cap raw `git grep` stdout to prevent OOM on huge matches
const MAX_GREP_BYTES: usize = 16 << 20;

/// Full-text search in project files (`git grep`). With `rev` empty, search the worktree (tracked plus untracked files not ignored), otherwise that revision.
/// Binary files are skipped. Needs no Session: the command layer runs it in the background without holding the repository.
pub fn project_search(dir: &Path, text: &str, regex: bool, case_sensitive: bool, rev: Option<&str>) -> Result<ProjectSearch> {
    if text.is_empty() {
        return Ok(ProjectSearch { files: Vec::new(), total: 0, truncated: false });
    }
    // Check with Rust's regex first so an invalid one gets a consistent message (git's -P syntax is mostly the same)
    let re = search_regex(text, regex, case_sensitive)?;
    // Validate and resolve `rev` to an object id before passing it to `git grep` so a `-`-prefixed string can never inject flags (e.g. --open-files-in-pager)
    let resolved = match rev {
        Some(r) => {
            if r.is_empty() || r.starts_with('-') {
                return Err(CoreError::new(ErrorCode::InvalidRange, format!("版本不对：{r}")));
            }
            let spec = format!("{r}^{{tree}}");
            let oid = git_cli::run(dir, &["rev-parse", "--verify", "-q", "--end-of-options", &spec], None)
                .map_err(|_| CoreError::new(ErrorCode::NotFound, format!("找不到 {r}")))?;
            let oid = oid.trim().to_string();
            if oid.is_empty() || oid.starts_with('-') {
                return Err(CoreError::new(ErrorCode::NotFound, format!("找不到 {r}")));
            }
            Some(oid)
        }
        None => None,
    };
    let mut args: Vec<&str> = vec!["grep", "-n", "-z", "-I", "--no-color", "--full-name"];
    if !case_sensitive {
        args.push("-i");
    }
    args.push(if regex { "-P" } else { "-F" });
    args.push("-e");
    args.push(text);
    match resolved.as_deref() {
        Some(r) => {
            args.push("--end-of-options");
            args.push(r);
            args.push("--");
        }
        None => {
            args.push("--untracked");
            args.push("--");
        }
    }
    let mut res = grep(dir, &args)?;
    if res.is_none() && regex {
        // Fall back to -E (POSIX extended regex) when -P isn't available (git built without PCRE)
        let alt: Vec<&str> = args.iter().map(|a| if *a == "-P" { "-E" } else { a }).collect();
        res = grep(dir, &alt)?;
    }
    let (out, cap_hit) = res.unwrap_or_default();
    let prefix = resolved.as_deref().map(|r| format!("{r}:"));
    let mut files: Vec<SearchFile> = Vec::new();
    let mut total = 0;
    let mut truncated = cap_hit;
    for rec in out.split('\n').filter(|r| !r.is_empty()) {
        let mut parts = rec.splitn(3, '\0');
        let (Some(path), Some(line), Some(body)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let path = prefix.as_deref().and_then(|p| path.strip_prefix(p)).unwrap_or(path);
        let Ok(line) = line.parse::<u32>() else { continue };
        if total >= MAX_HITS {
            truncated = true;
            break;
        }
        let f = match files.last_mut() {
            Some(f) if f.path == path => f,
            _ => {
                files.push(SearchFile { path: path.to_string(), hits: Vec::new(), more: false });
                files.last_mut().expect("刚放进去")
            }
        };
        if f.hits.len() >= MAX_PER_FILE {
            f.more = true;
            continue;
        }
        f.hits.push(SearchHit { line, text: clip(body.trim_end_matches('\r'), &re) });
        total += 1;
    }
    Ok(ProjectSearch { files, total, truncated })
}

/// Run git grep once: `(output, capped)` on matches, empty string with no matches; None when `-P` isn't supported
fn grep(dir: &Path, args: &[&str]) -> Result<Option<(String, bool)>> {
    use std::io::Read;
    use std::process::Stdio;
    let mut cmd = std::process::Command::new("git");
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_MESSAGES", "C")
        .env("LANGUAGE", "C");
    git_cli::hide_console(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::new(ErrorCode::GitMissing, "没有找到 Git，请先安装").with_detail(serde_json::json!({ "source": e.to_string() })))?;
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let (buf, capped, err_bytes) = std::thread::scope(|sc| {
        let eh = sc.spawn(move || {
            let mut b = Vec::new();
            if let Some(s) = stderr.as_mut() {
                let _ = s.take(64 << 10).read_to_end(&mut b);
                let _ = std::io::copy(s, &mut std::io::sink());
            }
            b
        });
        let mut b = Vec::new();
        let mut capped = false;
        if let Some(s) = stdout.as_mut() {
            let _ = s.take((MAX_GREP_BYTES + 1) as u64).read_to_end(&mut b);
            if b.len() > MAX_GREP_BYTES {
                capped = true;
                b.truncate(MAX_GREP_BYTES);
                let _ = child.kill();
            }
        }
        drop(stdout);
        let status = child.wait();
        let err = eh.join().unwrap_or_default();
        ((b, status), capped, err)
    });
    let (mut bytes, status) = buf;
    if capped {
        if let Some(nl) = bytes.iter().rposition(|&c| c == b'\n') {
            bytes.truncate(nl);
        }
        return Ok(Some((String::from_utf8_lossy(&bytes).into_owned(), true)));
    }
    let status = status.map_err(|e| CoreError::git("搜索失败", e))?;
    match status.code() {
        Some(0) => Ok(Some((String::from_utf8_lossy(&bytes).into_owned(), false))),
        // No matches
        Some(1) => Ok(Some((String::new(), false))),
        _ => {
            let err = String::from_utf8_lossy(&err_bytes).trim().to_string();
            if args.contains(&"-P") && (err.contains("PCRE") || err.contains("perl")) {
                return Ok(None);
            }
            Err(CoreError::new(ErrorCode::GitFailed, "搜索失败").with_detail(serde_json::json!({ "stderr": err })))
        }
    }
}

/// Keep only a stretch around the match on very long lines
fn clip(line: &str, re: &regex::Regex) -> String {
    if line.chars().count() <= MAX_LINE {
        return line.to_string();
    }
    let at = re.find(line).map(|m| m.start()).unwrap_or(0);
    let start = line[..at].char_indices().rev().nth(MAX_LINE / 3).map(|(i, _)| i).unwrap_or(0);
    let s: String = line[start..].chars().take(MAX_LINE).collect();
    format!("{}{s}…", if start > 0 { "…" } else { "" })
}
