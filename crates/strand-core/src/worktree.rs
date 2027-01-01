//! Worktree: status, worktree diffs, creating commits (spec §4).

use crate::error::{CoreError, ErrorCode, Result};
use crate::model::{FileDiff, RepoMode, Selection, WorktreeStatus};
use crate::{diff, git_cli, Session};

impl Session {
    /// Changes to tracked files relative to HEAD, plus untracked files.
    ///
    /// Must be fast on large worktrees (spec §15: file changes show in the commit panel within 300 ms):
    /// first use system `git status` to find changed and untracked files (multi-threaded, and it writes stale file stats back to the index;
    /// libgit2 doesn't, so after timestamps change every file is read every time, 6 s for 50k files);
    /// then use libgit2 only on those changed files to count lines and detect renames. Falls back to libgit2 for everything when `git status` fails.
    pub fn status(&self) -> Result<WorktreeStatus> {
        if let Some((at, st)) = self.status_cache.lock().ok().and_then(|mut c| c.take())
            && at.elapsed() < std::time::Duration::from_secs(2)
        {
            return Ok(st);
        }
        status_at(self.path(), None)
    }

    /// A file's worktree content diffed against HEAD. Untracked files show as fully added.
    pub fn diff_worktree(&self, path: &str, ignore_ws: bool, context: u32) -> Result<FileDiff> {
        let repo = self.git2()?;
        let head = head_tree(&repo);
        let mut opts = git2::DiffOptions::new();
        opts.pathspec(path)
            .disable_pathspec_match(true)
            .include_untracked(true)
            .show_untracked_content(true)
            .recurse_untracked_dirs(true)
            .ignore_whitespace(ignore_ws)
            .context_lines(context);
        let d = repo
            .diff_tree_to_workdir_with_index(head.as_ref(), Some(&mut opts))
            .map_err(|e| CoreError::git("读取差异失败", e))?;
        // Before diffing, so content changing meanwhile gives a stamp that no longer matches
        let stamp = self.content_stamp(&repo, path);
        let mut file = diff::first_file_lfs(&repo, &d, path, context)?;
        file.stamp = Some(stamp);
        Ok(file)
    }

    /// The committed and the worktree content of a file, as one id
    fn content_stamp(&self, repo: &git2::Repository, path: &str) -> String {
        let head = head_tree(repo).and_then(|t| t.get_path(std::path::Path::new(path)).ok()).map(|e| e.id().to_string()).unwrap_or_default();
        let work = git2::Oid::hash_file(git2::ObjectType::Blob, self.path().join(path)).map(|o| o.to_string()).unwrap_or_default();
        format!("{head}:{work}")
    }

    /// Create a commit from the checked files and return the new commit's id.
    ///
    /// Calls system `git commit --only`: commits only these paths' worktree content regardless of what's staged,
    /// and runs hooks, signing and line-ending conversion as usual. Call `reload` afterwards to refresh the log.
    pub fn commit_create(&self, message: &str, selection: &Selection, sign_off: bool, author: Option<&str>) -> Result<String> {
        self.commit_create_with(message, selection, sign_off, author, false)
    }

    /// [`commit_create`](Self::commit_create) with `no_verify`: skip the pre-commit and commit-msg hooks (`--no-verify`).
    /// When a hook stops the commit, the error is `HOOK_FAILED` with the hook's output.
    pub fn commit_create_with(&self, message: &str, selection: &Selection, sign_off: bool, author: Option<&str>, no_verify: bool) -> Result<String> {
        let author = author.map(str::trim).filter(|a| !a.is_empty());
        if let Some(a) = author {
            crate::compose::check_ident(a)?;
        }
        if self.state()?.state != RepoMode::Normal {
            return Err(CoreError::new(ErrorCode::MergeInProgress, "合并还没完成，先解决冲突或中止拉取"));
        }
        if message.lines().next().map(str::trim).unwrap_or("").is_empty() {
            return Err(CoreError::new(ErrorCode::EmptyMessage, "先写一句提交说明"));
        }
        if selection.files.iter().any(|f| !f.whole) {
            return self.commit_partial(Some(message), selection, sign_off, author, false, no_verify);
        }
        let mut paths: Vec<&str> = Vec::new();
        for f in &selection.files {
            paths.push(&f.path);
            if let Some(old) = &f.old_path {
                paths.push(old);
            }
        }
        if paths.is_empty() {
            return Err(CoreError::new(ErrorCode::NothingSelected, "至少勾选一个文件"));
        }
        let mut args = vec!["commit", "--only", "--quiet", "--file=-"];
        if sign_off {
            args.push("--signoff");
        }
        if no_verify {
            args.push("--no-verify");
        }
        let author_arg = author.map(|a| format!("--author={a}"));
        if let Some(a) = &author_arg {
            args.push(a);
        }
        self.commit_paths(&args, &paths, Some(message)).map_err(|e| crate::hooks::explain_commit_error(self.path(), e))?;
        let id = git_cli::run(self.path(), &["rev-parse", "HEAD"], None)?;
        Ok(id.trim().to_string())
    }

    /// Amend the last commit (spec §4.5): fold the checked changes into it; a non-empty `message` replaces the original, an empty one keeps it.
    /// Returns `ALREADY_PUSHED` when the last commit was already pushed. With no files checked, only the message changes.
    pub fn commit_amend(&self, message: Option<&str>, selection: &Selection, sign_off: bool, author: Option<&str>) -> Result<String> {
        self.commit_amend_with(message, selection, sign_off, author, false)
    }

    /// [`commit_amend`](Self::commit_amend) with `no_verify`: skip the commit hooks
    pub fn commit_amend_with(&self, message: Option<&str>, selection: &Selection, sign_off: bool, author: Option<&str>, no_verify: bool) -> Result<String> {
        let author = author.map(str::trim).filter(|a| !a.is_empty());
        if let Some(a) = author {
            crate::compose::check_ident(a)?;
        }
        if self.state()?.state != RepoMode::Normal {
            return Err(CoreError::new(ErrorCode::MergeInProgress, "合并还没完成，先解决冲突或中止拉取"));
        }
        let head = self.git2()?.head().ok().and_then(|h| h.target()).ok_or_else(|| CoreError::new(ErrorCode::InvalidRange, "还没有提交，不能修订"))?;
        let cap = self.commit_caps(&head.to_string())?.reword;
        if !cap.ok {
            let why = cap.why.unwrap_or_default();
            let code = if why.contains("推送") { ErrorCode::AlreadyPushed } else { ErrorCode::InvalidRange };
            let msg = if code == ErrorCode::AlreadyPushed { "上一次提交已经推送，不能修订".to_string() } else { why };
            return Err(CoreError::new(code, msg));
        }
        let msg = message.filter(|m| !m.lines().next().unwrap_or("").trim().is_empty());
        if selection.files.is_empty() && msg.is_none() && author.is_none() {
            return Err(CoreError::new(ErrorCode::NothingSelected, "勾选要并入的文件，或者写一段新的说明"));
        }
        if selection.files.iter().any(|f| !f.whole) {
            return self.commit_partial(msg, selection, sign_off, author, true, no_verify);
        }
        let mut args = vec!["commit", "--amend", "--only", "--quiet"];
        args.push(if msg.is_some() { "--file=-" } else { "--no-edit" });
        if sign_off {
            args.push("--signoff");
        }
        if no_verify {
            args.push("--no-verify");
        }
        let author_arg = author.map(|a| format!("--author={a}"));
        if let Some(a) = &author_arg {
            args.push(a);
        }
        let mut paths: Vec<&str> = Vec::new();
        for f in &selection.files {
            paths.push(&f.path);
            if let Some(old) = &f.old_path {
                paths.push(old);
            }
        }
        self.commit_paths(&args, &paths, msg).map_err(|e| crate::hooks::explain_commit_error(self.path(), e))?;
        let id = git_cli::run(self.path(), &["rev-parse", "HEAD"], None)?;
        Ok(id.trim().to_string())
    }
}

/// A file name for scratch files in `.git/strand`, not used by another window or thread
pub(crate) fn scratch_name(what: &str) -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!("{what}-{}-{}", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

impl Session {
    /// `git commit` limited to these paths. They go through a file, as the message is on stdin.
    fn commit_paths(&self, args: &[&str], paths: &[&str], message: Option<&str>) -> Result<String> {
        if paths.is_empty() {
            return git_cli::run(self.path(), args, message);
        }
        let dir = self.strand_dir()?;
        let file = dir.join(scratch_name("commit-paths"));
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, git_cli::pathspec_file(paths))).map_err(|e| CoreError::git("准备提交失败", e))?;
        let from = format!("--pathspec-from-file={}", file.display());
        let mut a = args.to_vec();
        a.extend([from.as_str(), "--pathspec-file-nul"]);
        let r = git_cli::run(self.path(), &a, message);
        let _ = std::fs::remove_file(&file);
        r
    }

    /// The worktree's changes to these paths relative to HEAD, as a patch `git apply` can read back exactly: built the same
    /// way whatever the user's diff settings are, and as bytes, since files may not be UTF-8. The paths are staged in a
    /// scratch index (the real one is untouched), so any number of them works. Paths git doesn't track are left out
    /// unless `untracked`. Files outside a sparse checkout that are on disk all the same count too: `git add` would refuse
    /// them, and its `--sparse` is newer than the oldest Git supported, so sparse checkout is off for that one command.
    pub(crate) fn changes_patch(&self, paths: &[&str], untracked: bool) -> Result<Vec<u8>> {
        let repo = self.git2()?;
        let head = head_tree(&repo);
        let in_head = |p: &str| head.as_ref().is_some_and(|t| t.get_path(std::path::Path::new(p)).is_ok());
        let index = repo.index().map_err(|e| CoreError::git("读取索引失败", e))?;
        let known = |p: &str| untracked || index.get_path(std::path::Path::new(p), 0).is_some();
        // A path that is neither in HEAD nor on disk has nothing to add, and git would refuse it
        let paths: Vec<&str> = paths.iter().copied().filter(|p| in_head(p) || known(p) && self.path().join(p).symlink_metadata().is_ok()).collect();
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let dir = self.strand_dir()?;
        std::fs::create_dir_all(&dir).map_err(|e| CoreError::git("生成补丁失败", e))?;
        let tmp = dir.join(scratch_name("patch-index"));
        let tmp_str = tmp.to_string_lossy().into_owned();
        let env = [("GIT_INDEX_FILE", tmp_str.as_str())];
        let r = git_cli::run_env(self.path(), &["read-tree", "HEAD"], None, &env)
            .and_then(|_| git_cli::run_paths(self.path(), &["-c", "core.safecrlf=false", "-c", "core.sparseCheckout=false", "add", "-A", "-f"], &paths, &env))
            .and_then(|_| {
                let args = ["diff", "--cached", "--binary", "--no-color", "--no-ext-diff", "--no-textconv", "--submodule=short", "--src-prefix=a/", "--dst-prefix=b/", "HEAD"];
                git_cli::run_raw(self.path(), &args, None, &env)
            });
        let _ = std::fs::remove_file(&tmp);
        r
    }

    /// Some files commit only part of their lines: build the content to commit from HEAD in a temporary index and commit that;
    /// the real index and worktree are untouched (only the committed paths are synced to the new HEAD in the index), and unchecked lines stay in the worktree.
    /// `amend` true amends the last commit; an empty `message` keeps the original (amend only).
    fn commit_partial(&self, message: Option<&str>, selection: &Selection, sign_off: bool, author: Option<&str>, amend: bool, no_verify: bool) -> Result<String> {
        let repo = self.git2()?;
        let dir = repo.path().join("strand");
        std::fs::create_dir_all(&dir).map_err(|e| CoreError::git("准备提交失败", e))?;
        let tmp = dir.join(scratch_name("commit-index"));
        let _ = std::fs::remove_file(&tmp);
        let r = self.build_partial_index(&repo, &tmp, selection).and_then(|paths| {
            let idx = tmp.to_string_lossy().to_string();
            let mut args = vec!["commit", "--quiet"];
            if amend {
                args.push("--amend");
            }
            args.push(if message.is_some() { "--file=-" } else { "--no-edit" });
            if sign_off {
                args.push("--signoff");
            }
            if no_verify {
                args.push("--no-verify");
            }
            let author_arg = author.map(|a| format!("--author={a}"));
            if let Some(a) = &author_arg {
                args.push(a);
            }
            git_cli::run_env(self.path(), &args, message, &[("GIT_INDEX_FILE", idx.as_str())]).map_err(|e| crate::hooks::explain_commit_error(self.path(), e))?;
            // In the real index, align committed paths with the new HEAD; remaining changes of partially committed files stay in the worktree
            let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
            // The commit is made either way: a failure here only leaves the index showing the old content
            if let Err(e) = git_cli::run_paths(self.path(), &["reset", "--quiet"], &paths, &[]) {
                crate::console::note(&format!("提交成功了，但更新索引失败：{}", e.message));
            }
            let id = git_cli::run(self.path(), &["rev-parse", "HEAD"], None)?;
            Ok(id.trim().to_string())
        });
        let _ = std::fs::remove_file(&tmp);
        r
    }

    /// Temporary index: HEAD's content + whole-file checked changes + partially checked lines. Returns the paths involved.
    fn build_partial_index(&self, repo: &git2::Repository, tmp: &std::path::Path, selection: &Selection) -> Result<Vec<String>> {
        let err = |e: git2::Error| CoreError::git("准备提交失败", e);
        let handle = git2::Repository::open(repo.path()).map_err(err)?;
        let mut idx = git2::Index::open(tmp).map_err(err)?;
        if let Some(t) = head_tree(repo) {
            idx.read_tree(&t).map_err(err)?;
        }
        handle.set_index(&mut idx).map_err(err)?;
        let mut idx = handle.index().map_err(err)?;
        let mut paths = Vec::new();
        let whole: Vec<String> = selection
            .files
            .iter()
            .filter(|f| f.whole)
            .flat_map(|f| std::iter::once(f.path.clone()).chain(f.old_path.clone()))
            .collect();
        if !whole.is_empty() {
            // Whole files go in through `git add`, not libgit2: libgit2 doesn't run filter drivers from .gitattributes
            // (Git LFS stores a pointer, other clean filters rewrite content), so a big LFS file would be committed as is
            idx.write().map_err(err)?;
            let tmp_str = tmp.to_string_lossy().into_owned();
            let list: Vec<&str> = whole.iter().map(String::as_str).collect();
            git_cli::run_paths(self.path(), &["add", "-A"], &list, &[("GIT_INDEX_FILE", tmp_str.as_str())])?;
            idx.read(true).map_err(err)?;
            paths.extend(whole);
        }
        for f in selection.files.iter().filter(|f| !f.whole) {
            let content = self.partial_content(repo, &f.path, &f.lines)?;
            // Checked after reading: the lines were picked by position, so they only mean anything for the same content
            if f.stamp.as_ref().is_some_and(|s| *s != self.content_stamp(repo, &f.path)) {
                return Err(CoreError::new(ErrorCode::InvalidRange, format!("{} 已经变了，请重新勾选要提交的行", f.path)));
            }
            // Pipe through `git hash-object -w --stdin --path` so core.autocrlf and .gitattributes clean filters run identically to `git add`
            let path_arg = format!("--path={}", f.path);
            let oid_str = git_cli::run_bytes(self.path(), &["hash-object", "-w", "--stdin", &path_arg], Some(&content), &[])?;
            let id = git2::Oid::from_str(oid_str.trim()).map_err(err)?;
            let mode = idx.get_path(std::path::Path::new(&f.path), 0).map(|e| e.mode).unwrap_or(0o100644);
            let entry = git2::IndexEntry {
                ctime: git2::IndexTime::new(0, 0),
                mtime: git2::IndexTime::new(0, 0),
                dev: 0,
                ino: 0,
                mode,
                uid: 0,
                gid: 0,
                file_size: 0,
                id,
                flags: (f.path.len().min(0xfff)) as u16,
                flags_extended: 0,
                path: f.path.as_bytes().to_vec(),
            };
            idx.add(&entry).map_err(err)?;
            paths.push(f.path.clone());
        }
        if paths.is_empty() {
            return Err(CoreError::new(ErrorCode::NothingSelected, "至少勾选一个文件"));
        }
        idx.write().map_err(err)?;
        Ok(paths)
    }

    /// File content with only the selected changed lines: start from HEAD's version, drop selected deleted lines and add selected added lines.
    /// Built from the original file's bytes, keeping line endings and whether the file ends with a newline.
    fn partial_content(&self, repo: &git2::Repository, path: &str, picked: &[crate::model::LineRef]) -> Result<Vec<u8>> {
        let diff = self.diff_worktree(path, false, 3)?;
        // The worktree holds the real content and the repository a pointer: lines can't be mapped between them
        if diff.lfs {
            return Err(CoreError::new(ErrorCode::InvalidRange, format!("{path} 是 Git LFS 文件，只能整个文件提交")));
        }
        if diff.binary {
            return Err(CoreError::new(ErrorCode::InvalidRange, format!("{path} 是二进制文件，只能整个文件提交")));
        }
        let changed = |h: usize, l: usize| picked.iter().any(|p| p.hunk as usize == h && p.line as usize == l);
        let any = diff.hunks.iter().enumerate().any(|(h, hk)| {
            hk.lines.iter().enumerate().any(|(l, x)| x.kind != crate::model::LineKind::Context && changed(h, l))
        });
        if !any {
            return Err(CoreError::new(ErrorCode::NothingSelected, format!("{path} 没有勾选任何改动行")));
        }
        let old: Vec<u8> = head_tree(repo)
            .and_then(|t| t.get_path(std::path::Path::new(path)).ok())
            .and_then(|e| repo.find_blob(e.id()).ok())
            .map(|b| b.content().to_vec())
            .ok_or_else(|| CoreError::new(ErrorCode::InvalidRange, format!("{path} 不是已修改的文件，只能整个文件提交")))?;
        let needs_new = diff.hunks.iter().enumerate().any(|(h, hk)| {
            hk.lines.iter().enumerate().any(|(l, x)| x.kind == crate::model::LineKind::Add && changed(h, l))
        });
        let new = if needs_new {
            let full = crate::file_history::inside_worktree(self.path(), path)?;
            let meta = std::fs::symlink_metadata(&full).map_err(|e| CoreError::git("读取文件失败", e))?;
            if !meta.is_file() {
                return Err(CoreError::new(ErrorCode::InvalidRange, format!("{path} 不是普通文件，只能整个文件提交")));
            }
            std::fs::read(&full).map_err(|e| CoreError::git("读取文件失败", e))?
        } else {
            Vec::new()
        };
        let old_lines: Vec<&[u8]> = old.split_inclusive(|&b| b == b'\n').collect();
        let new_lines: Vec<&[u8]> = new.split_inclusive(|&b| b == b'\n').collect();
        let stale = || CoreError::new(ErrorCode::InvalidRange, format!("{path} 已经变了，请重新勾选要提交的行"));
        let mut out: Vec<u8> = Vec::with_capacity(old.len());
        let mut next = 1usize; // Next HEAD line to copy
        let copy_to = |out: &mut Vec<u8>, next: &mut usize, upto: usize| -> Result<()> {
            while *next < upto {
                out.extend_from_slice(old_lines.get((*next).checked_sub(1).ok_or_else(stale)?).ok_or_else(stale)?);
                *next += 1;
            }
            Ok(())
        };
        for (h, hunk) in diff.hunks.iter().enumerate() {
            for (l, line) in hunk.lines.iter().enumerate() {
                match line.kind {
                    crate::model::LineKind::Context => {
                        let o = line.old_no.ok_or_else(stale)? as usize;
                        copy_to(&mut out, &mut next, o + 1)?;
                    }
                    crate::model::LineKind::Del => {
                        let o = line.old_no.ok_or_else(stale)? as usize;
                        copy_to(&mut out, &mut next, o)?;
                        if !changed(h, l) {
                            out.extend_from_slice(old_lines.get(o.checked_sub(1).ok_or_else(stale)?).ok_or_else(stale)?);
                        }
                        next = o + 1;
                    }
                    crate::model::LineKind::Add => {
                        if changed(h, l) {
                            let n = line.new_no.ok_or_else(stale)? as usize;
                            let mut bytes = new_lines.get(n.checked_sub(1).ok_or_else(stale)?).ok_or_else(stale)?.to_vec();
                            let nl: &[u8] = if old.windows(2).any(|w| w == b"\r\n") { b"\r\n" } else { b"\n" };
                            // When an added line follows an old line without a trailing newline, add the newline
                            if out.last().is_some_and(|&b| b != b'\n') {
                                out.extend_from_slice(nl);
                            }
                            if !bytes.ends_with(b"\n") && next <= old_lines.len() {
                                bytes.extend_from_slice(nl);
                            }
                            out.extend_from_slice(&bytes);
                        }
                    }
                }
            }
        }
        copy_to(&mut out, &mut next, old_lines.len() + 1)?;
        Ok(out)
    }

    /// Discard these files' changes and reset them to HEAD (spec §4.7 rollback, the discard icon on file rows in §4.1). Added files are deleted.
    pub fn changes_discard(&self, paths: &[String]) -> Result<()> {
        if self.state()?.state != RepoMode::Normal {
            return Err(CoreError::new(ErrorCode::MergeInProgress, "合并还没完成，先解决冲突或中止"));
        }
        if paths.is_empty() {
            return Err(CoreError::new(ErrorCode::NothingSelected, "至少勾选一个文件"));
        }
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        git_cli::run_paths(self.path(), &["restore", "--source=HEAD", "--staged", "--worktree"], &paths, &[]).map(|_| ())
    }

    /// Resolve a literal file or folder to the currently untracked paths Git can add.
    /// A trailing slash indicates a folder. Nested repositories aren't treated as files.
    pub fn untracked_paths(&self, path: &str) -> Result<Vec<String>> {
        crate::file_history::check_rel_path(path)?;
        let directory = path.ends_with('/');
        let listed = git_cli::run(self.path(), &["--literal-pathspecs", "ls-files", "--others", "--exclude-standard", "-z", "--", path], None)?;
        let paths: Vec<_> = listed.split_terminator('\0')
            .filter(|name| !name.ends_with('/') && if directory { name.starts_with(path) } else { *name == path })
            .map(str::to_owned).collect();
        if paths.is_empty() {
            return Err(CoreError::new(ErrorCode::NothingSelected, "没有可加入 Git 跟踪的文件"));
        }
        Ok(paths)
    }

    /// Stage only the explicit files discovered by `untracked_paths`, in one index update.
    pub fn add_untracked_paths(&self, paths: &[String]) -> Result<()> {
        if paths.is_empty() {
            return Err(CoreError::new(ErrorCode::NothingSelected, "没有可加入 Git 跟踪的文件"));
        }
        let input = paths.join("\0") + "\0";
        git_cli::run(self.path(), &["--literal-pathspecs", "add", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&input)).map(|_| ())
    }

    pub fn untracked_add(&self, path: &str) -> Result<()> {
        self.add_untracked_paths(&self.untracked_paths(path)?)
    }

    /// Append a literal, root-relative rule for a file or a folder to `.gitignore`.
    pub fn untracked_ignore(&self, path: &str) -> Result<()> {
        use std::io::{ErrorKind, Write};
        crate::file_history::check_rel_path(path)?;
        if path.contains(['\r', '\n', '\0']) {
            return Err(CoreError::new(ErrorCode::InvalidName, "这个路径不能写入 .gitignore"));
        }
        let f = self.path().join(".gitignore");
        let error = |e| CoreError::git("写入 .gitignore 失败", e);
        let meta = match f.symlink_metadata() {
            Ok(meta) if meta.is_file() && !meta.permissions().readonly() => Some(meta),
            Ok(_) => return Err(CoreError::new(ErrorCode::InvalidName, ".gitignore 必须是可写的普通文件")),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(error(e)),
        };
        let text = if meta.is_some() { std::fs::read(&f).map_err(error)? } else { Vec::new() };
        let mut line = String::from("/");
        for ch in path.chars() {
            if matches!(ch, '\\' | '*' | '?' | '[' | ']' | ' ' | '#' | '!') { line.push('\\'); }
            line.push(ch);
        }
        if text.split(|b| *b == b'\n').any(|l| l.strip_suffix(b"\r").unwrap_or(l) == line.as_bytes()) {
            return Ok(());
        }
        let ending: &[u8] = if text.windows(2).any(|pair| pair == b"\r\n") { b"\r\n" } else { b"\n" };
        let mut builder = tempfile::Builder::new();
        builder.prefix(".strand-ignore-");
        #[cfg(unix)]
        if meta.is_none() {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o666));
        }
        let mut pending = builder.tempfile_in(self.path()).map_err(error)?;
        pending.write_all(&text).map_err(error)?;
        if !text.is_empty() && !text.ends_with(b"\n") {
            pending.write_all(ending).map_err(error)?;
        }
        pending.write_all(line.as_bytes()).map_err(error)?;
        pending.write_all(ending).map_err(error)?;
        if let Some(meta) = meta {
            pending.as_file().set_permissions(meta.permissions()).map_err(error)?;
            if !f.symlink_metadata().is_ok_and(|m| m.is_file()) || std::fs::read(&f).ok().as_deref() != Some(&text) {
                return Err(CoreError::new(ErrorCode::StateDiverged, ".gitignore 已变化，请重试"));
            }
            pending.persist(&f).map_err(|e| error(e.error))?;
        } else {
            pending.persist_noclobber(&f).map_err(|e| error(e.error))?;
        }
        Ok(())
    }

    /// Untracked file: move to the system Trash (not deleted directly)
    pub fn untracked_delete(&self, path: &str) -> Result<()> {
        let full = crate::file_history::inside_worktree(self.path(), path)?;
        let root = self.path().canonicalize().map_err(|e| CoreError::git("找不到仓库文件夹", e))?;
        if full == root {
            return Err(CoreError::new(ErrorCode::InvalidRange, "路径不对"));
        }
        let fresh = status_at(self.path(), None)?;
        let norm = path.replace('\\', "/");
        if !fresh.untracked.iter().any(|u| u == &norm) {
            return Err(CoreError::new(ErrorCode::InvalidRange, "只能把未跟踪文件移到废纸篓"));
        }
        trash::delete(&full).map_err(|e| CoreError::git("移到废纸篓失败", e))?;
        self.invalidate_status_cache();
        Ok(())
    }

    /// Move every untracked (and not ignored) file to the trash at once; returns their paths
    pub fn untracked_delete_all(&self) -> Result<Vec<String>> {
        let untracked = status_at(self.path(), None)?.untracked;
        if untracked.is_empty() {
            return Ok(untracked);
        }
        let full: Vec<std::path::PathBuf> = untracked
            .iter()
            .map(|p| crate::file_history::inside_worktree(self.path(), p))
            .collect::<Result<_>>()?;
        trash::delete_all(&full).map_err(|e| CoreError::git("移到废纸篓失败", e))?;
        self.invalidate_status_cache();
        Ok(untracked)
    }
}

/// Worktree status (see [`Session::status`]). Doesn't borrow the session, so it can be computed alongside other work when a write finishes.
/// `git status --porcelain=v2 -z --untracked-files=all --no-renames`: both worktree status and op snapshots start from it (spec §15)
pub(crate) fn porcelain(path: &std::path::Path) -> Option<String> {
    git_cli::run(path, &["status", "--porcelain=v2", "-z", "--untracked-files=all", "--no-renames", "--ignore-submodules=none"], None).ok()
}

pub(crate) fn status_at(path: &std::path::Path, pre: Option<&str>) -> Result<WorktreeStatus> {
    let repo = git2::Repository::open(path).map_err(|e| CoreError::git("打开仓库失败", e))?;
    // Bare repositories have no worktree
    if repo.is_bare() {
        return Ok(WorktreeStatus { changes: Vec::new(), untracked: Vec::new() });
    }
    let quick = match pre {
        Some(out) => Some(parse_porcelain_v2(out)),
        None => porcelain(path).map(|out| parse_porcelain_v2(&out)),
    };
    let head = head_tree(&repo);
    let mut opts = git2::DiffOptions::new();
    opts.include_typechange(true);
    let untracked_from_cli = match &quick {
        Some((changed, untracked)) => {
            if changed.is_empty() {
                let mut untracked = untracked.clone();
                untracked.sort();
                return Ok(WorktreeStatus { changes: Vec::new(), untracked });
            }
            for p in changed {
                opts.pathspec(p);
            }
            opts.disable_pathspec_match(true);
            Some(untracked.clone())
        }
        None => {
            opts.include_untracked(true).recurse_untracked_dirs(true);
            None
        }
    };
    let mut d = repo
        .diff_tree_to_workdir_with_index(head.as_ref(), Some(&mut opts))
        .map_err(|e| CoreError::git("读取工作区状态失败", e))?;
    find_renames(&mut d)?;
    let mut untracked = Vec::new();
    let mut changes = diff::files(&d, &mut untracked)?;
    if let Some(u) = untracked_from_cli {
        untracked = u;
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    untracked.sort();
    Ok(WorktreeStatus { changes, untracked })
    }

/// Parse `git status --porcelain=v2 -z --no-renames`: returns (changed tracked paths, untracked paths).
/// Entries are NUL-separated; ordinary "1 XY sub mH mI mW hH hI path", conflicts "u XY sub m1 m2 m3 mW h1 h2 h3 path", untracked "? path".
fn parse_porcelain_v2(out: &str) -> (Vec<String>, Vec<String>) {
    let (mut changed, mut untracked) = (Vec::new(), Vec::new());
    for e in out.split('\0').filter(|e| !e.is_empty()) {
    match e.as_bytes()[0] {
        b'1' => {
            if let Some(p) = e.splitn(9, ' ').nth(8) {
                changed.push(p.to_string());
            }
        }
        b'u' => {
            if let Some(p) = e.splitn(11, ' ').nth(10) {
                changed.push(p.to_string());
            }
        }
        b'?' => {
            if let Some(p) = e.strip_prefix("? ") {
                untracked.push(p.to_string());
            }
        }
        _ => {}
    }
    }
    (changed, untracked)
}

fn head_tree(repo: &git2::Repository) -> Option<git2::Tree<'_>> {
    repo.head().ok().and_then(|h| h.peel_to_tree().ok())
}

pub(crate) fn find_renames(d: &mut git2::Diff<'_>) -> Result<()> {
    let mut fo = git2::DiffFindOptions::new();
    fo.renames(true);
    d.find_similar(Some(&mut fo)).map_err(|e| CoreError::git("识别重命名失败", e))
}
