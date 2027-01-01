//! The worktree: patches, discarding, untracked files, editing and fixup.

use crate::*;

/// Save a worktree file after editing in the diff; expected is the content read when editing started (not overwritten if the file on disk changed)
#[tauri::command]
pub(crate) async fn save_worktree_file(state: State<'_, AppState>, path: String, text: String, expected: String) -> CmdResult<()> {
    with_repo(&state, move |s| s.save_worktree_file(&path, &text, &expected)).await
}

/// Save clipboard image bytes beside a worktree Markdown file.
#[tauri::command]
pub(crate) async fn paste_markdown_image(state: State<'_, AppState>, request: tauri::ipc::Request<'_>) -> CmdResult<String> {
    let header = |name: &str| {
        request.headers().get(name).and_then(|value| value.to_str().ok()).map(percent_decode)
            .ok_or_else(|| CoreError::new(ErrorCode::InvalidName, "缺少图片对应的文档路径"))
    };
    let repo = header("x-strand-repo")?;
    let document = header("x-strand-document")?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(CoreError::new(ErrorCode::InvalidName, "不支持此图片格式"));
    };
    let bytes = bytes.clone();
    with_repo(&state, move |s| {
        if s.path().to_string_lossy() != repo {
            return Err(CoreError::new(ErrorCode::StateDiverged, "仓库已切换，未保存粘贴的图片"));
        }
        s.paste_markdown_image(&document, &bytes)
    }).await
}

#[tauri::command]
pub(crate) async fn patch_preview(state: State<'_, AppState>, text: String) -> CmdResult<strand_core::patch::PatchPreview> {
    with_repo(&state, move |s| s.patch_preview(&text)).await
}

/// Apply a patch: with commit true create commits from mailbox format, otherwise apply to the worktree (entering conflict resolution on conflicts)
#[tauri::command]
pub(crate) async fn patch_apply(state: State<'_, AppState>, text: String, commit: bool) -> CmdResult<Written<usize>> {
    let n = strand_core::patch::mail_commits(&text).len();
    let (label, kind) = if commit { (format!("应用补丁（{n} 个提交）"), OpKind::Commit) } else { ("应用补丁到工作区".to_string(), OpKind::Other) };
    logged_op(&state, label, kind, move |s| s.patch_apply(&text, commit)).await
}

/// Cherry-pick or revert only some files of a commit, leaving the result in the worktree (no commit)
#[tauri::command]
pub(crate) async fn commit_files_apply(state: State<'_, AppState>, id: String, paths: Vec<String>, revert: bool) -> CmdResult<Written<()>> {
    let id2 = id.clone();
    let paths2 = paths.clone();
    logged_op_scoped_by(
        &state,
        OpKind::Other,
        move |s| {
            let title = title_of(s, &id2);
            let what = if paths2.len() == 1 { paths2[0].clone() } else { format!("{} 个文件", paths2.len()) };
            let label = if revert { format!("还原{title}里的 {what}") } else { format!("拣选{title}里的 {what}") };
            // Snapshots only cover tracked files: a cherry-pick may create files, so record these paths too so undo can delete them
            Ok((label, OpScope { files: paths2, ..Default::default() }))
        },
        move |s| s.commit_files_apply(&id, &paths, revert),
    )
    .await
}

/// Replace a worktree file with its content at a revision
#[tauri::command]
pub(crate) async fn file_restore(state: State<'_, AppState>, id: String, path: String) -> CmdResult<Written<()>> {
    let label = format!("把 {path} 取回到 {}", id.chars().take(7).collect::<String>());
    let scope = OpScope { files: vec![path.clone()], ..Default::default() };
    logged_op_scoped(&state, label, OpKind::Other, scope, move |s| s.file_restore(&id, &path)).await
}

#[tauri::command]
pub(crate) async fn changes_discard(state: State<'_, AppState>, paths: Vec<String>) -> CmdResult<Written<()>> {
    let label = if paths.len() == 1 { format!("丢弃 {} 的改动", paths[0]) } else { format!("丢弃 {} 个文件的改动", paths.len()) };
    logged_op(&state, label, OpKind::Other, move |s| s.changes_discard(&paths)).await
}

#[tauri::command]
pub(crate) async fn line_rollbacks(state: State<'_, AppState>, path: String) -> CmdResult<Option<strand_core::line_rollback::LineRollbackPlan>> {
    with_repo(&state, move |s| s.line_rollbacks(&path)).await
}

#[tauri::command]
pub(crate) async fn rollback_line(state: State<'_, AppState>, repo: String, path: String, stamp: String, index: usize) -> CmdResult<Written<String>> {
    with_repo(&state, move |s| {
        if s.path().to_string_lossy() != repo {
            return Err(CoreError::new(ErrorCode::StateDiverged, "仓库已切换，请重新查看这一行"));
        }
        let label = format!("回退 {path} 的一行改动");
        let (result, op) = s.run_op(&label, OpKind::Other, |s| s.rollback_line(&path, &stamp, index))?;
        Ok(Written { result, state: s.state()?, op, note: None })
    }).await
}

#[tauri::command]
pub(crate) async fn untracked_add(state: State<'_, AppState>, path: String) -> CmdResult<Written<()>> {
    with_repo(&state, move |s| {
        // Record each untracked file so undo unstages it without deleting it.
        let scope = OpScope { files: s.untracked_paths(&path)?, ..Default::default() };
        let result = s.run_op_scoped(&format!("把 {path} 加入版本控制"), OpKind::Other, &scope, |s| s.add_untracked_paths(&scope.files));
        reload_after_write(s);
        let (result, op) = result?;
        Ok(Written { result, state: s.state()?, op, note: None })
    }).await
}

/// Add a file or folder to the repository's `.gitignore` and record the change for undo.
#[tauri::command]
pub(crate) async fn untracked_ignore(state: State<'_, AppState>, path: String) -> CmdResult<Written<()>> {
    let scope = OpScope { files: vec![".gitignore".into()], ..Default::default() };
    logged_op_scoped(&state, format!("把 {path} 加入忽略规则"), OpKind::Other, scope, move |s| s.untracked_ignore(&path)).await
}

/// Move every untracked file to the trash in one step (undo brings them back)
#[tauri::command]
pub(crate) async fn untracked_delete_all(state: State<'_, AppState>) -> CmdResult<Written<Vec<String>>> {
    logged_op_scoped_by(
        &state,
        OpKind::Other,
        |s| {
            let files = s.status()?.untracked;
            let label = format!("把 {} 个未跟踪的文件移到废纸篓", files.len());
            Ok((label, OpScope { files, ..Default::default() }))
        },
        |s| s.untracked_delete_all(),
    )
    .await
}

#[tauri::command]
pub(crate) async fn untracked_delete(state: State<'_, AppState>, path: String) -> CmdResult<Written<()>> {
    let scope = OpScope { files: vec![path.clone()], ..Default::default() };
    logged_op_scoped(&state, format!("把 {path} 移到废纸篓"), OpKind::Other, scope, move |s| s.untracked_delete(&path)).await
}

/// Fixup (empty message) or Squash Into (with a new message): fold the checked changes into a commit
#[tauri::command]
pub(crate) async fn commit_fixup(state: State<'_, AppState>, id: String, selection: Selection, message: Option<String>) -> CmdResult<Written<()>> {
    let i = id.clone();
    logged_op_by(&state, OpKind::Commit, move |s| format!("把改动并入{}", title_of(s, &i)), move |s| s.commit_fixup(&id, &selection, message.as_deref())).await
}
