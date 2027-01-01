//! Stash and shelf (spec §4.9).

use crate::*;

/// Create a branch where a stash was made and bring the stash back there (git stash branch)
#[tauri::command]
pub(crate) async fn stash_branch(state: State<'_, AppState>, id: String, name: String) -> CmdResult<Written<()>> {
    let name2 = name.clone();
    logged_op_scoped_by(
        &state,
        OpKind::Stash,
        {
            let id = id.clone();
            move |s| {
                let m = stash_label(s, &id);
                let files = s.stash_untracked_files(s.stash_index(&id)?).unwrap_or_default();
                Ok((format!("从贮藏“{m}”新建分支 {name2}"), OpScope { files, ..Default::default() }))
            }
        },
        move |s| s.stash_branch(s.stash_index(&id)?, &name),
    )
    .await
}

#[tauri::command]
pub(crate) async fn stash_list(state: State<'_, AppState>) -> CmdResult<Vec<StashEntry>> {
    with_repo(&state, |s| s.stash_list()).await
}

#[tauri::command]
pub(crate) async fn stash_files(state: State<'_, AppState>, index: usize) -> CmdResult<Vec<strand_core::model::FileChange>> {
    with_repo(&state, move |s| s.stash_files(index)).await
}

#[tauri::command]
pub(crate) async fn stash_push(state: State<'_, AppState>, message: Option<String>, include_untracked: Option<bool>) -> CmdResult<Written<()>> {
    let with_untracked = include_untracked.unwrap_or(false);
    let label = if with_untracked { "贮藏改动（含未跟踪的文件）" } else { "贮藏改动" };
    logged_op_scoped_by(
        &state,
        OpKind::Stash,
        move |s| {
            // Snapshots only cover tracked files: record the untracked ones too so undo puts them back
            let files = if with_untracked { s.status()?.untracked } else { Vec::new() };
            Ok((label.into(), OpScope { files, ..Default::default() }))
        },
        move |s| s.stash_push(message.as_deref(), with_untracked),
    )
    .await
}

/// Restore a stash: `drop` true restores and deletes (pop), otherwise restores and keeps (apply)
#[tauri::command]
pub(crate) async fn stash_apply(state: State<'_, AppState>, id: String, drop: bool) -> CmdResult<Written<()>> {
    logged_op_scoped_by(
        &state,
        OpKind::Stash,
        {
            let id = id.clone();
            move |s| {
                // Untracked files the stash brings back: recorded so undo removes them again
                let m = stash_label(s, &id);
                let files = s.stash_untracked_files(s.stash_index(&id)?).unwrap_or_default();
                Ok((format!("{}贮藏“{m}”", if drop { "取回" } else { "应用" }), OpScope { files, ..Default::default() }))
            }
        },
        move |s| s.stash_apply(s.stash_index(&id)?, drop),
    )
    .await
}

#[tauri::command]
pub(crate) async fn stash_drop(state: State<'_, AppState>, id: String) -> CmdResult<Written<()>> {
    logged_op_by(
        &state,
        OpKind::Stash,
        {
            let id = id.clone();
            move |s| format!("丢弃贮藏“{}”", stash_label(s, &id))
        },
        move |s| s.stash_drop(s.stash_index(&id)?),
    )
    .await
}

#[tauri::command]
pub(crate) async fn shelf_list(state: State<'_, AppState>) -> CmdResult<Vec<ShelfEntry>> {
    with_repo(&state, |s| s.shelf_list()).await
}

#[tauri::command]
pub(crate) async fn shelf_save(state: State<'_, AppState>, name: String, paths: Vec<String>) -> CmdResult<Written<ShelfEntry>> {
    let label = if name.trim().is_empty() { "搁置改动".to_string() } else { format!("搁置“{}”", short(name.trim())) };
    let p2 = paths.clone();
    logged_op_scoped_by(
        &state,
        OpKind::Shelf,
        move |s| {
            // Untracked files being shelved are removed from the worktree: record them so undo brings them back
            let files: Vec<String> = s.status()?.untracked.into_iter().filter(|u| p2.contains(u)).collect();
            Ok((label, OpScope { files, ..Default::default() }))
        },
        move |s| s.shelf_save(&name, &paths),
    )
    .await
}

#[tauri::command]
pub(crate) async fn shelf_restore(state: State<'_, AppState>, id: u64, paths: Option<Vec<String>>) -> CmdResult<Written<()>> {
    let some = paths.as_ref().map(|p| p.len());
    let p2 = paths.clone();
    logged_op_scoped_by(
        &state,
        OpKind::Shelf,
        move |s| {
            // Added files the entry brings back (including once-untracked ones): recorded so undo removes them again
            let entry = s.shelf_list().ok().and_then(|l| l.into_iter().find(|e| e.id == id));
            let n = entry.as_ref().map(|e| e.name.clone()).unwrap_or_default();
            let label = match some {
                // Restore only some files (spec §4.9)
                Some(k) => format!("从搁置“{}”取回 {k} 个文件", short(&n)),
                None => format!("取回搁置“{}”", short(&n)),
            };
            let added = entry
                .map(|e| e.files.into_iter().filter(|f| f.status == strand_core::model::FileStatus::A).map(|f| f.path).filter(|f| p2.as_ref().is_none_or(|p| p.contains(f))).collect())
                .unwrap_or_default();
            Ok((label, OpScope { files: added, ..Default::default() }))
        },
        move |s| match &paths {
            Some(p) => s.shelf_restore_files(id, p),
            None => s.shelf_restore(id),
        },
    )
    .await
}

#[tauri::command]
pub(crate) async fn shelf_delete(state: State<'_, AppState>, id: u64) -> CmdResult<Written<()>> {
    logged_op_by(
        &state,
        OpKind::Shelf,
        move |s| {
            let n = s.shelf_list().ok().and_then(|l| l.into_iter().find(|e| e.id == id)).map(|e| e.name).unwrap_or_default();
            format!("删除搁置“{}”", short(&n))
        },
        move |s| s.shelf_delete(id),
    )
    .await
}

#[tauri::command]
pub(crate) async fn shelf_files(state: State<'_, AppState>, id: u64) -> CmdResult<Vec<strand_core::model::FileChange>> {
    with_repo(&state, move |s| s.shelf_files(id)).await
}

#[tauri::command]
pub(crate) async fn shelf_diff(state: State<'_, AppState>, id: u64, path: String, context: Option<u32>) -> CmdResult<strand_core::model::FileDiff> {
    with_repo(&state, move |s| s.shelf_diff(id, &path, context)).await
}

#[tauri::command]
pub(crate) async fn shelf_rename(state: State<'_, AppState>, id: u64, name: String) -> CmdResult<()> {
    with_repo(&state, move |s| s.shelf_rename(id, &name)).await
}
