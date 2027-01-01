//! Fetch, pull, push, clone and managing remotes (spec §7).

use crate::*;

#[tauri::command]
pub(crate) fn task_cancel(state: State<'_, AppState>, task_id: String) {
    if let Some((_, c)) = state.tasks.lock().unwrap_or_else(|e| e.into_inner()).get(&task_id).cloned() {
        c.cancel();
    }
}

/// Clone into dest (full path); progress is pushed via task_progress and task_cancel cancels it. No repository needs to be open.
#[tauri::command]
pub(crate) async fn repo_clone(app: AppHandle, state: State<'_, AppState>, task_id: String, url: String, dest: String, sparse: Option<bool>) -> CmdResult<String> {
    let task_guard = TaskGuard::register(&state, task_id.clone())?;
    let cancel = task_guard.cancel();
    let tid = task_id.clone();
    let r = tauri::async_runtime::spawn_blocking(move || {
        let progress = progress_emitter(app.clone(), tid.clone());
        let d = std::path::PathBuf::from(&dest);
        remote::clone_with(&url, &d, sparse.unwrap_or(false), &cancel, &progress).map(|_| dest)
    })
    .await
    .map_err(task_failed)
    .and_then(|r| r);
    task_guard.finish();
    r
}

#[tauri::command]
pub(crate) async fn remote_fetch(app: AppHandle, state: State<'_, AppState>, task_id: String, quiet: Option<bool>, main_only: Option<bool>) -> CmdResult<Written<FetchResult>> {
    // Background auto-fetch doesn't show a password prompt (spec §7.5): it fails when input is needed, and asks when the user fetches or pulls themselves
    let quiet = quiet.unwrap_or(false);
    // Before a pull only the upstream's remote is fetched, so another unreachable remote doesn't stop it
    let main_only = main_only.unwrap_or(false);
    net_task(app, &state, task_id, NetLog::None, move |p, c, pr| {
        if quiet {
            strand_core::askpass::without_prompt(|| remote::fetch_with(p, main_only, c, pr))
        } else {
            remote::fetch_with(p, main_only, c, pr)
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn remote_pull(app: AppHandle, state: State<'_, AppState>, task_id: String, mode: PullMode, fetched: Option<bool>) -> CmdResult<Written<PullResult>> {
    // Acquire net_busy and register task_id before auto-shelving so a concurrent pull is rejected and early cancel works
    let _guard = acquire_net(&state)?;
    let task_guard = TaskGuard::register(&state, task_id.clone())?;
    // fetched: the UI just fetched and showed the pull summary panel (spec §7.2), so don't fetch again here
    let fetch = !fetched.unwrap_or(false);
    // Snapshot and capture the repository path in the same lock so a concurrent `repo_open` can never cross repos
    let (orig_path, before, branch) = with_repo(&state, |s| {
        let before = s.snapshot()?;
        // Everything that can fail is read first: nothing is left shelved by a pull that never starts
        let branch = s.state()?.head.branch.unwrap_or_default();
        s.pull_shelve()?;
        Ok((s.path().to_path_buf(), before, branch))
    })
    .await?;
    let label = if matches!(mode, PullMode::Rebase) { format!("拉取 {branch}（变基）") } else { format!("拉取 {branch}") };
    let log = NetLog::Pull(label, Box::new(before));
    net_task_with(app, &state, task_guard, orig_path, task_id, log, move |p, c, pr| remote::pull_with(p, mode, fetch, c, pr)).await
}

/// Pull dry run (spec §7.2): merge once in memory using the last fetch's result, without changing the repository or using the network
#[tauri::command]
pub(crate) async fn remote_pull_preview(state: State<'_, AppState>, mode: PullMode) -> CmdResult<remote::PullPreview> {
    let (path, dirty) = with_repo(&state, |s| Ok((s.path().to_path_buf(), s.status()?.changes.len() as u32))).await?;
    let mut p = tauri::async_runtime::spawn_blocking(move || remote::pull_preview(&path, mode))
        .await
        .map_err(task_failed)??;
    p.dirty = dirty;
    Ok(p)
}

#[tauri::command]
pub(crate) async fn remote_push_preview(state: State<'_, AppState>, to: Option<String>, remote: Option<String>) -> CmdResult<PushPreview> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || remote::push_preview_on(&path, to.as_deref(), remote.as_deref()))
        .await
        .map_err(task_failed)?
}

#[tauri::command]
pub(crate) async fn remote_push(app: AppHandle, state: State<'_, AppState>, task_id: String, opts: PushOptions) -> CmdResult<Written<()>> {
    let _guard = acquire_net(&state)?;
    let task_guard = TaskGuard::register(&state, task_id.clone())?;
    let (orig_path, branch) = with_repo(&state, |s| Ok((s.path().to_path_buf(), s.state()?.head.branch.unwrap_or_default()))).await?;
    let log = NetLog::Push(match &opts.to {
        Some(id) => format!("推送 {branch} 到 {} 为止", id.chars().take(7).collect::<String>()),
        None if opts.force => format!("强制推送 {branch}"),
        None => format!("推送 {branch}"),
    });
    net_task_with(app, &state, task_guard, orig_path, task_id, log, move |p, c, pr| remote::push(p, &opts, c, pr)).await
}

/// Push one tag (spec §6.5, §7.4)
#[tauri::command]
pub(crate) async fn tag_push(app: AppHandle, state: State<'_, AppState>, task_id: String, name: String) -> CmdResult<Written<()>> {
    let log = NetLog::Push(format!("推送标签 {name}"));
    net_task(app, &state, task_id, log, move |p, c, pr| remote::tag_push(p, &name, c, pr)).await
}

/// Delete a branch on the remote (e.g. origin/feature); recorded on the timeline, can't be undone
#[tauri::command]
pub(crate) async fn remote_branch_delete(app: AppHandle, state: State<'_, AppState>, task_id: String, name: String) -> CmdResult<Written<()>> {
    let log = NetLog::Push(format!("删除远程分支 {name}"));
    net_task(app, &state, task_id, log, move |p, c, pr| remote::remote_branch_delete(p, &name, c, pr)).await
}

/// Delete a tag on the remote; the local tag stays
#[tauri::command]
pub(crate) async fn remote_tag_delete(app: AppHandle, state: State<'_, AppState>, task_id: String, name: String) -> CmdResult<Written<()>> {
    let log = NetLog::Push(format!("删除远程标签 {name}"));
    net_task(app, &state, task_id, log, move |p, c, pr| remote::remote_tag_delete(p, &name, c, pr)).await
}

/// Set (or clear, with upstream empty) the remote branch a local branch tracks
#[tauri::command]
pub(crate) async fn branch_set_upstream(state: State<'_, AppState>, branch: String, upstream: Option<String>) -> CmdResult<RepoState> {
    with_repo(&state, move |s| {
        s.branch_set_upstream(&branch, upstream.as_deref())?;
        s.reload()?;
        s.state()
    })
    .await
}

#[tauri::command]
pub(crate) async fn remote_list(state: State<'_, AppState>) -> CmdResult<Vec<remote::RemoteInfo>> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || remote::remote_list(&path)).await.map_err(task_failed)?
}

#[tauri::command]
pub(crate) async fn remote_add(state: State<'_, AppState>, name: String, url: String) -> CmdResult<Written<()>> {
    write_op(&state, move |s| remote::remote_add(s.path(), &name, &url)).await
}

#[tauri::command]
pub(crate) async fn remote_remove(state: State<'_, AppState>, name: String) -> CmdResult<Written<()>> {
    write_op(&state, move |s| remote::remote_remove(s.path(), &name)).await
}

#[tauri::command]
pub(crate) async fn remote_rename(state: State<'_, AppState>, name: String, new_name: String) -> CmdResult<Written<()>> {
    write_op(&state, move |s| remote::remote_rename(s.path(), &name, &new_name)).await
}

#[tauri::command]
pub(crate) async fn remote_set_url(state: State<'_, AppState>, name: String, url: String) -> CmdResult<Written<()>> {
    write_op(&state, move |s| remote::remote_set_url(s.path(), &name, &url)).await
}
