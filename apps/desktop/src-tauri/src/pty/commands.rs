use portable_pty::CommandBuilder;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{State, WebviewWindow};

use super::options::resolve_cwd;
use super::registry::{PtyEvent, PtyRegistry};
#[cfg(unix)]
use super::shell_integration;
use crate::config::{AppPaths, history_file_for_shell, valid_history_id};
use crate::telemetry;
use crate::workspace_store::ConfigStore;

/// The user's login shell, started in `cwd`, with bundled integration for zsh,
/// bash and fish. `ZU_TERM_TERMINAL` tells shells they run here.
fn shell_command(
    paths: &AppPaths,
    cwd: Option<&str>,
    history_id: Option<&str>,
    block_telemetry: bool,
) -> Result<CommandBuilder, String> {
    let mut command = CommandBuilder::new_default_prog();
    let shell = command.get_shell();
    #[cfg(unix)]
    shell_integration::apply(&mut command, &shell, &paths.config)?;
    command.cwd(resolve_cwd(cwd, &paths.home));
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("TERM_PROGRAM", "zu-term");
    command.env("ZU_TERM_TERMINAL", "1");
    let turn_spool = crate::telegram::prepare_turn_spool(&paths.config)?;
    command.env("ZU_TERM_TURN_SPOOL", turn_spool);
    if block_telemetry {
        telemetry::apply(&mut command);
    }
    if let Some(id) = history_id {
        if !valid_history_id(id) {
            return Err("invalid history id".into());
        }
        command.env("ZU_TERM_HISTORY_ID", id);
    }
    if let Some(history_path) = history_file_for_shell(&paths.config, history_id, &shell)? {
        let history_path = history_path.to_string_lossy().into_owned();
        command.env("HISTFILE", &history_path);
        command.env("ZU_TERM_HISTORY_FILE", history_path);
    }
    Ok(command)
}

// Sessions are bound to the calling window's label, never to a client value.
// Tauri injects window and state as arguments, hence the long signature.
// Async: opening the PTY and starting the shell must not block the main
// thread, e.g. while a workspace restores many panes.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn pty_spawn(
    window: WebviewWindow,
    registry: State<'_, PtyRegistry>,
    paths: State<'_, AppPaths>,
    store: State<'_, ConfigStore>,
    cwd: Option<String>,
    history_id: Option<String>,
    cols: u16,
    rows: u16,
    on_event: Channel<InvokeResponseBody>,
) -> Result<u32, String> {
    registry.spawn(
        window.label(),
        shell_command(&paths, cwd.as_deref(), history_id.as_deref(), store.blocks_telemetry())?,
        cols,
        rows,
        move |event| {
            // Output goes as an ArrayBuffer (no JSON escaping); exit as JSON.
            let _ = on_event.send(match event {
                PtyEvent::Output(bytes) => InvokeResponseBody::Raw(bytes),
                PtyEvent::Exit(code) => {
                    InvokeResponseBody::Json(serde_json::json!({ "exit": code }).to_string())
                }
            });
        },
    )
}

// Write, resize and kill stay sync (they only take a lock and queue): async
// commands run as independent tasks and could reorder keystrokes or sizes.
#[tauri::command]
pub fn pty_write(
    window: WebviewWindow,
    registry: State<'_, PtyRegistry>,
    id: u32,
    data: String,
) -> Result<(), String> {
    registry.write(window.label(), id, &data)
}

#[tauri::command]
pub fn pty_resize(
    window: WebviewWindow,
    registry: State<'_, PtyRegistry>,
    id: u32,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    registry.resize(window.label(), id, cols, rows)
}

#[tauri::command]
pub fn pty_kill(window: WebviewWindow, registry: State<'_, PtyRegistry>, id: u32) {
    registry.kill(window.label(), id);
}

#[tauri::command]
pub fn pty_has_foreground_process(
    window: WebviewWindow,
    registry: State<'_, PtyRegistry>,
    id: u32,
) -> Result<bool, String> {
    registry.has_foreground_process(window.label(), id)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::config::test_dir;

    #[test]
    fn shell_command_exports_turn_spool_in_private_directory() {
        let root = test_dir("pty-turn-spool");
        let paths = AppPaths::from_home(root.clone());
        let command = shell_command(&paths, None, None, false).expect("shell command");
        let expected = paths.config.join("telegram").join("turns");
        assert_eq!(command.get_env("ZU_TERM_TURN_SPOOL"), Some(expected.as_os_str()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                fs::metadata(paths.config.join("telegram")).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        fs::remove_dir_all(root).ok();
    }
}
