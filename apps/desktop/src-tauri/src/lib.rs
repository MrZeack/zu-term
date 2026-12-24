use tauri::{Emitter, Manager};

mod agent_usage;
mod command_log;
mod config;
mod diagnostics;
mod dock;
mod files;
mod git;
mod host;
mod links;
mod pty;
mod remote;
mod run_processes;
mod system_overlay;
mod telegram;
mod telemetry;
mod windows;
mod workspace_lock;
mod workspace_store;

pub fn run() {
    if windows::forward_to_running_instance_from_env() {
        return;
    }
    remote::install_tls_provider();
    tauri::Builder::default()
        .manage(windows::WindowInitialCwds::from_args(std::env::args_os()))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(pty::PtyRegistry::default())
        .manage(agent_usage::AgentUsageCache::default())
        .manage(diagnostics::WindowWatch::default())
        .manage(system_overlay::FocusedWindows::default())
        .manage(command_log::CommandActivity::default())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Focused(focused) = event {
                window.state::<system_overlay::FocusedWindows>().set(window.label(), *focused);
                return;
            }
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                // The page answers with a heartbeat; a frozen or dead one is
                // closed by the watchdog instead of blocking the close forever.
                window
                    .state::<diagnostics::WindowWatch>()
                    .request_close(window.label(), std::time::Instant::now());
                return;
            }
            if !matches!(event, tauri::WindowEvent::Destroyed) {
                return;
            }
            window.state::<diagnostics::WindowWatch>().forget(window.label());
            window.state::<system_overlay::FocusedWindows>().remove(window.label());
            diagnostics::log(
                diagnostics::Level::Info,
                "window",
                Some(window.label()),
                "ventana cerrada",
            );
            window.state::<pty::PtyRegistry>().kill_owned_by(window.label());
            if let Some(remote_manager) = window.try_state::<remote::RemoteManager>() {
                remote_manager.remove_window(window.label());
            }
            window.state::<windows::WindowInitialCwds>().remove(window.label());
            if let Err(error) =
                window.state::<workspace_lock::WorkspaceLocks>().release_all(window.label())
            {
                diagnostics::error(
                    "workspace",
                    &format!("No se pudieron liberar los locks de workspace: {error}"),
                );
            }
        })
        .setup(|app| {
            let paths = config::AppPaths::from_home(app.path().home_dir()?);
            if let Err(error) = diagnostics::init(&paths) {
                eprintln!("No se pudo abrir el log de diagnóstico: {error}");
            }
            diagnostics::install_panic_hook();
            diagnostics::info(
                "app",
                &format!(
                    "Zu Term {} iniciado ({} {})",
                    app.package_info().version,
                    std::env::consts::OS,
                    std::env::consts::ARCH
                ),
            );
            let single_handle = app.handle().clone();
            match windows::SingleInstance::acquire_or_forward(
                &paths.config,
                &windows::current_args(),
                move |args| windows::handle_second_instance(&single_handle, args),
            ) {
                Ok(windows::AcquireOutcome::Forwarded) => {
                    std::process::exit(0);
                }
                Ok(windows::AcquireOutcome::Primary(guard)) => {
                    app.manage(guard);
                }
                Err(error) => {
                    diagnostics::error(
                        "app",
                        &format!("No se pudo iniciar la instancia única: {error}"),
                    );
                }
            }
            app.manage(workspace_lock::WorkspaceLocks::new(&paths));
            app.manage(workspace_store::ConfigStore::new(&paths));
            match remote::RemoteManager::new(app.handle().clone(), &paths) {
                Ok(manager) => {
                    app.manage(manager);
                }
                Err(error) => {
                    diagnostics::error(
                        "remote",
                        &format!("No se pudo iniciar el gestor remoto: {error}"),
                    );
                }
            }
            let classifier =
                command_log::ClassifierControl::new(paths.config.clone(), paths.home.clone());
            let notify_handle = app.handle().clone();
            classifier.set_notifier(move || {
                if let Some(control) = notify_handle.try_state::<command_log::ClassifierControl>() {
                    let _ =
                        notify_handle.emit(command_log::CLASSIFIER_STATUS_EVENT, control.status());
                }
            });
            app.manage(classifier);
            let (allowlist, allowlist_error) = command_log::Allowlist::load(&paths.config);
            if let Some(error) = allowlist_error {
                diagnostics::error("command-log", &format!("lista de permitidos: {error}"));
            }
            app.manage(allowlist);
            app.manage(telegram::Telegram::load(paths.config.clone(), paths.home.clone()));
            app.state::<command_log::ClassifierControl>().load();
            app.manage(paths);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = handle
                    .state::<workspace_store::ConfigStore>()
                    .prune_orphan_histories(std::time::Duration::from_secs(7 * 24 * 3600));
            });
            if let Err(error) =
                command_log::start(app.handle().clone(), &app.state::<config::AppPaths>())
            {
                diagnostics::error("command-log", &format!("No se pudo iniciar: {error}"));
            }
            if let Err(error) =
                telegram::start(app.handle().clone(), &app.state::<config::AppPaths>())
            {
                diagnostics::error("telegram", &format!("No se pudo iniciar: {error}"));
            }
            if let Err(error) = diagnostics::start_watchdog(app.handle().clone()) {
                diagnostics::error("watchdog", &format!("No se pudo iniciar el watchdog: {error}"));
            }
            for (label, window) in app.webview_windows() {
                if window.is_focused().unwrap_or(false) {
                    app.state::<system_overlay::FocusedWindows>().set(&label, true);
                }
            }
            app.state::<system_overlay::FocusedWindows>().set_enabled(
                app.state::<workspace_store::ConfigStore>().workspace_overlay_enabled(),
            );
            if let Err(error) = system_overlay::start(app.handle().clone()) {
                diagnostics::error("system-overlay", &format!("No se pudo iniciar: {error}"));
            }
            dock::install(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            config::config_read,
            workspace_store::config_import,
            workspace_store::settings_save,
            telemetry::telemetry_block_set,
            workspace_store::workspace_overlay_set,
            workspace_store::workspace_save,
            workspace_store::workspace_delete,
            workspace_lock::workspace_lock_acquire,
            workspace_lock::workspace_lock_release,
            workspace_lock::workspace_lock_release_all,
            host::local_hostname,
            host::initial_cwd,
            links::open_link,
            links::open_terminal_link,
            files::fs_detect_handoffs,
            files::fs_list_dir,
            files::fs_read_file,
            files::fs_write_file,
            windows::open_folder_window,
            git::git_branches_detect,
            git::git_diff,
            git::git_log,
            git::git_show,
            pty::commands::pty_spawn,
            pty::commands::pty_write,
            pty::commands::pty_resize,
            pty::commands::pty_kill,
            pty::commands::pty_has_foreground_process,
            remote::remote_status,
            remote::remote_configure,
            remote::remote_disconnect,
            remote::remote_authorize_client,
            remote::remote_revoke_client,
            remote::remote_set_keep_awake,
            remote::remote_publish_window,
            remote::remote_notify_attention,
            agent_usage::agent_usage_fetch,
            agent_usage::agent_usage_claude_hook_status,
            agent_usage::agent_usage_install_claude_hook,
            agent_usage::agent_usage_uninstall_claude_hook,
            run_processes::run_processes_detect,
            diagnostics::diag_log,
            diagnostics::diag_heartbeat,
            diagnostics::diag_open_log,
            command_log::command_activity,
            command_log::control::classifier_status,
            command_log::control::classifier_configure,
            command_log::control::classifier_set_enabled,
            command_log::control::classifier_test,
            command_log::allowlist_list,
            command_log::allowlist_add,
            command_log::allowlist_remove,
            telegram::telegram_status,
            telegram::telegram_configure,
            telegram::telegram_link,
            telegram::telegram_set_enabled,
            telegram::telegram_forget,
            telegram::telegram_test,
            telegram::telegram_notify_turn,
            telegram::telegram_install_claude_hook,
            telegram::telegram_uninstall_claude_hook,
            telegram::telegram_install_antigravity_hook,
            telegram::telegram_uninstall_antigravity_hook,
        ])
        .build(tauri::generate_context!())
        .expect("error while building the application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event
                && let Some(remote_manager) = app_handle.try_state::<remote::RemoteManager>()
            {
                remote_manager.shutdown();
            }
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
                let windows = app_handle.webview_windows();
                if !windows.is_empty() {
                    api.prevent_exit();
                    let _ = app_handle.emit("zu-term://request-close", ());
                    let watch = app_handle.state::<diagnostics::WindowWatch>();
                    for window in windows.values() {
                        watch.request_close(window.label(), std::time::Instant::now());
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
            }
        });
}
