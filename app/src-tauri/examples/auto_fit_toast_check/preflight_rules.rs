//! 仅核对联合构建的自有资源和 IPC 入口。
const REQUIRED_COMMANDS: &[&str] = &[
    "ipc_handshake",
    "list_windows",
    "get_undo_state",
    "undo_last",
    "retry_undo",
    "abandon_undo",
    "list_hotkey_bindings",
    "set_hotkey_bindings",
    "get_settings",
    "set_settings",
    "get_auto_fit_state",
    "get_auto_fit_toast_state",
    "undo_auto_fit_toast",
    "set_auto_fit_toast_hold",
    "report_toast_surface_empty",
    "report_toast_surface_height",
    "open_main_for_undo",
];

pub(crate) fn check_build(
    source: &str,
    files: &[&str],
    read: impl Fn(&str) -> Option<Vec<u8>>,
) -> Result<(), &'static str> {
    // 静态检查实际传给 Tauri 的处理器清单，避免维护一份可能脱节的注册清单。
    let handlers = source
        .split_once(".invoke_handler(tauri::generate_handler![")
        .and_then(|(_, rest)| rest.split_once("])"))
        .map(|(handlers, _)| handlers)
        .ok_or("required_toast_command_missing")?;
    let registered: Vec<_> = handlers
        .lines()
        .filter_map(|line| line.trim().strip_prefix("ipc::commands::"))
        .filter_map(|line| line.strip_suffix(','))
        .collect();
    if !REQUIRED_COMMANDS
        .iter()
        .all(|name| registered.contains(name))
    {
        return Err("required_toast_command_missing");
    }

    let index = read("/index.html")
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or("embedded_index_missing")?;
    let entry = index
        .split('"')
        .find(|part| part.starts_with("/assets/index-") && part.ends_with(".js"))
        .and_then(&read)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or("embedded_entry_missing")?;
    if !entry.contains("report_toast_surface_height") || !entry.contains("surfaceEpoch") {
        return Err("embedded_height_frontend_missing");
    }
    let has_content = |key: &str| read(key).is_some_and(|bytes| !bytes.is_empty());
    if !index.split('"').any(|part| {
        part.starts_with("/assets/index-") && part.ends_with(".css") && has_content(part)
    }) || !["/assets/DemoPage-", "/assets/window-"]
        .iter()
        .all(|prefix| {
            files
                .iter()
                .any(|name| name.starts_with(prefix) && name.ends_with(".js") && has_content(name))
        })
    {
        return Err("embedded_chunk_missing");
    }
    Ok(())
}
