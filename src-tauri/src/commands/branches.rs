//! Branches and tags (spec §6).

use crate::*;

#[tauri::command]
pub(crate) async fn refs_list(state: State<'_, AppState>) -> CmdResult<RefsList> {
    with_repo(&state, |s| s.refs_list()).await
}

#[tauri::command]
pub(crate) async fn log_locate(state: State<'_, AppState>, rev: String, filter: Option<LogFilter>, sort: Option<LogSort>) -> CmdResult<Option<usize>> {
    let f = filter.unwrap_or_default();
    // While filter results are incomplete, search what's there so far (null when not found)
    with_repo(&state, move |s| s.log_locate_in(&rev, &f, sort.unwrap_or_default())).await
}

#[tauri::command]
pub(crate) async fn branch_create(state: State<'_, AppState>, name: String, at: Option<String>, checkout: bool) -> CmdResult<Written<()>> {
    logged_op(&state, format!("新建分支 {name}"), OpKind::Branch, move |s| s.branch_create(&name, at.as_deref(), checkout)).await
}

#[tauri::command]
pub(crate) async fn branch_switch(state: State<'_, AppState>, name: String, stash_first: Option<bool>) -> CmdResult<Written<()>> {
    logged_op(&state, format!("切换到 {name}"), OpKind::Switch, move |s| s.branch_switch(&name, stash_first.unwrap_or(false))).await
}

#[tauri::command]
pub(crate) async fn branch_rename(state: State<'_, AppState>, name: String, new_name: String) -> CmdResult<Written<()>> {
    logged_op(&state, format!("把 {name} 重命名为 {new_name}"), OpKind::Branch, move |s| s.branch_rename(&name, &new_name)).await
}

#[tauri::command]
pub(crate) async fn branch_delete(state: State<'_, AppState>, name: String, force: Option<bool>) -> CmdResult<Written<()>> {
    logged_op(&state, format!("删除分支 {name}"), OpKind::Branch, move |s| s.branch_delete(&name, force.unwrap_or(false))).await
}

#[tauri::command]
pub(crate) async fn branch_merge(state: State<'_, AppState>, source: String, mode: Option<MergeMode>, message: Option<String>) -> CmdResult<Written<MergeResult>> {
    let mode = mode.unwrap_or_default();
    let label = if mode == MergeMode::Squash { format!("压缩合并 {source}") } else { format!("合并 {source}") };
    logged_op(&state, label, OpKind::Merge, move |s| s.branch_merge_with(&source, mode, message.as_deref())).await
}

/// Add or remove a local branch from favorites (spec §6.1, §6.3): stored in the repository's .git/strand/favorites, shared between worktrees
#[tauri::command]
pub(crate) async fn prefs_set_favorite(state: State<'_, AppState>, name: String, favorite: bool) -> CmdResult<()> {
    with_repo(&state, move |s| s.set_favorite(&name, favorite)).await
}

/// Drag merge (spec §6.1): merge source into target, switching first when target isn't current; recorded as one step.
#[tauri::command]
pub(crate) async fn branch_merge_into(state: State<'_, AppState>, source: String, target: String, mode: Option<MergeMode>, message: Option<String>) -> CmdResult<Written<MergeResult>> {
    let mode = mode.unwrap_or_default();
    let label = if mode == MergeMode::Squash { format!("把 {source} 压缩合并到 {target}") } else { format!("把 {source} 合并到 {target}") };
    logged_op(&state, label, OpKind::Merge, move |s| s.branch_merge_into_with(&source, &target, mode, message.as_deref())).await
}

/// Default squash-merge message, prefilled in the dialog (spec §6.7). With `target` empty, computed against the current branch.
#[tauri::command]
pub(crate) async fn branch_squash_message(state: State<'_, AppState>, source: String, target: Option<String>) -> CmdResult<String> {
    with_repo(&state, move |s| s.squash_message(&source, target.as_deref())).await
}

/// Pre-rebase check: own commits, pushed commits, new commits on the target, any merge commits (spec §6.3).
#[tauri::command]
pub(crate) async fn branch_rebase_plan(state: State<'_, AppState>, onto: String) -> CmdResult<strand_core::model::RebasePlan> {
    with_repo(&state, move |s| s.branch_rebase_plan(&onto)).await
}

/// Rebase the current branch onto onto. Stops in the rebase state on conflicts; the whole process is one step after conflict resolution finishes.
#[tauri::command]
pub(crate) async fn branch_rebase(state: State<'_, AppState>, onto: String) -> CmdResult<Written<strand_core::model::RebaseOutcome>> {
    logged_op(&state, format!("变基到 {onto} 之上"), OpKind::Merge, move |s| s.branch_rebase(&onto)).await
}

#[tauri::command]
pub(crate) async fn merge_abort(state: State<'_, AppState>, marks: Option<serde_json::Value>) -> CmdResult<Written<()>> {
    with_repo(&state, move |s| {
        // The abort is written as one entry, and undoing it returns to the conflicts and marks before the abort (spec §8.9); aborting a pull restores the changes auto-shelved before it
        let label = match s.state()?.state {
            RepoMode::Rebasing => "中止变基",
            RepoMode::CherryPicking => "中止拣选",
            RepoMode::Reverting => "中止还原",
            RepoMode::Unstashing => "中止取回",
            _ => "中止合并",
        };
        let (note, op) = s.merge_abort_logged(label, marks)?;
        reload_after_write(s);
        Ok(Written { result: (), state: s.state()?, op, note })
    })
    .await
}

#[tauri::command]
pub(crate) async fn branch_checkout_remote(state: State<'_, AppState>, remote_branch: String) -> CmdResult<Written<String>> {
    logged_op(&state, format!("检出 {remote_branch}"), OpKind::Checkout, move |s| s.branch_checkout_remote(&remote_branch)).await
}

#[tauri::command]
pub(crate) async fn checkout_detached(state: State<'_, AppState>, rev: String) -> CmdResult<Written<()>> {
    logged_op(&state, format!("检出 {rev}"), OpKind::Checkout, move |s| s.checkout_detached(&rev)).await
}

#[tauri::command]
pub(crate) async fn tag_create(state: State<'_, AppState>, name: String, at: String, message: Option<String>, sign: Option<bool>) -> CmdResult<Written<()>> {
    logged_op(&state, format!("新建标签 {name}"), OpKind::Tag, move |s| s.tag_create(&name, &at, message.as_deref(), sign.unwrap_or(false))).await
}

#[tauri::command]
pub(crate) async fn tag_delete(state: State<'_, AppState>, name: String) -> CmdResult<Written<()>> {
    logged_op(&state, format!("删除标签 {name}"), OpKind::Tag, move |s| s.tag_delete(&name)).await
}

/// Local branches whose commits are all in `into` (clean up merged branches)
#[tauri::command]
pub(crate) async fn merged_branches(state: State<'_, AppState>, into: String) -> CmdResult<Vec<strand_core::model::MergedBranch>> {
    with_repo(&state, move |s| s.merged_branches(&into)).await
}

/// Delete several local branches in one step (undo brings them all back)
#[tauri::command]
pub(crate) async fn branches_delete(state: State<'_, AppState>, names: Vec<String>) -> CmdResult<Written<usize>> {
    let label = if names.len() == 1 { format!("删除分支 {}", names[0]) } else { format!("删除 {} 个已合并的分支", names.len()) };
    logged_op(&state, label, OpKind::Branch, move |s| s.branches_delete(&names)).await
}

/// Create a worktree. Undoable: undo removes it (not undoable when it has uncommitted changes), along with the new branch.
#[tauri::command]
pub(crate) async fn worktree_add(state: State<'_, AppState>, path: String, branch: String, new_branch: bool, base: Option<String>) -> CmdResult<Written<()>> {
    let label = format!("新建工作目录 {}（{branch}）", short_path(&path));
    let scope = OpScope { worktrees: true, ..Default::default() };
    logged_op_scoped(&state, label, OpKind::Branch, scope, move |s| s.worktree_add(&path, &branch, new_branch, base.as_deref())).await
}

/// Remove a worktree. With uncommitted changes returns WORKTREE_CONFLICT unless force.
#[tauri::command]
pub(crate) async fn worktree_remove(state: State<'_, AppState>, path: String, force: bool) -> CmdResult<Written<()>> {
    // Undo re-creates the original branch's checkout at the original location (changes lost to a forced removal don't come back)
    let label = format!("移除工作目录 {}", short_path(&path));
    let scope = OpScope { worktrees: true, ..Default::default() };
    logged_op_scoped(&state, label, OpKind::Branch, scope, move |s| s.worktree_remove(&path, force)).await
}
