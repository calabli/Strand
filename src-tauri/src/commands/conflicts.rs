//! Conflict resolution (spec §8).

use crate::*;

#[tauri::command]
pub(crate) async fn merge_session(state: State<'_, AppState>) -> CmdResult<Option<MergeSession>> {
    with_repo(&state, |s| s.merge_session()).await
}

#[tauri::command]
pub(crate) async fn merge_apply_file(state: State<'_, AppState>, path: String, marks: HashMap<String, ChangeMark>, overwrite: Option<bool>) -> CmdResult<Written<()>> {
    write_op(&state, move |s| s.merge_apply_file_with(&path, &marks, overwrite.unwrap_or(false))).await
}

#[tauri::command]
pub(crate) async fn merge_take_file(state: State<'_, AppState>, path: String, side: Side, overwrite: Option<bool>) -> CmdResult<Written<()>> {
    write_op(&state, move |s| s.merge_take_file_with(&path, side, overwrite.unwrap_or(false))).await
}

#[tauri::command]
pub(crate) async fn merge_finish(state: State<'_, AppState>) -> CmdResult<Written<FinishResult>> {
    finish_op(&state, |s| s.merge_finish()).await
}

#[tauri::command]
pub(crate) async fn merge_skip(state: State<'_, AppState>) -> CmdResult<Written<FinishResult>> {
    finish_op(&state, |s| s.merge_skip()).await
}
