//! Commit operations, blame, compare, files at a revision, search, rebase, reflog and the timeline.

use crate::*;

#[tauri::command]
pub(crate) async fn commit_caps(state: State<'_, AppState>, id: String) -> CmdResult<CommitCaps> {
    with_repo(&state, move |s| s.commit_caps(&id)).await
}

#[tauri::command]
pub(crate) async fn commit_cherry_pick(state: State<'_, AppState>, ids: Vec<String>) -> CmdResult<Written<()>> {
    let first = ids.first().cloned().unwrap_or_default();
    let n = ids.len();
    logged_op_by(&state, OpKind::Commit, move |s| if n == 1 { format!("拣选{}", title_of(s, &first)) } else { format!("拣选 {n} 个提交") }, move |s| {
        s.commit_cherry_pick(&ids)
    })
    .await
}

#[tauri::command]
pub(crate) async fn commit_revert(state: State<'_, AppState>, id: String) -> CmdResult<Written<()>> {
    let i = id.clone();
    logged_op_by(&state, OpKind::Commit, move |s| format!("还原{}", title_of(s, &i)), move |s| s.commit_revert(&id)).await
}

#[tauri::command]
pub(crate) async fn commit_reset(state: State<'_, AppState>, id: String, mode: ResetMode) -> CmdResult<Written<()>> {
    let how = match mode {
        ResetMode::Soft => "软",
        ResetMode::Mixed => "混合",
        ResetMode::Hard => "硬",
    };
    let label = format!("{how}重置到 {}", id.chars().take(7).collect::<String>());
    logged_op(&state, label, OpKind::Commit, move |s| s.commit_reset(&id, mode)).await
}

#[tauri::command]
pub(crate) async fn commit_undo(state: State<'_, AppState>) -> CmdResult<Written<()>> {
    logged_op_by(&state, OpKind::Commit, |s| format!("撤销提交{}", s.state().ok().and_then(|st| st.head.commit).map(|h| title_of(s, &h)).unwrap_or_default()), |s| {
        s.commit_undo()
    })
    .await
}

#[tauri::command]
pub(crate) async fn commit_reword(state: State<'_, AppState>, id: String, message: String) -> CmdResult<Written<()>> {
    let i = id.clone();
    logged_op_by(&state, OpKind::Commit, move |s| format!("修改说明{}", title_of(s, &i)), move |s| s.commit_reword(&id, &message)).await
}

#[tauri::command]
pub(crate) async fn commit_drop(state: State<'_, AppState>, id: String) -> CmdResult<Written<()>> {
    let i = id.clone();
    logged_op_by(&state, OpKind::Commit, move |s| format!("丢弃提交{}", title_of(s, &i)), move |s| s.commit_drop(&id)).await
}

/// Blame `limit` lines starting at line offset+1; rev empty means the file in the worktree
#[tauri::command]
pub(crate) async fn blame_file(state: State<'_, AppState>, path: String, rev: Option<String>, offset: u32, limit: u32) -> CmdResult<strand_core::blame::BlamePage> {
    with_repo(&state, move |s| s.blame_file(&path, rev.as_deref(), offset, limit)).await
}

#[tauri::command]
pub(crate) async fn compare(state: State<'_, AppState>, from: String, to: String) -> CmdResult<strand_core::compare::Comparison> {
    with_repo(&state, move |s| s.compare(&from, &to)).await
}

#[tauri::command]
pub(crate) async fn diff_compare(state: State<'_, AppState>, from: String, to: String, path: String, context: Option<u32>) -> CmdResult<FileDiff> {
    with_repo(&state, move |s| s.diff_compare_ctx(&from, &to, &path, context.unwrap_or(3))).await
}

#[tauri::command]
pub(crate) async fn patch_commit(state: State<'_, AppState>, id: String) -> CmdResult<String> {
    with_repo(&state, move |s| s.patch_commit(&id)).await
}

#[tauri::command]
pub(crate) async fn patch_worktree(state: State<'_, AppState>, selection: Selection) -> CmdResult<String> {
    with_repo(&state, move |s| s.patch_worktree(&selection)).await
}

#[tauri::command]
pub(crate) async fn commit_tree(state: State<'_, AppState>, id: String) -> CmdResult<Vec<String>> {
    with_repo(&state, move |s| s.commit_tree(&id)).await
}

/// Project files (the file tree on the left): tracked files and untracked files that aren't ignored. Runs in the background without holding the repository
#[tauri::command]
pub(crate) async fn project_files(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || strand_core::file_history::project_files_at(&path))
        .await
        .map_err(task_failed)?
}

/// File content: from the worktree when rev is empty
#[tauri::command]
pub(crate) async fn file_text(state: State<'_, AppState>, path: String, rev: Option<String>) -> CmdResult<strand_core::file_history::FileText> {
    with_repo(&state, move |s| s.file_text(&path, rev.as_deref())).await
}

/// Text on the system clipboard (used when the web clipboard API can't read it in the desktop app)
#[tauri::command]
pub(crate) async fn clipboard_text() -> CmdResult<String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(target_os = "macos")]
        let out = std::process::Command::new("pbpaste").output();
        #[cfg(target_os = "windows")]
        let out = {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard -Raw"])
                .creation_flags(0x0800_0000)
                .output()
        };
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let out: std::io::Result<std::process::Output> = Err(std::io::Error::other("不支持"));
        match out {
            Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
            _ => Err(CoreError::new(strand_core::ErrorCode::GitFailed, "读不到剪贴板")),
        }
    })
    .await
    .map_err(task_failed)?
}

/// Whole-file diff of two texts (compare any two files, compare with clipboard)
#[tauri::command]
pub(crate) async fn text_diff(left: String, right: String, name: String) -> CmdResult<strand_core::model::FileDiff> {
    tauri::async_runtime::spawn_blocking(move || strand_core::compare::text_diff(&left, &right, &name))
        .await
        .map_err(task_failed)?
}

/// A file's raw bytes at a revision (image diffs); rev empty means the worktree. Returned as binary directly, not through JSON
#[tauri::command]
pub(crate) async fn file_bytes(state: State<'_, AppState>, path: String, rev: Option<String>) -> CmdResult<tauri::ipc::Response> {
    let b = with_repo(&state, move |s| s.file_bytes(&path, rev.as_deref())).await?;
    Ok(tauri::ipc::Response::new(b))
}

/// A binary file as text through its textconv command (`.gitattributes` diff driver); rev empty means the worktree
#[tauri::command]
pub(crate) async fn file_textconv(state: State<'_, AppState>, path: String, rev: Option<String>) -> CmdResult<strand_core::preview::Textconv> {
    let dir = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || strand_core::preview::textconv(&dir, &path, rev.as_deref()))
        .await
        .map_err(task_failed)?
}

/// File change chain: git log --follow runs in the background (seconds on long histories), refs are filled in afterwards
#[tauri::command]
pub(crate) async fn file_history(state: State<'_, AppState>, path: String) -> CmdResult<strand_core::file_history::FileHistory> {
    let dir = repo_path(&state)?;
    let dir2 = dir.clone();
    let mut h = tauri::async_runtime::spawn_blocking(move || strand_core::file_history::history_at(&dir2, &path))
        .await
        .map_err(task_failed)??;
    with_repo(&state, move |s| {
        if s.path() == dir {
            s.fill_versions(&mut h);
        }
        Ok(h)
    })
    .await
}

/// The diff between two versions of the same file: from empty means added, to empty means the worktree
#[tauri::command]
pub(crate) async fn file_diff_versions(state: State<'_, AppState>, from: Option<String>, from_path: String, to: Option<String>, to_path: String, context: Option<u32>) -> CmdResult<FileDiff> {
    with_repo(&state, move |s| s.file_diff_versions_ctx(from.as_deref(), &from_path, to.as_deref(), &to_path, context.unwrap_or(3))).await
}

/// When searching by changes, the files in this commit whose changed lines match
#[tauri::command]
pub(crate) async fn commit_change_matches(state: State<'_, AppState>, id: String, text: String, regex: bool, case_sensitive: bool) -> CmdResult<Vec<strand_core::search::ChangeMatch>> {
    with_repo(&state, move |s| s.commit_change_matches(&id, &text, regex, case_sensitive)).await
}

/// Full-text search of project files (git grep): rev empty means the worktree. Runs in the background without holding the repository
#[tauri::command]
pub(crate) async fn project_search(state: State<'_, AppState>, text: String, regex: bool, case_sensitive: bool, rev: Option<String>) -> CmdResult<strand_core::search::ProjectSearch> {
    let dir = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || strand_core::search::project_search(&dir, &text, regex, case_sensitive, rev.as_deref()))
        .await
        .map_err(task_failed)?
}

/// Save patch text via the native system save dialog (the destination path never crosses IPC from the WebView)
#[tauri::command]
pub(crate) async fn patch_save_dialog(app: AppHandle, default_name: String, text: String, title: String, filter_name: String) -> CmdResult<bool> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(fp) = app
            .dialog()
            .file()
            .set_file_name(&default_name)
            .set_title(&title)
            .add_filter(&filter_name, &["patch", "diff"])
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = fp.into_path().map_err(|e| CoreError::git("保存文件失败", e))?;
        std::fs::write(&path, strand_core::lossless::encode(&text)).map_err(|e| CoreError::git("保存文件失败", e))?;
        Ok(true)
    })
    .await
    .map_err(task_failed)?
}

/// Pick and read a patch file via the native system open dialog (at most 20 MB; no arbitrary path IPC)
#[tauri::command]
pub(crate) async fn patch_open_dialog(app: AppHandle, title: String, filter_name: String) -> CmdResult<Option<PatchFileText>> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(fp) = app
            .dialog()
            .file()
            .set_title(&title)
            .add_filter(&filter_name, &["patch", "diff", "txt"])
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = fp.into_path().map_err(|e| CoreError::git("读取文件失败", e))?;
        read_bounded_text(&path).map(Some)
    })
    .await
    .map_err(task_failed)?
}

#[tauri::command]
pub(crate) async fn bisect_status(state: State<'_, AppState>) -> CmdResult<strand_core::bisect::BisectStatus> {
    with_repo(&state, |s| s.bisect_status()).await
}

#[tauri::command]
pub(crate) async fn bisect_mark(state: State<'_, AppState>, mark: strand_core::bisect::BisectMark, rev: Option<String>) -> CmdResult<Written<strand_core::bisect::BisectStatus>> {
    write_op(&state, move |s| s.bisect_mark(mark, rev.as_deref())).await
}

#[tauri::command]
pub(crate) async fn bisect_reset(state: State<'_, AppState>) -> CmdResult<Written<()>> {
    write_op(&state, |s| s.bisect_reset()).await
}

#[tauri::command]
pub(crate) async fn commit_signature(state: State<'_, AppState>, id: String) -> CmdResult<strand_core::sign::Signature> {
    with_repo(&state, move |s| s.commit_signature(&id)).await
}

#[tauri::command]
pub(crate) async fn signing_config(state: State<'_, AppState>) -> CmdResult<strand_core::sign::SigningConfig> {
    with_repo(&state, |s| s.signing_config()).await
}

#[tauri::command]
pub(crate) async fn signing_set(state: State<'_, AppState>, commit: bool) -> CmdResult<strand_core::sign::SigningConfig> {
    with_repo(&state, move |s| s.signing_set(commit)).await
}

#[tauri::command]
pub(crate) async fn reflog_refs(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    with_repo(&state, |s| s.reflog_refs()).await
}

#[tauri::command]
pub(crate) async fn reflog(state: State<'_, AppState>, name: String) -> CmdResult<Vec<strand_core::reflog::ReflogEntry>> {
    with_repo(&state, move |s| s.reflog(&name)).await
}

#[tauri::command]
pub(crate) async fn rebase_range(state: State<'_, AppState>, from: Option<String>) -> CmdResult<RebaseRange> {
    with_repo(&state, move |s| s.rebase_range(from.as_deref())).await
}

#[tauri::command]
pub(crate) async fn rebase_apply(state: State<'_, AppState>, steps: Vec<Step>) -> CmdResult<Written<RebaseResult>> {
    let label = format!("整理 {} 个提交", steps.len());
    logged_op(&state, label, OpKind::Commit, move |s| s.rebase_apply(&steps)).await
}

#[tauri::command]
pub(crate) async fn oplog_list(state: State<'_, AppState>, limit: Option<usize>) -> CmdResult<OpList> {
    with_repo(&state, move |s| s.oplog_list(limit.unwrap_or(50))).await
}

/// Undo the latest step, or undo up to and including `to_id`. Crossing pushed steps needs `confirm_pushed`.
#[tauri::command]
pub(crate) async fn oplog_undo(state: State<'_, AppState>, to_id: Option<u64>, confirm_pushed: Option<bool>) -> CmdResult<Written<Vec<OpInfo>>> {
    write_op(&state, move |s| s.oplog_undo(to_id, confirm_pushed.unwrap_or(false))).await
}

#[tauri::command]
pub(crate) async fn oplog_redo(state: State<'_, AppState>) -> CmdResult<Written<Vec<OpInfo>>> {
    write_op(&state, |s| s.oplog_redo()).await
}
