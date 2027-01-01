//! Settings shared between windows, preview plugins, credentials, the console and updates.

use crate::*;

/// The shared keys, or nothing before any window has written them
#[tauri::command]
pub(crate) async fn settings_shared_get(app: AppHandle) -> CmdResult<Option<std::collections::BTreeMap<String, String>>> {
    let map = strand_core::shared_settings::read(&shared_settings_file(&app)?)?;
    Ok((!map.is_empty()).then_some(map))
}

/// Save one shared key, keeping the others
#[tauri::command]
pub(crate) fn settings_shared_set(app: AppHandle, key: String, value: String) -> CmdResult<()> {
    strand_core::shared_settings::set(&shared_settings_file(&app)?, key, value)
}

/// Installed preview plugins (read again on every call, so new ones show without restarting)
#[tauri::command]
pub(crate) async fn preview_plugins(app: AppHandle) -> CmdResult<Vec<strand_core::preview::Plugin>> {
    Ok(strand_core::preview::plugins(&plugins_dir(&app)?))
}

/// Write the sample plugin (a hex viewer) to start from
#[tauri::command]
pub(crate) async fn preview_plugin_sample(app: AppHandle) -> CmdResult<strand_core::preview::Plugin> {
    strand_core::preview::write_sample(&plugins_dir(&app)?)
}

/// Open the plugins folder in the file manager (created when missing)
#[tauri::command]
pub(crate) fn preview_plugins_open(app: AppHandle) -> CmdResult<()> {
    let dir = plugins_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| CoreError::git("创建插件文件夹失败", e))?;
    tauri_plugin_opener::open_path(&dir, None::<&str>).map_err(|e| CoreError::git("打开插件文件夹失败", e))
}

/// Answer `auth_required`; an empty `secret` means cancel. Answers aren't logged and only go to the git process that asked.
#[tauri::command]
pub(crate) fn auth_reply(request_id: String, secret: Option<String>) {
    let tx = AUTH_WAIT.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.remove(&request_id));
    if let Some(tx) = tx {
        let _ = tx.send(secret);
    }
}

/// Latest console entries (oldest to newest)
#[tauri::command]
pub(crate) fn console_tail(limit: Option<usize>) -> Vec<strand_core::console::Entry> {
    strand_core::console::tail(limit.unwrap_or(strand_core::console::MAX_LINES))
}

/// Clear the console (log files untouched)
#[tauri::command]
pub(crate) fn console_clear() {
    strand_core::console::clear();
}

/// Check for a newer version; None when up to date.
/// When `manual` is false (startup auto-check), only one running Strand window claims the update check & prompt so
/// opening multiple repositories doesn't pop up an update card in every window.
#[tauri::command]
pub(crate) async fn update_check(app: AppHandle, state: State<'_, AppState>, manual: Option<bool>) -> CmdResult<Option<UpdateInfo>> {
    let manual = manual.unwrap_or(true);
    let ws = app.state::<WindowSession>();
    if ws.is_update_installing_elsewhere(&app) {
        return if manual {
            Err(CoreError::new(ErrorCode::RepoBusy, "另一个窗口正在下载或安装更新"))
        } else {
            Ok(None)
        };
    }
    if !manual && !ws.claim_auto_update(&app) {
        return Ok(None);
    }
    let found = updater(&app)?
        .check()
        .await
        .map_err(|e| CoreError::new(ErrorCode::Network, "检查更新失败，可能是网络不通").with_detail(serde_json::json!({ "source": e.to_string() })))?;
    let info = found.as_ref().map(|u| UpdateInfo {
        version: u.version.clone(),
        current: u.current_version.clone(),
        notes: u.body.clone(),
        date: u.raw_json.get("pub_date").and_then(|v| v.as_str()).map(String::from),
    });
    *state.update.lock().map_err(|_| CoreError::new(ErrorCode::RepoBusy, "更新状态不可用"))? = found;
    Ok(info)
}

/// Download the update found by the last check, reporting `update_progress`; kept until `update_install`.
/// Nothing to do when it's already downloaded.
#[tauri::command]
pub(crate) async fn update_download(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let (update, _guard) = update_turn(&app, &state)?;
    let have = |p: &Option<(String, Vec<u8>)>| p.as_ref().is_some_and(|(sig, _)| *sig == update.signature);
    if state.update_package.lock().is_ok_and(|p| have(&p)) {
        return Ok(());
    }
    let mut downloaded: u64 = 0;
    let mut last = Instant::now() - Duration::from_secs(1);
    let a = app.clone();
    let on_chunk = move |chunk: usize, total| {
        downloaded += chunk as u64;
        if last.elapsed() >= Duration::from_millis(100) || total == Some(downloaded) {
            last = Instant::now();
            let _ = a.emit("update_progress", UpdateProgress { downloaded, total });
        }
    };
    let package = update.download(on_chunk, || {}).await.map_err(|e| update_failed(&e))?;
    *state.update_package.lock().map_err(|_| CoreError::new(ErrorCode::RepoBusy, "更新状态不可用"))? = Some((update.signature, package));
    Ok(())
}

/// Install the downloaded update and restart. The UI asks about unsaved edits and running terminals before calling this.
#[tauri::command]
pub(crate) async fn update_install(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let (update, guard) = update_turn(&app, &state)?;
    let (_, package) = state
        .update_package
        .lock()
        .map_err(|_| CoreError::new(ErrorCode::RepoBusy, "更新状态不可用"))?
        .take_if(|(sig, _)| *sig == update.signature)
        .ok_or_else(|| CoreError::new(ErrorCode::NotFound, "没有可以安装的更新，先检查更新"))?;
    // On Windows this starts the installer and exits
    blocking(move || update.install(package).map_err(|e| update_failed(&e))).await?;
    strand_core::console::note("已安装更新，重新启动");
    drop(guard);
    app.state::<WindowSession>().prepare_exit(&app);
    app.restart();
}

/// Repositories in other Strand windows that installing an update closes: the Windows installer ends every running
/// Strand; on macOS the other windows go on running
#[tauri::command]
pub(crate) fn update_closes_windows(app: AppHandle) -> Vec<String> {
    if cfg!(windows) { WindowSession::open_elsewhere(&app) } else { Vec::new() }
}
