use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use tauri::Manager;

use crate::host::initial_cwd_from_args;

const WINDOW_LABEL_PREFIX: &str = "zu-term-window-";
const PRIMARY_WINDOW_LABEL: &str = "main";

static NEXT_WINDOW: AtomicUsize = AtomicUsize::new(1);

/// Tracks `--working-directory` per Tauri window label so launching a second
/// instance (e.g. from Nautilus on Linux) passes its directory only to the new
/// window opened inside the single running process.
#[derive(Default)]
pub struct WindowInitialCwds {
    entries: Mutex<HashMap<String, PathBuf>>,
}

impl WindowInitialCwds {
    pub fn from_args<I>(args: I) -> Self
    where
        I: IntoIterator<Item = OsString>,
    {
        let mut entries = HashMap::new();
        if let Some(path) = initial_cwd_from_args(args) {
            entries.insert(PRIMARY_WINDOW_LABEL.to_owned(), path);
        }
        Self { entries: Mutex::new(entries) }
    }

    pub fn set(&self, label: &str, path: PathBuf) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.insert(label.to_owned(), path);
        }
    }

    pub fn get(&self, label: &str) -> Option<String> {
        let guard = self.entries.lock().ok()?;
        guard.get(label).and_then(|path| path.to_str().map(str::to_owned))
    }

    pub fn remove(&self, label: &str) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.remove(label);
        }
    }
}

pub fn next_window_label() -> String {
    let number = NEXT_WINDOW.fetch_add(1, Ordering::Relaxed);
    format!("{WINDOW_LABEL_PREFIX}{number}")
}

/// Extracts a safe `--working-directory` passed to a second process launch.
pub fn second_instance_cwd(args: &[String]) -> Option<PathBuf> {
    initial_cwd_from_args(args.iter().map(OsString::from))
}

/// Collects CLI arguments as UTF-8 strings (bounded) to forward across IPC.
pub fn current_args() -> Vec<String> {
    std::env::args_os().take(64).map(|arg| arg.to_string_lossy().into_owned()).collect()
}

/// Opens a new terminal window inside the current process so every window
/// shares one `PtyRegistry` and one `RemoteManager` WebSocket to the relay.
pub fn open_new_window<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    initial_cwd: Option<PathBuf>,
) -> Result<(), String> {
    let label = next_window_label();
    if let Some(path) = initial_cwd
        && let Some(cwds) = app.try_state::<WindowInitialCwds>()
    {
        cwds.set(&label, path);
    }

    let result =
        tauri::WebviewWindowBuilder::new(app, &label, tauri::WebviewUrl::App("index.html".into()))
            .title("Zu Term")
            .inner_size(1280.0, 800.0)
            .min_inner_size(480.0, 320.0)
            .focused(true)
            // Tauri's file drop handler would swallow the page's HTML5 drag
            // events (reordering splits), as in `tauri.conf.json`.
            .disable_drag_drop_handler()
            .build();

    match result {
        Ok(window) => {
            let _ = window.show();
            let _ = window.set_focus();
            Ok(())
        }
        Err(error) => {
            if let Some(cwds) = app.try_state::<WindowInitialCwds>() {
                cwds.remove(&label);
            }
            Err(error.to_string())
        }
    }
}

pub fn handle_second_instance<R: tauri::Runtime>(app: &tauri::AppHandle<R>, args: Vec<String>) {
    let cwd = second_instance_cwd(&args);
    if let Err(error) = open_new_window(app, cwd) {
        crate::diagnostics::error(
            "window",
            &format!("No se pudo abrir una ventana nueva desde otra instancia: {error}"),
        );
    }
}

pub fn validate_folder_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() || raw.len() > 4096 || raw.chars().any(char::is_control) {
        return Err("ruta de carpeta inválida".into());
    }
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return Err("la ruta debe ser absoluta".into());
    }
    let canonical = path.canonicalize().map_err(|e| format!("no se pudo abrir la carpeta: {e}"))?;
    if !canonical.is_dir() {
        return Err("la ruta no es una carpeta".into());
    }
    Ok(canonical)
}

#[tauri::command]
pub fn open_folder_window(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let folder = validate_folder_path(&path)?;
    open_new_window(&app, Some(folder))
}

pub enum AcquireOutcome {
    Primary(SingleInstance),
    Forwarded,
}

#[cfg(unix)]
mod unix_single_instance {
    use std::fs::{self, File, TryLockError};
    use std::io::{ErrorKind, Read, Write};
    use std::net::Shutdown;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use serde::{Deserialize, Serialize};

    use super::AcquireOutcome;
    use crate::config::{ensure_private_dir, private_file_options, set_private_permissions};

    const LOCK_FILE_NAME: &str = "instance.lock";
    const SOCKET_FILE_NAME: &str = "instance.sock";
    const MAX_LAUNCH_MESSAGE_BYTES: usize = 16 * 1024;
    const MAX_LAUNCH_ARGS: usize = 64;
    const IPC_TIMEOUT: Duration = Duration::from_secs(2);
    const CONNECT_RETRIES: u32 = 25;
    const CONNECT_RETRY_DELAY: Duration = Duration::from_millis(20);
    // A sibling thread spawning a child (shell/git) briefly holds descriptors
    // between `fork` and `exec`, just like in `workspace_lock.rs`.
    const LOCK_RETRIES: u32 = 5;
    const LOCK_RETRY_DELAY: Duration = Duration::from_millis(25);
    const ACK: &[u8] = b"ok";

    #[derive(Serialize, Deserialize)]
    struct LaunchRequest {
        args: Vec<String>,
    }

    /// Holds the OS-level exclusive lock and private Unix socket for the
    /// primary Zu Term instance. Dropping it wakes the listener thread, removes
    /// the socket file while still holding the lock, and releases the lock.
    pub struct SingleInstance {
        socket_path: PathBuf,
        stop: Arc<AtomicBool>,
        listener_thread: Option<JoinHandle<()>>,
        _lock: File,
    }

    impl Drop for SingleInstance {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            let _ = UnixStream::connect(&self.socket_path);
            if let Some(handle) = self.listener_thread.take() {
                let _ = handle.join();
            }
            let _ = fs::remove_file(&self.socket_path);
        }
    }

    fn open_lock_file(dir: &Path) -> Result<File, String> {
        ensure_private_dir(dir)?;
        private_file_options()
            .create(true)
            .read(true)
            .write(true)
            .open(dir.join(LOCK_FILE_NAME))
            .map_err(|error| error.to_string())
    }

    fn send_launch(socket_path: &Path, args: &[String]) -> Result<(), String> {
        let payload = serde_json::to_vec(&LaunchRequest {
            args: args.iter().take(MAX_LAUNCH_ARGS).cloned().collect(),
        })
        .map_err(|error| error.to_string())?;
        if payload.len() > MAX_LAUNCH_MESSAGE_BYTES {
            return Err("launch payload exceeds limit".into());
        }

        let mut last_error = String::new();
        for attempt in 0..CONNECT_RETRIES {
            match UnixStream::connect(socket_path) {
                Ok(mut stream) => {
                    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
                    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
                    stream.write_all(&payload).map_err(|error| error.to_string())?;
                    stream.shutdown(Shutdown::Write).map_err(|error| error.to_string())?;
                    let mut reply = [0u8; 8];
                    let read = stream.read(&mut reply).map_err(|error| error.to_string())?;
                    if &reply[..read] == ACK {
                        return Ok(());
                    }
                    return Err("primary instance did not acknowledge launch".into());
                }
                Err(error) => {
                    last_error = error.to_string();
                    if attempt + 1 < CONNECT_RETRIES {
                        thread::sleep(CONNECT_RETRY_DELAY);
                    }
                }
            }
        }
        Err(last_error)
    }

    fn serve_connection<F>(mut stream: UnixStream, on_launch: &F)
    where
        F: Fn(Vec<String>) + Send + 'static,
    {
        let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
        let mut buffer = Vec::new();
        if Read::by_ref(&mut stream)
            .take(MAX_LAUNCH_MESSAGE_BYTES as u64 + 1)
            .read_to_end(&mut buffer)
            .is_err()
            || buffer.len() > MAX_LAUNCH_MESSAGE_BYTES
        {
            return;
        }
        let Ok(mut request) = serde_json::from_slice::<LaunchRequest>(&buffer) else {
            return;
        };
        request.args.truncate(MAX_LAUNCH_ARGS);
        on_launch(request.args);
        let _ = stream.write_all(ACK);
    }

    /// Fast pre-GTK check: if another Zu Term instance already holds the lock,
    /// forwards `args` to it and returns `true` so this process can exit before
    /// initializing any window or RemoteManager.
    pub fn forward_if_running(config_dir: &Path, args: &[String]) -> bool {
        let Ok(file) = open_lock_file(config_dir) else {
            return false;
        };
        match file.try_lock() {
            Ok(()) => {
                // No primary instance is running; release lock and continue startup.
                false
            }
            Err(TryLockError::WouldBlock) => {
                send_launch(&config_dir.join(SOCKET_FILE_NAME), args).is_ok()
            }
            Err(_) => false,
        }
    }

    impl SingleInstance {
        pub fn acquire_or_forward<F>(
            config_dir: &Path,
            args: &[String],
            on_launch: F,
        ) -> Result<AcquireOutcome, String>
        where
            F: Fn(Vec<String>) + Send + 'static,
        {
            let lock = open_lock_file(config_dir)?;
            let socket_path = config_dir.join(SOCKET_FILE_NAME);
            let mut attempt = 0;
            loop {
                match lock.try_lock() {
                    Ok(()) => break,
                    Err(TryLockError::WouldBlock) => {
                        if send_launch(&socket_path, args).is_ok() {
                            return Ok(AcquireOutcome::Forwarded);
                        }
                        attempt += 1;
                        if attempt >= LOCK_RETRIES {
                            return Err("otra instancia mantiene el lock pero no responde".into());
                        }
                        thread::sleep(LOCK_RETRY_DELAY);
                    }
                    Err(TryLockError::Error(error)) => return Err(error.to_string()),
                }
            }

            match fs::remove_file(&socket_path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
            }

            let listener = UnixListener::bind(&socket_path).map_err(|error| error.to_string())?;
            set_private_permissions(&socket_path, 0o600)?;

            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = Arc::clone(&stop);
            let listener_thread = thread::Builder::new()
                .name("zu-term-single-instance".into())
                .spawn(move || {
                    for incoming in listener.incoming() {
                        if stop_flag.load(Ordering::Acquire) {
                            break;
                        }
                        if let Ok(stream) = incoming {
                            serve_connection(stream, &on_launch);
                        }
                    }
                })
                .map_err(|error| error.to_string())?;

            Ok(AcquireOutcome::Primary(Self {
                socket_path,
                stop,
                listener_thread: Some(listener_thread),
                _lock: lock,
            }))
        }
    }
}

#[cfg(not(unix))]
mod unix_single_instance {
    use std::path::Path;

    use super::AcquireOutcome;

    pub struct SingleInstance;

    pub fn forward_if_running(_config_dir: &Path, _args: &[String]) -> bool {
        false
    }

    impl SingleInstance {
        pub fn acquire_or_forward<F>(
            _config_dir: &Path,
            _args: &[String],
            _on_launch: F,
        ) -> Result<AcquireOutcome, String>
        where
            F: Fn(Vec<String>) + Send + 'static,
        {
            Ok(AcquireOutcome::Primary(Self))
        }
    }
}

pub use unix_single_instance::{SingleInstance, forward_if_running};

/// Convenience helper for `lib.rs` to check for an already running instance
/// before Tauri/GTK initializes, using `$HOME/.config/zu-term`.
pub fn forward_to_running_instance_from_env() -> bool {
    let Some(home) = std::env::var_os("HOME") else {
        return false;
    };
    let paths = crate::config::AppPaths::from_home(PathBuf::from(home));
    forward_if_running(&paths.config, &current_args())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use super::*;
    use crate::config::test_dir;

    #[test]
    fn binds_initial_cwd_to_each_window_without_leaking_to_others() {
        let dir = std::env::temp_dir();
        let dir_str = dir.to_str().expect("utf8 temp dir").to_owned();
        let cwds = WindowInitialCwds::from_args([
            OsString::from("zu-term"),
            OsString::from("--working-directory"),
            dir.clone().into_os_string(),
        ]);

        assert_eq!(cwds.get("main").as_deref(), Some(dir_str.as_str()));
        assert_eq!(cwds.get("zu-term-window-1"), None);

        cwds.set("zu-term-window-1", dir.clone());
        assert_eq!(cwds.get("zu-term-window-1").as_deref(), Some(dir_str.as_str()));

        cwds.remove("zu-term-window-1");
        assert_eq!(cwds.get("zu-term-window-1"), None);
        assert_eq!(cwds.get("main").as_deref(), Some(dir_str.as_str()));
    }

    #[test]
    fn parses_working_directory_from_second_instance_args() {
        let dir = std::env::temp_dir();
        let dir_str = dir.to_str().expect("utf8 temp dir").to_owned();
        let args = vec!["zu-term".into(), "--working-directory".into(), dir_str];
        assert_eq!(second_instance_cwd(&args), Some(dir));
        assert_eq!(second_instance_cwd(&["zu-term".into()]), None);
    }

    #[test]
    fn generates_distinct_window_labels_with_the_expected_prefix() {
        let first = next_window_label();
        let second = next_window_label();
        assert!(first.starts_with(WINDOW_LABEL_PREFIX));
        assert!(second.starts_with(WINDOW_LABEL_PREFIX));
        assert_ne!(first, second);
    }

    #[test]
    fn validates_folder_path_for_opening_new_windows() {
        let dir = test_dir("open-folder-window");
        fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("note.txt");
        fs::write(&file, "hi").expect("file");

        assert!(validate_folder_path(dir.to_str().unwrap()).is_ok());
        assert!(validate_folder_path("relative/dir").is_err());
        assert!(validate_folder_path(file.to_str().unwrap()).is_err());
        assert!(validate_folder_path(dir.join("missing").to_str().unwrap()).is_err());

        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn second_instance_forwards_args_to_the_primary_over_a_private_socket() {
        use std::os::unix::fs::PermissionsExt;

        let dir = test_dir("single-instance");
        let (tx, rx) = mpsc::channel::<Vec<String>>();

        // No primary yet: fast check returns false and does not hold the lock.
        assert!(!forward_if_running(&dir, &["zu-term".into()]));

        // Simulate a stale socket file left after an unclean kill.
        fs::write(dir.join("instance.sock"), b"stale").expect("write stale socket");

        let outcome = SingleInstance::acquire_or_forward(&dir, &["zu-term".into()], move |args| {
            let _ = tx.send(args);
        })
        .expect("acquire primary");
        let guard = match outcome {
            AcquireOutcome::Primary(guard) => guard,
            AcquireOutcome::Forwarded => panic!("expected Primary"),
        };

        let dir_mode = fs::metadata(&dir).expect("dir meta").permissions().mode() & 0o777;
        let sock_mode =
            fs::metadata(dir.join("instance.sock")).expect("sock meta").permissions().mode()
                & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(sock_mode, 0o600);

        let target = std::env::temp_dir();
        let target_str = target.to_str().expect("utf8").to_owned();
        let forwarded_args =
            vec!["zu-term".into(), "--working-directory".into(), target_str.clone()];

        // Pre-GTK fast path forwards and returns true.
        assert!(forward_if_running(&dir, &forwarded_args));
        let received = rx.recv_timeout(Duration::from_secs(2)).expect("received from fast path");
        assert_eq!(received, forwarded_args);
        assert_eq!(second_instance_cwd(&received), Some(target.clone()));

        // Setup-phase acquire_or_forward also detects the primary and forwards.
        let second_called = Arc::new(Mutex::new(false));
        let second_flag = Arc::clone(&second_called);
        let second = SingleInstance::acquire_or_forward(&dir, &forwarded_args, move |_| {
            *second_flag.lock().unwrap() = true;
        })
        .expect("forward in acquire_or_forward");
        assert!(matches!(second, AcquireOutcome::Forwarded));
        assert!(!*second_called.lock().unwrap());
        let received_again = rx.recv_timeout(Duration::from_secs(2)).expect("received second");
        assert_eq!(received_again, forwarded_args);

        drop(guard);
        assert!(!dir.join("instance.sock").exists(), "socket is removed when primary exits");

        // After the primary exits, a new process can claim primary again.
        let next = SingleInstance::acquire_or_forward(&dir, &["zu-term".into()], |_| {})
            .expect("reacquire");
        assert!(matches!(next, AcquireOutcome::Primary(_)));
        drop(next);

        fs::remove_dir_all(dir).expect("cleanup");
    }
}
