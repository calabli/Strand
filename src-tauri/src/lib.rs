//! Desktop shell: registers the core layer as Tauri commands.
//!
//! Command names match the spec. All reads run on background threads so the UI thread isn't blocked (spec §15).
//! To add a command: implement and test it in the core layer → add a thin wrapper in its area under `commands/` → register it in `generate_handler!`
//! → add the matching function and types in the frontend's `src/api/commands.ts`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use strand_core::model::{
    ChangeScope, CommitDetail, FileDiff, GitInfo, LogPage, MergeMode, MergeResult, RefsList, RepoMode, RepoState, Selection, WorktreeStatus,
};
use strand_core::log_filter::{LogAuthor, LogFilter, LogSort};
use strand_core::commits::{CommitCaps, ResetMode};
use strand_core::stash::{ShelfEntry, StashEntry};
use strand_core::rebase::{RebaseRange, RebaseResult, Step};
use strand_core::oplog::{OpInfo, OpKind, OpList, OpScope, Snapshot};
use strand_core::conflict::{ChangeMark, FinishResult, MergeSession, Side};
use strand_core::remote::{self, Cancel, FetchResult, PullMode, PullResult, PushOptions, PushPreview};
use strand_core::terminal;
use strand_core::{CoreError, ErrorCode, Session};
use tauri::{AppHandle, Emitter, Manager, State};

mod commands;
mod windows;

use commands::{app, branches, changes, conflicts, history, network, project, stash, system};
use windows::WindowSession;

#[derive(Default)]
struct AppState {
    repo: Arc<Mutex<Option<Session>>>,
    /// Lightweight active repository path so background commands (`repo_path`) never block on long `Session` operations
    current_path: Arc<Mutex<Option<std::path::PathBuf>>>,
    /// Monotonic generation bumped on every `repo_open` so out-of-order opens and stale watcher events are discarded
    repo_gen: Arc<std::sync::atomic::AtomicU64>,
    /// File watching for the current repository; replaced when switching repositories, which stops the old one
    watcher: Arc<Mutex<Option<strand_core::watch::Watcher>>>,
    /// Long tasks in progress: (token_id, cancellation token) by the frontend's task_id
    tasks: Arc<Mutex<HashMap<String, (u64, Cancel)>>>,
    /// Only one network operation at a time
    net_busy: AtomicBool,
    /// The update found by the last check, kept for installing
    update: Mutex<Option<tauri_plugin_updater::Update>>,
    /// A downloaded update waiting to be installed: its signature and the package
    update_package: Mutex<Option<(String, Vec<u8>)>>,
}

struct TaskGuard {
    tasks: Arc<Mutex<HashMap<String, (u64, Cancel)>>>,
    task_id: String,
    seq: u64,
    cancel: Cancel,
    finished: bool,
}

impl TaskGuard {
    fn register(state: &AppState, task_id: String) -> CmdResult<Self> {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let cancel = Cancel::default();
        let mut t = state.tasks.lock().unwrap_or_else(|e| e.into_inner());
        if t.contains_key(&task_id) {
            return Err(CoreError::new(ErrorCode::RepoBusy, "同编号任务还在运行"));
        }
        t.insert(task_id.clone(), (seq, cancel.clone()));
        Ok(Self { tasks: state.tasks.clone(), task_id, seq, cancel, finished: false })
    }
    fn cancel(&self) -> Cancel {
        self.cancel.clone()
    }
    fn finish(mut self) {
        self.finished = true;
    }
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.cancel.cancel();
        }
        let mut t = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        if t.get(&self.task_id).is_some_and(|(s, _)| *s == self.seq) {
            t.remove(&self.task_id);
        }
    }
}

/// The `repo_changed` event the core layer pushes to the frontend (spec §2.2)
#[derive(Clone, Serialize)]
struct RepoChanged {
    scopes: Vec<ChangeScope>,
}

#[derive(Serialize)]
struct CommitCreated {
    id: String,
    state: RepoState,
    #[serde(skip_serializing_if = "Option::is_none")]
    op: Option<OpInfo>,}

type CmdResult<T> = Result<T, CoreError>;

/// Run `f` on the current repository on a background thread.
async fn with_repo<T, F>(state: &AppState, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Session) -> CmdResult<T> + Send + 'static,
{
    let repo = state.repo.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut guard = repo.lock().map_err(|_| CoreError::new(ErrorCode::RepoBusy, "上一个操作还没完成"))?;
        let s = guard.as_mut().ok_or_else(|| CoreError::new(ErrorCode::NoRepo, "还没有打开仓库"))?;
        f(s)
    })
    .await
    .map_err(task_failed)?
}

/// Detect system Git. The installer doesn't bundle Git; the frontend asks the user to install it when missing.
#[tauri::command]
async fn git_check() -> GitInfo {
    tauri::async_runtime::spawn_blocking(strand_core::git_cli::check)
        .await
        .unwrap_or_else(|_| strand_core::git_cli::check())
}

/// The repository path in the launch arguments: `strand --repo /path/to/repo` or `strand /path/to/repo`. Empty when absent.
#[tauri::command]
fn launch_path() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--repo" {
            return args.next().filter(|p| std::path::Path::new(p).is_dir());
        }
        if !a.starts_with('-') && std::path::Path::new(&a).is_dir() {
            return Some(a);
        }
    }
    None
}

/// Open a repository: read the log, compute the graph, return the repository state.
#[tauri::command]
async fn repo_open(app: AppHandle, state: State<'_, AppState>, path: String) -> CmdResult<RepoState> {
    let epoch = state.repo_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let repo_arc = state.repo.clone();
    let path_arc = state.current_path.clone();
    let watcher_arc = state.watcher.clone();
    let epoch_arc = state.repo_gen.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let session = Session::open(path)?;
        strand_core::console::note(&format!("打开仓库 {}", session.path().display()));
        let st = session.state()?;
        // Discard stale completion if a newer `repo_open` started while this one was loading
        if epoch_arc.load(Ordering::SeqCst) != epoch {
            return Ok(st);
        }
        let epoch_check = epoch_arc.clone();
        // A watch failure doesn't stop anything, there's just no automatic refresh
        let watcher = strand_core::watch::watch(session.path(), move |scopes| {
            if epoch_check.load(Ordering::SeqCst) == epoch {
                let _ = app.emit("repo_changed", RepoChanged { scopes });
            }
        })
        .ok();
        let mut rg = repo_arc.lock().unwrap_or_else(|e| e.into_inner());
        if epoch_arc.load(Ordering::SeqCst) != epoch {
            return Ok(st);
        }
        *path_arc.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.path().to_path_buf());
        *watcher_arc.lock().unwrap_or_else(|e| e.into_inner()) = watcher;
        *rg = Some(session);
        Ok::<_, CoreError>(st)
    })
    .await
    .map_err(task_failed)?
}

#[tauri::command]
async fn repo_state(state: State<'_, AppState>) -> CmdResult<RepoState> {
    with_repo(&state, |s| s.state()).await
}

/// Re-read the log (call after the repository is changed externally; afterwards file watching triggers it).
#[tauri::command]
async fn repo_reload(state: State<'_, AppState>) -> CmdResult<RepoState> {
    with_repo(&state, |s| {
        s.reload()?;
        s.state()
    })
    .await
}

#[derive(Serialize)]
struct Refreshed {
    state: RepoState,
    /// Refs or HEAD changed and the log was re-read; when false the UI doesn't need to fetch the log again
    changed: bool,
}

/// Refresh triggered by file watching: don't re-read the log when refs and HEAD are unchanged (Strand's own writes have already read it)
#[tauri::command]
async fn repo_refresh(state: State<'_, AppState>) -> CmdResult<Refreshed> {
    with_repo(&state, |s| {
        let changed = s.reload_if_changed()?;
        Ok(Refreshed { state: s.state()?, changed })
    })
    .await
}

/// Log paging, optionally with filtering and sorting (spec §5.1).
///
/// Path filtering runs `git rev-list` over the whole history once, which takes seconds on large repositories; it's done outside the repository lock
/// so other commands aren't blocked, and the result goes into the core layer's cache.
#[tauri::command]
async fn log_query(
    state: State<'_, AppState>,
    filter: Option<LogFilter>,
    sort: Option<LogSort>,
    offset: usize,
    limit: usize,
) -> CmdResult<LogPage> {
    let f = filter.unwrap_or_default();
    let sort = sort.unwrap_or_default();
    // Path filtering runs on a core background thread; while unfinished, return the results so far marked partial (spec §15)
    with_repo(&state, move |s| s.log_query(&f, sort, offset, limit)).await
}

/// Options for the author filter (spec §5.1)
#[tauri::command]
async fn log_authors(state: State<'_, AppState>) -> CmdResult<Vec<LogAuthor>> {
    with_repo(&state, |s| s.log_authors()).await
}

/// Worktree changes and untracked files (spec §4.10)
#[tauri::command]
async fn status_get(state: State<'_, AppState>) -> CmdResult<WorktreeStatus> {
    with_repo(&state, |s| s.status()).await
}

#[tauri::command]
async fn diff_worktree(state: State<'_, AppState>, path: String, ignore_ws: Option<bool>, context: Option<u32>) -> CmdResult<FileDiff> {
    with_repo(&state, move |s| s.diff_worktree(&path, ignore_ws.unwrap_or(false), context.unwrap_or(3))).await
}

/// Commit the checked files and refresh the log. Returns the new commit's id and the repository state.
#[tauri::command]
async fn commit_create(state: State<'_, AppState>, repo: String, message: String, selection: Selection, sign_off: Option<bool>, author: Option<String>, no_verify: Option<bool>) -> CmdResult<CommitCreated> {
    with_repo(&state, move |s| {
        check_repo(s, &repo)?;
        let title = message.lines().next().unwrap_or("").trim().to_string();
        let r = s.run_op_reload(&format!("提交“{}”", short(&title)), OpKind::Commit, |s| s.commit_create_with(&message, &selection, sign_off.unwrap_or(false), author.as_deref(), no_verify.unwrap_or(false)));
        let (id, op) = r?;
        Ok(CommitCreated { id, state: s.state()?, op })
    })
    .await
}

/// Amend the last commit (spec §4.5): an empty message keeps the original
#[tauri::command]
async fn commit_amend(state: State<'_, AppState>, repo: String, message: Option<String>, selection: Selection, sign_off: Option<bool>, author: Option<String>, no_verify: Option<bool>) -> CmdResult<CommitCreated> {
    with_repo(&state, move |s| {
        check_repo(s, &repo)?;
        let head = s.state()?.head.commit.unwrap_or_default();
        let label = format!("修订{}", title_of(s, &head));
        let r = s.run_op_reload(&label, OpKind::Commit, |s| s.commit_amend_with(message.as_deref(), &selection, sign_off.unwrap_or(false), author.as_deref(), no_verify.unwrap_or(false)));
        let (id, op) = r?;
        Ok(CommitCreated { id, state: s.state()?, op })
    })
    .await
}

/// Common Git settings (identity, proxy, line endings, default branch) in global and this repository's scope; works without an open repository
#[tauri::command]
async fn git_config_get(state: State<'_, AppState>) -> CmdResult<Vec<strand_core::gitconfig::ConfigValue>> {
    let repo = repo_path(&state).ok();
    tauri::async_runtime::spawn_blocking(move || strand_core::gitconfig::config_read(repo.as_deref()))
        .await
        .map_err(task_failed)?
}

/// Set one setting; an empty value removes it from that scope. Not recorded in the op log (config isn't undoable)
#[tauri::command]
async fn git_config_set(state: State<'_, AppState>, scope: strand_core::gitconfig::ConfigScope, key: String, value: Option<String>) -> CmdResult<Vec<strand_core::gitconfig::ConfigValue>> {
    let repo = repo_path(&state).ok();
    tauri::async_runtime::spawn_blocking(move || {
        strand_core::gitconfig::config_write(repo.as_deref(), scope, &key, value.as_deref())?;
        strand_core::gitconfig::config_read(repo.as_deref())
    })
    .await
    .map_err(task_failed)?
}

/// Turn the proxy on or off in a scope; off keeps the address (in strand.httpProxy / strand.httpsProxy)
#[tauri::command]
async fn git_proxy_enable(state: State<'_, AppState>, scope: strand_core::gitconfig::ConfigScope, on: bool) -> CmdResult<Vec<strand_core::gitconfig::ConfigValue>> {
    let repo = repo_path(&state).ok();
    tauri::async_runtime::spawn_blocking(move || {
        strand_core::gitconfig::proxy_enable(repo.as_deref(), scope, on)?;
        strand_core::gitconfig::config_read(repo.as_deref())
    })
    .await
    .map_err(task_failed)?
}

/// For writing messages: message history, commit template, current identity
#[tauri::command]
async fn compose_info(state: State<'_, AppState>) -> CmdResult<strand_core::compose::ComposeInfo> {
    with_repo(&state, |s| s.compose_info()).await
}

/// Changelists (Strand's own grouping, stored in .git/strand/changelists.json)
#[tauri::command]
async fn changelists_get(state: State<'_, AppState>) -> CmdResult<strand_core::compose::Changelists> {
    with_repo(&state, |s| s.changelists_get()).await
}

#[tauri::command]
async fn changelists_set(state: State<'_, AppState>, lists: strand_core::compose::Changelists) -> CmdResult<strand_core::compose::Changelists> {
    with_repo(&state, move |s| s.changelists_set(lists)).await
}

#[tauri::command]
async fn commit_detail(state: State<'_, AppState>, id: String) -> CmdResult<CommitDetail> {
    with_repo(&state, move |s| s.commit_detail(&id)).await
}

#[tauri::command]
async fn diff_commit(state: State<'_, AppState>, id: String, path: String, context: Option<u32>) -> CmdResult<FileDiff> {
    with_repo(&state, move |s| s.diff_commit_ctx(&id, &path, context.unwrap_or(3))).await
}

// ---------- Branches and tags (spec §6) ----------
// Re-read the log after write operations and return the latest repository state.

/// Run a write operation, then refresh the log, returning the operation result and repository state.
async fn write_op<T, F>(state: &AppState, f: F) -> CmdResult<Written<T>>
where
    T: Send + Serialize + 'static,
    F: FnOnce(&mut Session) -> CmdResult<T> + Send + 'static,
{
    with_repo(state, move |s| {
        let result = f(s);
        // A failed operation may still have changed the repository (e.g. a merge stopped on conflicts), so refresh anyway
        reload_after_write(s);
        Ok(Written { result: result?, state: s.state()?, op: None, note: None })
    })
    .await
}

/// Re-read the log after a write. A failure here must not replace the write's own result.
fn reload_after_write(s: &mut Session) {
    if let Err(e) = s.reload() {
        strand_core::console::note(&format!("重新读取仓库失败：{}", e.message));
    }
}

/// Restore the changes auto-shelved before a pull. A failure is reported with the result rather than replacing it.
fn unshelve_note(s: &Session) -> Option<String> {
    s.pull_unshelve().unwrap_or_else(|e| Some(format!("放回拉取前的改动失败，改动还在暂存架里：{}", e.message)))
}

/// Refuse a command made for a repository that has been switched away from meanwhile
fn check_repo(s: &Session, repo: &str) -> CmdResult<()> {
    if s.path().to_string_lossy() != repo {
        return Err(CoreError::new(ErrorCode::StateDiverged, "仓库已切换，没有提交"));
    }
    Ok(())
}

/// Write operations recorded in the op log (spec §11): the return value carries `op`, which the frontend uses for a toast with an undo icon
async fn logged_op<T, F>(state: &AppState, label: String, kind: OpKind, f: F) -> CmdResult<Written<T>>
where
    T: Send + Serialize + 'static,
    F: FnOnce(&mut Session) -> CmdResult<T> + Send + 'static,
{
    with_repo(state, move |s| {
        // The after snapshot and the log re-read run at the same time (spec §15)
        let r = s.run_op_reload(&label, kind, f);
        let (result, op) = r?;
        Ok(Written { result, state: s.state()?, op, note: None })
    })
    .await
}

/// Same as `logged_op`, also recording untracked files or worktrees per `scope` (snapshots only cover tracked files) so these operations can be undone too
async fn logged_op_scoped<T, F>(state: &AppState, label: String, kind: OpKind, scope: OpScope, f: F) -> CmdResult<Written<T>>
where
    T: Send + Serialize + 'static,
    F: FnOnce(&mut Session) -> CmdResult<T> + Send + 'static,
{
    with_repo(state, move |s| {
        let r = s.run_op_scoped(&label, kind, &scope, f);
        reload_after_write(s);
        let (result, op) = r?;
        Ok(Written { result, state: s.state()?, op, note: None })
    })
    .await
}

/// Same as `logged_op_scoped`, computing the label and scope inside the same repository lock to prevent TOCTOU races
async fn logged_op_scoped_by<T, P, F>(state: &AppState, kind: OpKind, prep: P, f: F) -> CmdResult<Written<T>>
where
    T: Send + Serialize + 'static,
    P: FnOnce(&Session) -> CmdResult<(String, OpScope)> + Send + 'static,
    F: FnOnce(&mut Session) -> CmdResult<T> + Send + 'static,
{
    with_repo(state, move |s| {
        let (label, scope) = prep(s)?;
        let r = s.run_op_scoped(&label, kind, &scope, f);
        reload_after_write(s);
        let (result, op) = r?;
        Ok(Written { result, state: s.state()?, op, note: None })
    })
    .await
}

/// Same as `logged_op`, but the log label needs a repository read first (e.g. to use a commit title)
async fn logged_op_by<T, L, F>(state: &AppState, kind: OpKind, label: L, f: F) -> CmdResult<Written<T>>
where
    T: Send + Serialize + 'static,
    L: FnOnce(&Session) -> String + Send + 'static,
    F: FnOnce(&mut Session) -> CmdResult<T> + Send + 'static,
{
    with_repo(state, move |s| {
        let label = label(s);
        // The after snapshot and the log re-read run at the same time (spec §15)
        let r = s.run_op_reload(&label, kind, f);
        let (result, op) = r?;
        Ok(Written { result, state: s.state()?, op, note: None })
    })
    .await
}

/// A commit's title, used in op log labels
fn title_of(s: &Session, id: &str) -> String {
    s.commit_title(id).map(|t| format!("“{}”", short(&t))).unwrap_or_else(|| id.chars().take(7).collect())
}

/// A stash's message for a label; empty when it is gone
fn stash_label(s: &Session, id: &str) -> String {
    s.stash_list().ok().and_then(|l| l.into_iter().find(|e| e.id == id)).map(|e| short(&e.message)).unwrap_or_default()
}

/// A commit title shown in toasts, truncated when too long
fn short(t: &str) -> String {
    if t.chars().count() > 40 { format!("{}…", t.chars().take(40).collect::<String>()) } else { t.to_string() }
}

#[derive(Serialize)]
struct Written<T> {
    result: T,
    state: RepoState,
    /// The op log entry written by this operation; omitted when nothing was logged (no change, unresolved conflicts, read-only)
    #[serde(skip_serializing_if = "Option::is_none")]
    op: Option<OpInfo>,
    /// Extra notes for the user, e.g. auto-shelved changes couldn't be restored after a pull (spec §7.2)
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

// ---------- Remote operations (spec §7) ----------
// Network operations don't hold the repository lock: take the path first so the UI can still read the log and diffs while they run; refresh the log afterwards.
// The frontend generates a task_id per operation; progress is pushed via task_progress events and task_cancel cancels it.

#[derive(Clone, Serialize)]
struct TaskProgress {
    task_id: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    percent: Option<u8>,
}

fn repo_path(state: &AppState) -> CmdResult<std::path::PathBuf> {
    state
        .current_path
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| CoreError::new(ErrorCode::NoRepo, "还没有打开仓库"))
}

/// Run a network task: register the cancellation token, forward progress (at most every 100 ms), refresh the log at the end.
/// How network operations are written to the op log
enum NetLog {
    None,
    /// Pull: the before snapshot; when stopped on conflicts, write after conflict resolution finishes
    Pull(String, Box<Snapshot>),
    /// Push: only shown on the timeline
    Push(String),
}

struct NetBusyGuard<'a>(&'a AtomicBool);
impl Drop for NetBusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn acquire_net(state: &AppState) -> CmdResult<NetBusyGuard<'_>> {
    if state.net_busy.swap(true, Ordering::SeqCst) {
        return Err(CoreError::new(ErrorCode::RepoBusy, "上一个网络操作还没完成"));
    }
    Ok(NetBusyGuard(&state.net_busy))
}

/// Send a task's progress to the window, at most ten times a second
fn progress_emitter(app: AppHandle, task_id: String) -> impl Fn(remote::Progress) {
    let last = Mutex::new(Instant::now() - Duration::from_secs(1));
    move |p: remote::Progress| {
        let mut l = last.lock().unwrap_or_else(|e| e.into_inner());
        if l.elapsed() >= Duration::from_millis(100) {
            *l = Instant::now();
            let _ = app.emit("task_progress", TaskProgress { task_id: task_id.clone(), text: p.text, percent: p.percent });
        }
    }
}

async fn net_task<T, F>(app: AppHandle, state: &AppState, task_id: String, log: NetLog, f: F) -> CmdResult<Written<T>>
where
    T: Send + Serialize + 'static,
    F: FnOnce(&std::path::Path, &Cancel, &dyn Fn(remote::Progress)) -> CmdResult<T> + Send + 'static,
{
    let _guard = acquire_net(state)?;
    let task_guard = TaskGuard::register(state, task_id.clone())?;
    let path = repo_path(state)?;
    net_task_with(app, state, task_guard, path, task_id, log, f).await
}

async fn net_task_with<T, F>(
    app: AppHandle,
    state: &AppState,
    task_guard: TaskGuard,
    orig_path: std::path::PathBuf,
    task_id: String,
    log: NetLog,
    f: F,
) -> CmdResult<Written<T>>
where
    T: Send + Serialize + 'static,
    F: FnOnce(&std::path::Path, &Cancel, &dyn Fn(remote::Progress)) -> CmdResult<T> + Send + 'static,
{
    let cancel = task_guard.cancel();
    let tid = task_id.clone();
    let run_path = orig_path.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let progress = progress_emitter(app.clone(), tid.clone());
        f(&run_path, &cancel, &progress)
    })
    .await
    .map_err(task_failed)
    .and_then(|r| r);
    task_guard.finish();
    // Keep `_guard` (net_busy) held until post-network unshelve/oplog/reload finishes so concurrent pulls can't race on `pull-shelf`
    let ok = result.is_ok();
    let old_path = orig_path.clone();
    let (st, op, note, left_behind) = with_repo(state, move |s| {
        if orig_path != s.path() {
            // The user switched repositories while the network task was running: leave the new one alone and hand the
            // pull's post-steps back, to run on the original repository outside this lock
            return Ok((s.state()?, None, None, Some(log)));
        }
        // When the pull ends (not stopped in a conflict), restore the changes auto-shelved before it, then write the op log (spec §7.2)
        let note = if matches!(log, NetLog::Pull(..)) { unshelve_note(s) } else { None };
        let logged = match log {
            NetLog::Pull(label, before) => s.op_end(&label, OpKind::Pull, *before),
            NetLog::Push(label) if ok => s.op_note(&label, OpKind::Push).map(Some),
            _ => Ok(None),
        };
        let op = logged.unwrap_or_else(|e| {
            strand_core::console::note(&format!("写操作日志失败：{}", e.message));
            None
        });
        reload_after_write(s);
        Ok((s.state()?, op, note, None))
    })
    .await?;
    let mut note = note;
    // Finish a pull of the repository the user switched away from: restore its auto-shelved changes and write its op log
    // entry on a session of its own, so commands for the newly opened repository don't wait for it
    if let Some(NetLog::Pull(label, before)) = left_behind {
        note = tauri::async_runtime::spawn_blocking(move || match Session::open(&old_path) {
            Ok(mut orig) => {
                let note = unshelve_note(&orig);
                if let Err(e) = orig.op_end(&label, OpKind::Pull, *before) {
                    strand_core::console::note(&format!("写操作日志失败：{}", e.message));
                }
                note
            }
            Err(e) => Some(format!("原来的仓库打不开，拉取前的改动还在它的暂存架里：{}", e.message)),
        })
        .await
        .unwrap_or_default();
    }
    Ok(Written { result: result?, state: st, op, note })
}

/// The default menu, minus "Close Window" (⌘W): the page handles ⌘W, closing the open file tab first, like an IDE's
/// editor tabs, and the window (window_close) only when no file tab is shown
fn setup_menu(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind};
    let menu = Menu::default(app)?;
    for item in menu.items()? {
        if let MenuItemKind::Submenu(sub) = item {
            for (i, it) in sub.items()?.into_iter().enumerate() {
                let MenuItemKind::Predefined(p) = &it else { continue };
                let text = p.text().unwrap_or_default();
                if text == "Close Window" {
                    sub.remove(p)?;
                } else if text.starts_with("Quit") {
                    // Strand's own Quit (same name and ⌘Q): the window asks about unsaved edits before the app exits
                    sub.remove(p)?;
                    let quit = MenuItem::with_id(app, "strand-quit", text, true, Some("CmdOrCtrl+Q"))?;
                    sub.insert(&quit, i)?;
                }
            }
        }
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, e| {
        if e.id() == "strand-quit" {
            windows::request_quit(app);
        }
    });
    Ok(())
}

// ---------- Pull / merge requests (GitHub, GitLab) ----------

/// A blocking task panicked or was cancelled
fn task_failed(e: tauri::Error) -> CoreError {
    CoreError::git("后台任务异常结束", e)
}

/// Start a program that outlives the command, collecting its exit status so it doesn't stay behind as a zombie
pub(crate) fn spawn_reaped(cmd: &mut std::process::Command) -> std::io::Result<()> {
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> CmdResult<T> + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(task_failed)?
}

fn hosting_or_err(path: &std::path::Path) -> CmdResult<strand_core::hosting::Hosting> {
    strand_core::hosting::hosting_at(path).ok_or_else(|| CoreError::new(ErrorCode::NotFound, "远程仓库不在 GitHub 或 GitLab 上"))
}

// ---------- Worktrees (spec §6.6) and cloning ----------

fn short_path(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string())
}

// ---------- Conflict resolution (spec §8) ----------
// Marks are kept in the frontend; applying a file passes all of that file's marks.

/// Finish or skip one step of conflict resolution. When the whole merge (or pull, rebase) ends, write it as one op log entry.
async fn finish_op<F>(state: &AppState, f: F) -> CmdResult<Written<FinishResult>>
where
    F: FnOnce(&mut Session) -> CmdResult<FinishResult> + Send + 'static,
{
    with_repo(state, move |s| {
        let r = f(s);
        // The pull's conflict resolution finished: restore the changes auto-shelved before the pull (pull_unshelve does nothing while unfinished)
        let note = if r.is_ok() { unshelve_note(s) } else { None };
        let op = if r.is_ok() {
            s.op_finish_pending().unwrap_or_else(|e| {
                strand_core::console::note(&format!("写操作日志失败：{}", e.message));
                None
            })
        } else {
            None
        };
        reload_after_write(s);
        Ok(Written { result: r?, state: s.state()?, op, note })
    })
    .await
}

// ---------- Compare, patches, browsing a revision (spec §10.3–10.5) ----------

/// The settings every window shares (`strand_core::shared_settings`): `settings.json` in the app data folder
/// (`settings-dev.json` for debug builds, so test runs don't change an installed copy's)
fn shared_settings_file(app: &AppHandle) -> CmdResult<std::path::PathBuf> {
    let name = if cfg!(debug_assertions) { "settings-dev.json" } else { "settings.json" };
    app.path().app_data_dir().map(|d| d.join(name)).map_err(|e| CoreError::git("找不到应用数据文件夹", e))
}

/// Kept alive for the life of the process
struct SharedWatch(#[allow(dead_code)] Mutex<notify::RecommendedWatcher>);

/// Tell this process's windows ("shared-settings") whenever the shared settings file changes, so a window in the
/// background follows another window's change right away. Without a watcher, windows still catch up on focus.
fn setup_shared_watch(app: &AppHandle) {
    let Ok(file) = shared_settings_file(app) else { return };
    let (Some(dir), Some(name)) = (file.parent().map(|d| d.to_path_buf()), file.file_name().map(|n| n.to_os_string())) else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let handle = app.clone();
    let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if res.is_ok_and(|ev| ev.paths.iter().any(|p| p.file_name() == Some(name.as_os_str()))) {
            let _ = handle.emit("shared-settings", ());
        }
    });
    let Ok(mut w) = watcher else { return };
    use notify::Watcher;
    if w.watch(&dir, notify::RecursiveMode::NonRecursive).is_ok() {
        app.manage(SharedWatch(Mutex::new(w)));
    }
}

/// Where preview plugins live: the app's data folder, `plugins/<id>/`
fn plugins_dir(app: &AppHandle) -> CmdResult<std::path::PathBuf> {
    app.path().app_data_dir().map(|d| d.join("plugins")).map_err(|e| CoreError::git("找不到应用数据文件夹", e))
}

/// Serves plugin pages at strand-plugin://localhost/<id>/<file> (http://strand-plugin.localhost/... on Windows).
/// Only files inside that plugin's folder; every page gets a per-plugin policy with no network access.
fn plugin_protocol(app: &AppHandle, req: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    let not_found = || tauri::http::Response::builder().status(404).body(Vec::new()).unwrap_or_default();
    if req.method() != tauri::http::Method::GET {
        return not_found();
    }
    let expected_host = if cfg!(windows) { "strand-plugin.localhost" } else { "localhost" };
    if req.uri().host() != Some(expected_host) {
        return not_found();
    }
    let Ok(root) = plugins_dir(app) else { return not_found() };
    let raw = req.uri().path();
    let path = percent_decode(raw);
    let Some(plugin_id) = path.trim_start_matches('/').split('/').next().filter(|s| !s.is_empty()) else { return not_found() };
    let Some(file) = strand_core::preview::plugin_file(&root, &path) else { return not_found() };
    let Ok(meta) = std::fs::metadata(&file) else { return not_found() };
    if !meta.is_file() || meta.len() > 20 << 20 {
        return not_found();
    }
    let Ok(body) = std::fs::read(&file) else { return not_found() };
    let own = if cfg!(windows) {
        format!("http://strand-plugin.localhost/{plugin_id}/")
    } else {
        format!("strand-plugin://localhost/{plugin_id}/")
    };
    let csp = format!(
        "default-src 'none'; base-uri 'none'; form-action 'none'; script-src {own} 'unsafe-inline' 'wasm-unsafe-eval'; style-src {own} 'unsafe-inline'; img-src {own} data: blob:; font-src {own} data:; media-src blob: data:; worker-src blob:"
    );
    tauri::http::Response::builder()
        .header("Content-Type", strand_core::preview::mime_of(&file))
        .header("Content-Security-Policy", csp)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .body(body)
        .unwrap_or_else(|_| not_found())
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        // Works on bytes: a "%" followed by non-ASCII never splits a character
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        if let Some(v) = hex {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const MAX_PATCH_FILE_BYTES: u64 = 20 << 20;

#[derive(Clone, Serialize)]
struct PatchFileText {
    text: String,
    name: String,
}

fn read_bounded_text(path: &std::path::Path) -> CmdResult<PatchFileText> {
    use std::io::Read;
    let meta = std::fs::metadata(path).map_err(|e| CoreError::git("读取文件失败", e))?;
    if !meta.is_file() {
        return Err(CoreError::new(ErrorCode::InvalidRange, "只能读取普通文件"));
    }
    if meta.len() > MAX_PATCH_FILE_BYTES {
        return Err(CoreError::new(ErrorCode::InvalidRange, "文件太大（超过 20 MB）"));
    }
    let f = std::fs::File::open(path).map_err(|e| CoreError::git("读取文件失败", e))?;
    let mut b = Vec::new();
    f.take(MAX_PATCH_FILE_BYTES + 1).read_to_end(&mut b).map_err(|e| CoreError::git("读取文件失败", e))?;
    if b.len() as u64 > MAX_PATCH_FILE_BYTES {
        return Err(CoreError::new(ErrorCode::InvalidRange, "文件太大（超过 20 MB）"));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(PatchFileText { text: strand_core::lossless::decode(&b), name })
}

// ---------- When credentials are needed (spec §7.5) ----------

/// Requests waiting for the user's answer: id → channel handing the answer back to askpass
static AUTH_WAIT: Mutex<Option<HashMap<String, std::sync::mpsc::Sender<Option<String>>>>> = Mutex::new(None);

#[derive(Serialize, Clone)]
struct AuthEvent {
    request_id: String,
    prompt: String,
    secret: bool,
}

/// When git needs input, ask the UI through askpass: emit `auth_required` and wait for `auth_reply`;
/// when the user presses stop (task cancelled), close the input box (`auth_closed`) and treat it as cancelled.
fn setup_askpass(app: AppHandle) {
    if let Ok(exe) = std::env::current_exe() {
        strand_core::askpass::set_program(exe);
    }
    let seq = std::sync::atomic::AtomicU64::new(0);
    strand_core::askpass::set_asker(Arc::new(move |req, cancel| {
        let id = format!("auth-{}", seq.fetch_add(1, Ordering::SeqCst) + 1);
        let (tx, rx) = std::sync::mpsc::channel();
        AUTH_WAIT.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(id.clone(), tx);
        if app.emit("auth_required", AuthEvent { request_id: id.clone(), prompt: req.prompt.clone(), secret: req.secret }).is_err() {
            if let Some(m) = AUTH_WAIT.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                m.remove(&id);
            }
            return None;
        }
        let deadline = Instant::now() + Duration::from_secs(300);
        let answer = loop {
            if cancel.is_cancelled() || Instant::now() >= deadline {
                let _ = app.emit("auth_closed", id.clone());
                break None;
            }
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(a) => break a,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => {
                    let _ = app.emit("auth_closed", id.clone());
                    break None;
                }
            }
        };
        if let Some(m) = AUTH_WAIT.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            m.remove(&id);
        }
        answer
    }));
}

/// Console (spec §5.8): new entries emit a `console_line` event; the same content is written to the app log directory (kept 7 days)
fn setup_console(app: AppHandle) {
    use tauri::Manager;
    if let Ok(dir) = app.path().app_log_dir() {
        strand_core::console::set_log_dir(dir);
    }
    strand_core::console::set_sink(Arc::new(move |e| {
        let _ = app.emit("console_line", e);
    }));
}

// ---------- App updates ----------
// Releases on GitHub carry latest.json and signed update packages; the updater checks it, verifies the signature
// with the public key in tauri.conf.json, installs, and restarts. STRAND_UPDATE_ENDPOINT overrides the endpoint (for testing).

#[derive(Clone, Serialize)]
struct UpdateInfo {
    version: String,
    current: String,
    notes: Option<String>,
    /// RFC 3339
    date: Option<String>,
}

#[derive(Clone, Serialize)]
struct UpdateProgress {
    downloaded: u64,
    total: Option<u64>,
}

fn updater(app: &AppHandle) -> CmdResult<tauri_plugin_updater::Updater> {
    use tauri_plugin_updater::UpdaterExt;
    let err = |e: tauri_plugin_updater::Error| CoreError::new(ErrorCode::Network, "检查更新失败").with_detail(serde_json::json!({ "source": e.to_string() }));
    #[allow(unused_mut)]
    let mut b = app.updater_builder().timeout(Duration::from_secs(30)).on_before_exit({
        // On Windows installing exits the app right away: have the open repository come back on the next launch
        let app = app.clone();
        move || {
            app.state::<WindowSession>().prepare_exit(&app);
            app.cleanup_before_exit();
        }
    });
    #[cfg(debug_assertions)]
    if let Some(u) = std::env::var("STRAND_UPDATE_ENDPOINT").ok().and_then(|u| u.parse().ok()) {
        b = b.endpoints(vec![u]).map_err(err)?;
    }
    b.build().map_err(err)
}

fn update_failed(e: &tauri_plugin_updater::Error) -> CoreError {
    let source = e.to_string();
    let msg = if source.to_lowercase().contains("signature") {
        "更新包的签名对不上，没有安装（可能被替换过）"
    } else {
        "下载或安装更新失败"
    };
    CoreError::new(ErrorCode::Network, msg).with_detail(serde_json::json!({ "source": source }))
}

/// The update found by the last check, and the lock that lets only one window download or install at a time
fn update_turn(app: &AppHandle, state: &AppState) -> CmdResult<(tauri_plugin_updater::Update, windows::UpdateInstallGuard)> {
    let guard = app.state::<WindowSession>().try_lock_update_install(app).ok_or_else(|| CoreError::new(ErrorCode::RepoBusy, "另一个窗口正在下载或安装更新"))?;
    let update = state
        .update
        .lock()
        .map_err(|_| CoreError::new(ErrorCode::RepoBusy, "更新状态不可用"))?
        .clone()
        .ok_or_else(|| CoreError::new(ErrorCode::NotFound, "没有可以安装的更新，先检查更新"))?;
    Ok((update, guard))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// `adopted`: the login shell's PATH was merged in at startup, and how many ms it took (written to the console and log to help tell which git is used)
pub fn run(adopted: Option<u128>) {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        // Remember the window's size, position and maximized state between launches
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_uri_scheme_protocol("strand-plugin", |ctx, req| plugin_protocol(ctx.app_handle(), &req))
        .manage(AppState::default())
        .manage(WindowSession::default())
        .manage(Arc::new(terminal::Terminals::default()))
        .on_window_event(|w, e| match e {
            tauri::WindowEvent::Focused(true) => w.app_handle().state::<WindowSession>().focused(w.app_handle()),
            tauri::WindowEvent::Destroyed => w.app_handle().state::<WindowSession>().leave(w.app_handle()),
            tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) => {
                // Read dropped .patch / .diff files on the Rust side so arbitrary file read IPC is never needed
                if let Some(p) = paths.iter().find(|p| {
                    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("patch") || e.eq_ignore_ascii_case("diff"))
                }).cloned() {
                    let app = w.app_handle().clone();
                    tauri::async_runtime::spawn_blocking(move || match read_bounded_text(&p) {
                        Ok(payload) => {
                            let _ = app.emit("patch_dropped", payload);
                        }
                        Err(err) => {
                            let _ = app.emit("patch_drop_error", err.message);
                        }
                    });
                }
            }
            _ => {}
        })
        .setup(move |app| {
            setup_askpass(app.handle().clone());
            setup_console(app.handle().clone());
            setup_menu(app.handle())?;
            setup_shared_watch(app.handle());
            WindowSession::start(app.handle());
            if let Some(ms) = adopted {
                strand_core::console::note(&format!("从访达启动：使用登录 shell 的 PATH（读取用了 {ms} ms）"));
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            system::term_open,
            system::term_write,
            system::term_ack,
            system::term_resize,
            system::term_close,
            system::term_busy,
            git_check,
            launch_path,
            app::console_tail,
            app::console_clear,
            repo_open,
            repo_state,
            repo_reload,
            repo_refresh,
            branches::branch_squash_message,
            log_query,
            commit_amend,
            history::blame_file,
            history::compare,
            history::diff_compare,
            history::patch_commit,
            history::patch_worktree,
            history::commit_tree,
            history::project_files,
            history::file_text,
            history::patch_open_dialog,
            changes::patch_preview,
            history::reflog_refs,
            history::bisect_status,
            history::bisect_mark,
            history::bisect_reset,
            network::remote_list,
            network::remote_add,
            network::remote_remove,
            network::remote_rename,
            network::remote_set_url,
            history::commit_signature,
            history::signing_config,
            history::signing_set,
            history::reflog,
            changes::patch_apply,
            changes::save_worktree_file,
            changes::paste_markdown_image,
            history::file_bytes,
            history::text_diff,
            history::clipboard_text,
            history::file_history,
            history::file_diff_versions,
            history::commit_change_matches,
            history::project_search,
            history::patch_save_dialog,
            changes::changes_discard,
            changes::line_rollbacks,
            changes::rollback_line,
            changes::commit_files_apply,
            changes::file_restore,
            changes::untracked_add,
            changes::untracked_ignore,
            changes::untracked_delete,
            history::rebase_range,
            history::rebase_apply,
            changes::commit_fixup,
            stash::stash_list,
            stash::stash_files,
            stash::stash_push,
            stash::stash_apply,
            stash::stash_drop,
            stash::shelf_list,
            stash::shelf_files,
            stash::shelf_diff,
            stash::shelf_save,
            stash::shelf_restore,
            stash::shelf_delete,
            stash::shelf_rename,
            history::commit_caps,
            history::commit_cherry_pick,
            history::commit_revert,
            history::commit_reset,
            history::commit_undo,
            history::commit_reword,
            history::commit_drop,
            history::oplog_list,
            history::oplog_undo,
            history::oplog_redo,
            log_authors,
            status_get,
            diff_worktree,
            commit_create,
            commit_detail,
            compose_info,
            git_config_get,
            git_config_set,
            git_proxy_enable,
            app::update_check,
            app::update_download,
            app::update_install,
            app::update_closes_windows,
            changelists_get,
            changelists_set,
            diff_commit,
            branches::refs_list,
            branches::log_locate,
            branches::branch_create,
            branches::branch_switch,
            branches::branch_rename,
            branches::branch_delete,
            branches::branch_merge,
            branches::branch_merge_into,
            branches::prefs_set_favorite,
            branches::branch_rebase_plan,
            branches::branch_rebase,
            branches::merge_abort,
            branches::branch_checkout_remote,
            branches::checkout_detached,
            branches::tag_create,
            branches::tag_delete,
            network::task_cancel,
            project::checks_config_get,
            branches::worktree_add,
            branches::worktree_remove,
            network::repo_clone,
            project::checks_config_set,
            project::checks_run,
            network::remote_fetch,
            project::submodule_list,
            project::submodule_update,
            project::lfs_installed,
            project::lfs_pull,
            system::window_close,
            system::open_new_window,
            system::trust_folder,
            system::notify,
            changes::untracked_delete_all,
            stash::stash_branch,
            system::window_set_title,
            network::remote_branch_delete,
            network::remote_tag_delete,
            network::branch_set_upstream,
            system::file_reveal,
            history::file_textconv,
            app::settings_shared_get,
            app::settings_shared_set,
            app::preview_plugins,
            app::preview_plugin_sample,
            app::preview_plugins_open,
            system::file_open,
            system::repo_terminal,
            branches::merged_branches,
            project::contributions,
            project::code_lines,
            project::complexity,
            project::sparse_state,
            project::sparse_dirs,
            project::sparse_set,
            project::hooks_list,
            project::hook_read,
            project::hook_write,
            project::hook_enable,
            project::hook_try,
            project::repo_size,
            project::repo_gc,
            project::rerere_get,
            project::rerere_set,
            project::hosting_info,
            project::hosting_set_token,
            project::pr_list,
            project::pr_checks,
            project::pr_create,
            branches::branches_delete,
            network::remote_pull,
            network::remote_pull_preview,
            network::remote_push_preview,
            network::remote_push,
            network::tag_push,
            conflicts::merge_session,
            conflicts::merge_apply_file,
            conflicts::merge_take_file,
            conflicts::merge_finish,
            conflicts::merge_skip,
            app::auth_reply,
            system::session_register,
            system::session_restore,
            system::app_quit,
        ])
        .build(tauri::generate_context!())
        .expect("启动 Strand 失败")
        .run(|app, event| {
            // Quitting from the Dock or the system while a window is open: let the window ask about unsaved edits.
            // (Closing the last window, or app_quit, exits normally.)
            if let tauri::RunEvent::ExitRequested { code: None, api, .. } = event
                && !app.webview_windows().is_empty()
                && !app.state::<WindowSession>().quitting.load(Ordering::SeqCst)
            {
                api.prevent_exit();
                windows::request_quit(app);
            }
        });
}
