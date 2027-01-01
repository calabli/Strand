//! Windows, sessions, opening files and terminals.

use crate::*;

/// Record the repository open in this window (restored on the next launch)
#[tauri::command]
pub(crate) fn session_register(app: AppHandle, path: String) {
    app.state::<WindowSession>().register(&app, path);
}

/// At startup: the repository to open in this window from the last session, opening the others in new windows.
/// None when launched with a folder (a window opened from another one) or nothing was left open.
#[tauri::command]
pub(crate) fn session_restore(app: AppHandle, reopen: bool) -> Option<String> {
    if launch_path().is_some() {
        return None;
    }
    app.state::<WindowSession>().restore(&app, reopen)
}

/// Quit after the window has dealt with unsaved edits; the open repository comes back on the next launch
#[tauri::command]
pub(crate) fn app_quit(app: AppHandle) {
    app.state::<WindowSession>().prepare_exit(&app);
    app.exit(0);
}

/// The window title: the repository and branch, so windows can be told apart in the Dock, the taskbar and window lists
#[tauri::command]
pub(crate) fn window_set_title(window: tauri::Window, title: String) -> CmdResult<()> {
    window.set_title(&title).map_err(|e| CoreError::git("设置窗口标题失败", e))
}

/// A system notification (a long operation finished while the window was in the background)
#[tauri::command]
pub(crate) fn notify(app: AppHandle, title: String, body: String) -> CmdResult<()> {
    use tauri_plugin_notification::NotificationExt;
    app.notification().builder().title(title).body(body).show().map_err(|e| CoreError::git("发送通知失败", e))
}

/// Open a repository in a new window: another Strand process started with the folder, so each window has its own
/// repository, watcher and undo history (on macOS it shows as a second Strand in the Dock)
#[tauri::command]
pub(crate) fn open_new_window(path: String) -> CmdResult<()> {
    let target = std::fs::canonicalize(&path).map_err(|_| CoreError::new(ErrorCode::NotFound, format!("找不到文件夹 {path}")))?;
    if !target.is_dir() {
        return Err(CoreError::new(ErrorCode::NotFound, format!("找不到文件夹 {path}")));
    }
    let exe = std::env::current_exe().map_err(|e| CoreError::git("打开新窗口失败", e))?;
    spawn_reaped(std::process::Command::new(exe).arg("--repo").arg(&target)).map_err(|e| CoreError::git("打开新窗口失败", e))?;
    Ok(())
}

/// Trust a folder Git refused because another user owns it (the user clicked "trust and open")
#[tauri::command]
pub(crate) async fn trust_folder(path: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || strand_core::repo::trust_folder(std::path::Path::new(&path)))
        .await
        .map_err(task_failed)?
}

/// Close the main window (⌘W with no file tab shown)
#[tauri::command]
pub(crate) fn window_close(window: tauri::Window) -> CmdResult<()> {
    window.close().map_err(|e| CoreError::git("关闭窗口失败", e))
}

/// Reveal a worktree file in the system file manager
#[tauri::command]
pub(crate) async fn file_reveal(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    let full = with_repo(&state, move |s| s.worktree_file(&path)).await?;
    tauri_plugin_opener::reveal_item_in_dir(&full).map_err(|e| CoreError::git("在文件管理器中显示失败", e))
}

/// Open a worktree file with its default application. Apps, scripts, installers and symlinks are revealed in the file manager
/// instead, so opening never runs anything; returns false in that case
#[tauri::command]
pub(crate) async fn file_open(state: State<'_, AppState>, path: String) -> CmdResult<bool> {
    let rel = path.clone();
    let (full, is_symlink) = with_repo(&state, move |s| {
        let full = s.worktree_file(&path)?;
        let raw = s.path().join(&path);
        let is_symlink = std::fs::symlink_metadata(&raw).is_ok_and(|m| m.file_type().is_symlink());
        Ok((full, is_symlink))
    })
    .await?;
    if is_symlink || strand_core::file_history::runs_when_opened(&rel) || strand_core::file_history::runs_when_opened(&full.to_string_lossy()) {
        tauri_plugin_opener::reveal_item_in_dir(&full).map_err(|e| CoreError::git("在文件管理器中显示失败", e))?;
        return Ok(false);
    }
    tauri_plugin_opener::open_path(&full, None::<&str>).map_err(|e| CoreError::git("打开文件失败", e))?;
    Ok(true)
}

/// Open a terminal in the repository folder: Terminal on macOS, Windows Terminal (or Command Prompt) on Windows,
/// the system's default terminal on Linux
#[tauri::command]
pub(crate) async fn repo_terminal(state: State<'_, AppState>) -> CmdResult<()> {
    let dir = repo_path(&state)?;
    blocking(move || {
        let fail = |e: std::io::Error| CoreError::git("打开终端失败", e);
        #[cfg(target_os = "macos")]
        spawn_reaped(std::process::Command::new("open").arg("-a").arg("Terminal").arg(&dir)).map_err(fail)?;
        #[cfg(target_os = "windows")]
        {
            if spawn_reaped(std::process::Command::new("wt").args(["-d", "."]).current_dir(&dir)).is_err() {
                // By full path: a cmd.exe or cmd.bat in the repository must not be what runs
                use std::os::windows::process::CommandExt;
                const CREATE_NEW_CONSOLE: u32 = 0x10;
                let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
                let cmd = std::path::PathBuf::from(root).join("System32").join("cmd.exe");
                spawn_reaped(std::process::Command::new(cmd).current_dir(&dir).creation_flags(CREATE_NEW_CONSOLE)).map_err(fail)?;
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        spawn_reaped(std::process::Command::new("x-terminal-emulator").current_dir(&dir)).map_err(fail)?;
        Ok(())
    })
    .await
}

/// Built-in terminal: start the user's shell in the repository folder; output streams through `on_event`
#[tauri::command]
pub(crate) async fn term_open(
    state: State<'_, AppState>,
    terms: State<'_, Arc<terminal::Terminals>>,
    cols: u16,
    rows: u16,
    on_event: tauri::ipc::Channel<terminal::TermEvent>,
) -> CmdResult<u32> {
    let dir = repo_path(&state)?;
    let terms = Arc::clone(&terms);
    blocking(move || terms.open(&dir, cols, rows, move |e| on_event.send(e).is_ok())).await
}

/// Typed text for a terminal. Runs on the UI thread so keys stay in order; it only queues them
#[tauri::command]
pub(crate) fn term_write(terms: State<'_, Arc<terminal::Terminals>>, id: u32, data: String) -> CmdResult<()> {
    terms.write(id, &data)
}

/// The terminal panel has shown `size` bytes of output: more may come
#[tauri::command]
pub(crate) fn term_ack(terms: State<'_, Arc<terminal::Terminals>>, id: u32, size: usize) {
    terms.ack(id, size)
}

#[tauri::command]
pub(crate) fn term_resize(terms: State<'_, Arc<terminal::Terminals>>, id: u32, cols: u16, rows: u16) -> CmdResult<()> {
    terms.resize(id, cols, rows)
}

/// Terminals running a program, to ask before closing them (runs a process query, so off the UI thread)
#[tauri::command]
pub(crate) async fn term_busy(terms: State<'_, Arc<terminal::Terminals>>) -> CmdResult<Vec<terminal::Busy>> {
    let terms = Arc::clone(&terms);
    blocking(move || Ok(terms.busy())).await
}

#[tauri::command]
pub(crate) fn term_close(terms: State<'_, Arc<terminal::Terminals>>, id: u32) {
    terms.close(id)
}
