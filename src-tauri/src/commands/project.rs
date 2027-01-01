//! Statistics, maintenance, sparse checkout, hooks, hosting, submodules, LFS and checks.

use crate::*;

/// Contribution statistics of the current branch since a time (Unix seconds; None = all history); runs without holding the repository
#[tauri::command]
pub(crate) async fn contributions(state: State<'_, AppState>, since: Option<i64>, options: Option<strand_core::stats::StatsOptions>) -> CmdResult<strand_core::stats::Contributions> {
    let path = repo_path(&state)?;
    let options = options.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || strand_core::stats::contributions(&path, since, &options))
        .await
        .map_err(task_failed)?
}

/// Lines of code by language in the tracked files of the working tree (code, comments, blank lines); runs without holding the repository
#[tauri::command]
pub(crate) async fn code_lines(state: State<'_, AppState>, options: Option<strand_core::stats::StatsOptions>) -> CmdResult<strand_core::code_lines::CodeLines> {
    let path = repo_path(&state)?;
    let options = options.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || strand_core::code_lines::code_lines(&path, &options))
        .await
        .map_err(task_failed)?
}

/// Function complexity: cyclomatic complexity, code lines and parameters per function, those over the limits listed
#[tauri::command]
pub(crate) async fn complexity(
    state: State<'_, AppState>,
    options: Option<strand_core::stats::StatsOptions>,
    limits: Option<strand_core::complexity::ComplexityLimits>,
) -> CmdResult<strand_core::complexity::Complexity> {
    let path = repo_path(&state)?;
    let options = options.unwrap_or_default();
    let limits = limits.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || strand_core::complexity::complexity(&path, &options, limits))
        .await
        .map_err(task_failed)?
}

/// How big the repository is (objects, packs, what gc would clean, LFS, Strand's own data)
#[tauri::command]
pub(crate) async fn repo_size(state: State<'_, AppState>) -> CmdResult<strand_core::maintenance::RepoSize> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || strand_core::maintenance::size(&path))
        .await
        .map_err(task_failed)?
}

/// Clean up the repository (git gc); runs like a network task so it can be stopped
#[tauri::command]
pub(crate) async fn repo_gc(app: AppHandle, state: State<'_, AppState>, task_id: String, aggressive: bool) -> CmdResult<Written<()>> {
    net_task(app, &state, task_id, NetLog::None, move |p, c, pr| strand_core::maintenance::gc(p, aggressive, c, pr)).await
}

#[tauri::command]
pub(crate) async fn rerere_get(state: State<'_, AppState>) -> CmdResult<bool> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || Ok(strand_core::maintenance::rerere(&path)))
        .await
        .map_err(task_failed)?
}

#[tauri::command]
pub(crate) async fn rerere_set(state: State<'_, AppState>, on: bool) -> CmdResult<()> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || strand_core::maintenance::set_rerere(&path, on))
        .await
        .map_err(task_failed)?
}

#[tauri::command]
pub(crate) async fn sparse_state(state: State<'_, AppState>) -> CmdResult<strand_core::sparse::SparseState> {
    let path = repo_path(&state)?;
    blocking(move || strand_core::sparse::state(&path)).await
}

/// Every folder in HEAD with its file count, for choosing what to check out
#[tauri::command]
pub(crate) async fn sparse_dirs(state: State<'_, AppState>) -> CmdResult<Vec<strand_core::sparse::DirEntry>> {
    let path = repo_path(&state)?;
    blocking(move || strand_core::sparse::dirs(&path)).await
}

/// Check out only these folders (empty: everything again); refreshes the repository afterwards
#[tauri::command]
pub(crate) async fn sparse_set(state: State<'_, AppState>, dirs: Vec<String>) -> CmdResult<strand_core::sparse::SparseState> {
    with_repo(&state, move |s| {
        let r = if dirs.is_empty() { strand_core::sparse::disable(s.path())? } else { strand_core::sparse::set(s.path(), &dirs)? };
        s.reload()?;
        Ok(r)
    })
    .await
}

#[tauri::command]
pub(crate) async fn hooks_list(state: State<'_, AppState>) -> CmdResult<strand_core::hooks::Hooks> {
    let path = repo_path(&state)?;
    blocking(move || strand_core::hooks::list(&path)).await
}

#[tauri::command]
pub(crate) async fn hook_read(state: State<'_, AppState>, name: String) -> CmdResult<String> {
    let path = repo_path(&state)?;
    blocking(move || strand_core::hooks::read(&path, &name)).await
}

#[tauri::command]
pub(crate) async fn hook_write(state: State<'_, AppState>, name: String, text: String) -> CmdResult<()> {
    let path = repo_path(&state)?;
    blocking(move || strand_core::hooks::write(&path, &name, &text)).await
}

#[tauri::command]
pub(crate) async fn hook_enable(state: State<'_, AppState>, name: String, on: bool) -> CmdResult<()> {
    let path = repo_path(&state)?;
    blocking(move || strand_core::hooks::set_enabled(&path, &name, on)).await
}

/// Run a hook now without committing (git hook run)
#[tauri::command]
pub(crate) async fn hook_try(state: State<'_, AppState>, name: String) -> CmdResult<strand_core::hooks::HookRun> {
    let path = repo_path(&state)?;
    blocking(move || strand_core::hooks::try_run(&path, &name)).await
}

/// Where origin is hosted (null when it isn't GitHub or GitLab)
#[tauri::command]
pub(crate) async fn hosting_info(state: State<'_, AppState>) -> CmdResult<Option<strand_core::hosting::Hosting>> {
    let path = repo_path(&state)?;
    blocking(move || Ok(strand_core::hosting::hosting_at(&path))).await
}

/// Hand an access token to Git's credential helper for origin's host
#[tauri::command]
pub(crate) async fn hosting_set_token(state: State<'_, AppState>, token: String) -> CmdResult<()> {
    let path = repo_path(&state)?;
    blocking(move || {
        let h = hosting_or_err(&path)?;
        strand_core::hosting::save_token(&path, &h, &token)
    })
    .await
}

#[tauri::command]
pub(crate) async fn pr_list(state: State<'_, AppState>) -> CmdResult<Vec<strand_core::hosting::PullRequest>> {
    let path = repo_path(&state)?;
    blocking(move || {
        let h = hosting_or_err(&path)?;
        strand_core::hosting::list(&path, &h)
    })
    .await
}

#[tauri::command]
pub(crate) async fn pr_checks(state: State<'_, AppState>, number: u64, head_sha: String) -> CmdResult<strand_core::hosting::Checks> {
    let path = repo_path(&state)?;
    blocking(move || {
        let h = hosting_or_err(&path)?;
        strand_core::hosting::checks(&path, &h, number, &head_sha)
    })
    .await
}

#[tauri::command]
pub(crate) async fn pr_create(state: State<'_, AppState>, title: String, body: String, head: String, base: String, draft: bool) -> CmdResult<strand_core::hosting::PullRequest> {
    let path = repo_path(&state)?;
    blocking(move || {
        let h = hosting_or_err(&path)?;
        strand_core::hosting::create(&path, &h, &title, &body, &head, &base, draft)
    })
    .await
}

#[tauri::command]
pub(crate) async fn submodule_list(state: State<'_, AppState>) -> CmdResult<Vec<strand_core::submodules::Submodule>> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || strand_core::submodules::list(&path))
        .await
        .map_err(task_failed)?
}

/// Check out the recorded commits (initializing and cloning when needed); all submodules when `paths` is empty. Network operation, can be canceled
#[tauri::command]
pub(crate) async fn submodule_update(app: AppHandle, state: State<'_, AppState>, task_id: String, paths: Vec<String>) -> CmdResult<Written<()>> {
    net_task(app, &state, task_id, NetLog::None, move |p, c, pr| strand_core::submodules::update(p, &paths, c, pr)).await
}

/// Whether the git-lfs program is installed
#[tauri::command]
pub(crate) async fn lfs_installed(state: State<'_, AppState>) -> CmdResult<bool> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || strand_core::lfs::installed(&path))
        .await
        .map_err(task_failed)
}

/// Download the LFS contents of the current checkout (git lfs pull)
#[tauri::command]
pub(crate) async fn lfs_pull(app: AppHandle, state: State<'_, AppState>, task_id: String) -> CmdResult<Written<()>> {
    net_task(app, &state, task_id, NetLog::None, strand_core::lfs::pull).await
}

#[tauri::command]
pub(crate) async fn checks_config_get(state: State<'_, AppState>) -> CmdResult<strand_core::checks::ChecksInfo> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || strand_core::checks::config(&path))
        .await
        .map_err(task_failed)
}

#[tauri::command]
pub(crate) async fn checks_config_set(state: State<'_, AppState>, config: strand_core::checks::ChecksConfig) -> CmdResult<strand_core::checks::ChecksInfo> {
    let path = repo_path(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        strand_core::checks::set_config(&path, &config)?;
        Ok(strand_core::checks::config(&path))
    })
    .await
    .map_err(task_failed)?
}

/// Run a format or check. Runs outside the repository lock (may take tens of seconds); task_cancel cancels it.
#[tauri::command]
pub(crate) async fn checks_run(
    state: State<'_, AppState>,
    task_id: String,
    kind: strand_core::checks::CheckKind,
    files: Vec<String>,
) -> CmdResult<strand_core::checks::CheckRun> {
    let task_guard = TaskGuard::register(&state, task_id)?;
    let cancel = task_guard.cancel();
    let path = repo_path(&state)?;
    let r = tauri::async_runtime::spawn_blocking(move || {
        let c = strand_core::checks::config(&path).config;
        let cmd = match kind {
            strand_core::checks::CheckKind::Format => c.format_command,
            strand_core::checks::CheckKind::Check => c.check_command,
        };
        strand_core::checks::run(&path, kind, &cmd, &files, &cancel)
    })
    .await
    .map_err(task_failed)
    .and_then(|r| r);
    task_guard.finish();
    r
}
