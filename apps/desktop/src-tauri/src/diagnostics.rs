//! Diagnostic log: errors, warnings and window health written as JSON lines to
//! `~/.config/zu-term/logs/zu-term.log` (0600, rotated), so a frozen or blank
//! window leaves a trace to debug afterwards. Never logs terminal content.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{Manager, WebviewWindow};

use crate::config::{AppPaths, ensure_private_dir, private_file_options};

pub const LOG_DIR_NAME: &str = "logs";
pub const LOG_FILE_NAME: &str = "zu-term.log";
/// Small enough for the file viewer (1 MiB cap); one rotated copy is kept.
pub const MAX_LOG_BYTES: u64 = 512 * 1024;
pub const MAX_MESSAGE_CHARS: usize = 4000;
const MAX_SOURCE_CHARS: usize = 48;
const MAX_QUEUED_LINES: usize = 256;
/// A window whose page sends no heartbeat for this long is logged as stalled.
pub const STALL_AFTER: Duration = Duration::from_secs(15);
/// A close request the page does not answer in this time closes the window.
pub const CLOSE_GRACE: Duration = Duration::from_secs(5);
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warn,
    Info,
}

impl Level {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "error" => Some(Self::Error),
            "warn" => Some(Self::Warn),
            "info" => Some(Self::Info),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
        }
    }
}

/// Keeps printable text only (newlines become `⏎`) and caps its length.
pub fn sanitize(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut chars = text.trim().chars().peekable();
    while let Some(ch) = chars.next() {
        let mapped = match ch {
            '\r' if chars.peek() == Some(&'\n') => continue,
            '\n' | '\r' => '⏎',
            ch if ch.is_control() => continue,
            ch => ch,
        };
        if count == max_chars {
            out.push('…');
            break;
        }
        out.push(mapped);
        count += 1;
    }
    out
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` (UTC) from milliseconds since the Unix epoch.
pub fn format_timestamp(epoch_ms: u128) -> String {
    let millis = epoch_ms % 1000;
    let secs = epoch_ms / 1000;
    let (hour, minute, second) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let days = (secs / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// One JSON object per line; `window` is omitted for backend entries.
pub fn format_line(
    epoch_ms: u128,
    level: Level,
    source: &str,
    window: Option<&str>,
    message: &str,
) -> String {
    let mut entry = serde_json::json!({
        "ts": format_timestamp(epoch_ms),
        "level": level.as_str(),
        "source": sanitize(source, MAX_SOURCE_CHARS),
        "message": sanitize(message, MAX_MESSAGE_CHARS),
    });
    if let Some(window) = window {
        entry["window"] = serde_json::Value::String(sanitize(window, MAX_SOURCE_CHARS));
    }
    format!("{entry}\n")
}

/// Appends `line`, first moving a full log to `<file>.1` (replacing it).
pub fn append_with_rotation(path: &Path, line: &str, max_bytes: u64) -> std::io::Result<()> {
    let size = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    if size > 0 && size + line.len() as u64 > max_bytes {
        let mut rotated = path.as_os_str().to_owned();
        rotated.push(".1");
        fs::rename(path, rotated)?;
    }
    let mut file = private_file_options().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis()).unwrap_or(0)
}

struct Logger {
    path: PathBuf,
    lines: SyncSender<String>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Opens the log under the config directory; entries are written by a
/// background thread so callers (often the main thread) never wait on disk.
pub fn init(paths: &AppPaths) -> Result<(), String> {
    let dir = paths.config.join(LOG_DIR_NAME);
    ensure_private_dir(&dir)?;
    let path = dir.join(LOG_FILE_NAME);
    let (lines, queue) = mpsc::sync_channel::<String>(MAX_QUEUED_LINES);
    let writer_path = path.clone();
    thread::Builder::new()
        .name("diagnostics-log".into())
        .spawn(move || {
            for line in queue {
                let _ = append_with_rotation(&writer_path, &line, MAX_LOG_BYTES);
            }
        })
        .map_err(|error| error.to_string())?;
    LOGGER.set(Logger { path, lines }).map_err(|_| "el log ya estaba iniciado".to_string())
}

/// Logs to stderr and, once `init` ran, to the file (dropped if the queue is
/// full rather than blocking the caller).
pub fn log(level: Level, source: &str, window: Option<&str>, message: &str) {
    let line = format_line(now_ms(), level, source, window, message);
    eprint!("{line}");
    if let Some(logger) = LOGGER.get() {
        let _ = logger.lines.try_send(line);
    }
}

pub fn error(source: &str, message: &str) {
    log(Level::Error, source, None, message);
}

pub fn warn(source: &str, message: &str) {
    log(Level::Warn, source, None, message);
}

pub fn info(source: &str, message: &str) {
    log(Level::Info, source, None, message);
}

/// Panics are written synchronously: the process may be about to end.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic sin mensaje".into());
        let location =
            info.location().map(|at| format!("{}:{}", at.file(), at.line())).unwrap_or_default();
        let thread = thread::current().name().unwrap_or("sin nombre").to_owned();
        let message = format!("hilo {thread}: {payload} ({location})");
        if let Some(logger) = LOGGER.get() {
            let line = format_line(now_ms(), Level::Error, "panic", None, &message);
            let _ = append_with_rotation(&logger.path, &line, MAX_LOG_BYTES);
        }
        previous(info);
    }));
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Sweep {
    /// Windows that just crossed the stall threshold, with their silence.
    pub stalled: Vec<(String, Duration)>,
    /// Windows that ignored a close request for longer than the grace time.
    pub force_close: Vec<String>,
}

struct WatchState {
    last_beat: Instant,
    page_visible: bool,
    close_requested: Option<Instant>,
    stall_logged: bool,
}

/// Heartbeats per window label: tells a stalled or dead page apart from a
/// live one, so its close request does not wait forever on its JavaScript.
#[derive(Default)]
pub struct WindowWatch {
    windows: Mutex<HashMap<String, WatchState>>,
}

impl WindowWatch {
    /// Records a heartbeat (which also answers a pending close request).
    /// Returns how long the window was silent if it had been logged stalled.
    pub fn beat(&self, label: &str, now: Instant, page_visible: bool) -> Option<Duration> {
        let mut windows = self.windows.lock().ok()?;
        let state = windows.entry(label.to_owned()).or_insert(WatchState {
            last_beat: now,
            page_visible,
            close_requested: None,
            stall_logged: false,
        });
        let silent = state.stall_logged.then(|| now.saturating_duration_since(state.last_beat));
        state.last_beat = now;
        state.page_visible = page_visible;
        state.close_requested = None;
        state.stall_logged = false;
        silent
    }

    pub fn request_close(&self, label: &str, now: Instant) {
        if let Ok(mut windows) = self.windows.lock() {
            let state = windows.entry(label.to_owned()).or_insert(WatchState {
                last_beat: now,
                page_visible: true,
                close_requested: None,
                stall_logged: false,
            });
            state.close_requested.get_or_insert(now);
        }
    }

    pub fn forget(&self, label: &str) {
        if let Ok(mut windows) = self.windows.lock() {
            windows.remove(label);
        }
    }

    pub fn sweep(&self, now: Instant, stall_after: Duration, close_grace: Duration) -> Sweep {
        let mut sweep = Sweep::default();
        let Ok(mut windows) = self.windows.lock() else { return sweep };
        for (label, state) in windows.iter_mut() {
            if let Some(requested) = state.close_requested
                && now.saturating_duration_since(requested) >= close_grace
            {
                state.close_requested = None;
                sweep.force_close.push(label.clone());
                continue;
            }
            let silent = now.saturating_duration_since(state.last_beat);
            if state.page_visible && !state.stall_logged && silent >= stall_after {
                state.stall_logged = true;
                sweep.stalled.push((label.clone(), silent));
            }
        }
        sweep.stalled.sort();
        sweep.force_close.sort();
        sweep
    }
}

/// Logs stalled windows and destroys those that ignored a close request.
pub fn start_watchdog<R: tauri::Runtime>(app: tauri::AppHandle<R>) -> Result<(), String> {
    thread::Builder::new()
        .name("window-watchdog".into())
        .spawn(move || {
            loop {
                thread::sleep(SWEEP_INTERVAL);
                let Some(watch) = app.try_state::<WindowWatch>() else { continue };
                let sweep = watch.sweep(Instant::now(), STALL_AFTER, CLOSE_GRACE);
                for (label, silent) in sweep.stalled {
                    log(
                        Level::Warn,
                        "watchdog",
                        Some(&label),
                        &format!(
                            "la ventana no responde: {} s sin latido con la página visible",
                            silent.as_secs()
                        ),
                    );
                }
                for label in sweep.force_close {
                    log(
                        Level::Error,
                        "watchdog",
                        Some(&label),
                        &format!(
                            "la página no atendió la solicitud de cierre en {} s; se fuerza el cierre",
                            CLOSE_GRACE.as_secs()
                        ),
                    );
                    if let Some(window) = app.get_webview_window(&label)
                        && let Err(error) = window.destroy()
                    {
                        log(
                            Level::Error,
                            "watchdog",
                            Some(&label),
                            &format!("no se pudo cerrar la ventana: {error}"),
                        );
                    }
                    watch.forget(&label);
                }
            }
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Entries from the page: errors, warnings, stalls of its event loop.
#[tauri::command]
pub fn diag_log(
    window: WebviewWindow,
    level: String,
    source: String,
    message: String,
) -> Result<(), String> {
    let level = Level::parse(&level).ok_or_else(|| "nivel de log inválido".to_string())?;
    log(level, &source, Some(window.label()), &message);
    Ok(())
}

#[tauri::command]
pub fn diag_heartbeat(window: WebviewWindow, watch: tauri::State<'_, WindowWatch>, visible: bool) {
    if let Some(silent) = watch.beat(window.label(), Instant::now(), visible) {
        log(
            Level::Info,
            "watchdog",
            Some(window.label()),
            &format!("la ventana responde de nuevo tras {} s sin latido", silent.as_secs()),
        );
    }
}

/// Opens the log with the system viewer (Console on macOS, xdg-open elsewhere).
#[tauri::command]
pub async fn diag_open_log() -> Result<(), String> {
    let logger =
        LOGGER.get().ok_or_else(|| "el log de diagnóstico no está disponible".to_string())?;
    if !logger.path.exists() {
        append_with_rotation(&logger.path, "", MAX_LOG_BYTES).map_err(|error| error.to_string())?;
    }
    crate::links::open_path(&logger.path)
        .map_err(|error| format!("no se pudo abrir el log: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_dir;

    #[test]
    fn parses_only_known_levels() {
        assert_eq!(Level::parse("error"), Some(Level::Error));
        assert_eq!(Level::parse("warn"), Some(Level::Warn));
        assert_eq!(Level::parse("info"), Some(Level::Info));
        assert_eq!(Level::parse("debug"), None);
        assert_eq!(Level::parse("ERROR"), None);
    }

    #[test]
    fn sanitize_strips_control_characters_and_caps_length() {
        assert_eq!(sanitize("a\u{1b}[31mb\u{7}", 100), "a[31mb");
        assert_eq!(sanitize("uno\ndos\r\ntres", 100), "uno⏎dos⏎tres");
        assert_eq!(sanitize("  hola  ", 100), "hola");
        assert_eq!(sanitize("ñandú€", 3), "ñan…");
        assert_eq!(sanitize("abc", 3), "abc");
    }

    #[test]
    fn formats_utc_timestamps() {
        assert_eq!(format_timestamp(0), "1970-01-01T00:00:00.000Z");
        // 2026-12-07T18:10:52.871Z
        assert_eq!(format_timestamp(1_796_667_052_871), "2026-12-07T18:10:52.871Z");
        // Leap day.
        assert_eq!(format_timestamp(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn formats_one_json_object_per_line() {
        let line = format_line(0, Level::Warn, "webview", Some("main"), "sin\nrespuesta \"x\"");
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        let value: serde_json::Value = serde_json::from_str(line.trim_end()).expect("json");
        assert_eq!(value["ts"], "1970-01-01T00:00:00.000Z");
        assert_eq!(value["level"], "warn");
        assert_eq!(value["source"], "webview");
        assert_eq!(value["window"], "main");
        assert_eq!(value["message"], "sin⏎respuesta \"x\"");

        let backend = format_line(0, Level::Error, "bad source!\n", None, "x");
        let value: serde_json::Value = serde_json::from_str(backend.trim_end()).expect("json");
        assert!(value.get("window").is_none());
        assert_eq!(value["source"], "bad source!");
    }

    #[test]
    fn rotates_a_full_log_and_keeps_one_previous_copy() {
        let dir = test_dir("diag-rotate");
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(LOG_FILE_NAME);
        let rotated = dir.join(format!("{LOG_FILE_NAME}.1"));

        append_with_rotation(&path, "aaaaaaaaa\n", 20).expect("append");
        append_with_rotation(&path, "bbbbbbbbb\n", 20).expect("append");
        assert_eq!(fs::read_to_string(&path).expect("read"), "aaaaaaaaa\nbbbbbbbbb\n");
        assert!(!rotated.exists());

        append_with_rotation(&path, "ccccccccc\n", 20).expect("append");
        assert_eq!(fs::read_to_string(&path).expect("read"), "ccccccccc\n");
        assert_eq!(fs::read_to_string(&rotated).expect("read"), "aaaaaaaaa\nbbbbbbbbb\n");

        append_with_rotation(&path, "ddddddddd\n", 20).expect("append");
        append_with_rotation(&path, "eeeeeeeee\n", 20).expect("append");
        assert_eq!(fs::read_to_string(&path).expect("read"), "eeeeeeeee\n");
        assert_eq!(fs::read_to_string(&rotated).expect("read"), "ccccccccc\nddddddddd\n");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        fs::remove_dir_all(dir).ok();
    }

    const STALL: Duration = Duration::from_secs(15);
    const GRACE: Duration = Duration::from_secs(5);

    #[test]
    fn logs_a_stall_once_and_reports_the_recovery() {
        let watch = WindowWatch::default();
        let start = Instant::now();
        assert_eq!(watch.beat("main", start, true), None);
        assert_eq!(watch.sweep(start + Duration::from_secs(14), STALL, GRACE), Sweep::default());

        let sweep = watch.sweep(start + Duration::from_secs(16), STALL, GRACE);
        assert_eq!(sweep.stalled, vec![("main".to_string(), Duration::from_secs(16))]);
        assert!(sweep.force_close.is_empty());
        // Already reported: no repeated entries while it stays silent.
        assert_eq!(watch.sweep(start + Duration::from_secs(30), STALL, GRACE), Sweep::default());

        assert_eq!(
            watch.beat("main", start + Duration::from_secs(40), true),
            Some(Duration::from_secs(40))
        );
        assert_eq!(watch.beat("main", start + Duration::from_secs(42), true), None);
    }

    #[test]
    fn a_close_request_without_answer_forces_the_close() {
        let watch = WindowWatch::default();
        let start = Instant::now();
        watch.beat("main", start, true);
        watch.request_close("main", start + Duration::from_secs(1));
        assert!(watch.sweep(start + Duration::from_secs(5), STALL, GRACE).force_close.is_empty());
        let sweep = watch.sweep(start + Duration::from_secs(6), STALL, GRACE);
        assert_eq!(sweep.force_close, vec!["main".to_string()]);
        // Reported once; the window is destroyed and forgotten afterwards.
        assert!(watch.sweep(start + Duration::from_secs(7), STALL, GRACE).force_close.is_empty());
    }

    #[test]
    fn a_live_page_answers_the_close_request_with_a_heartbeat() {
        let watch = WindowWatch::default();
        let start = Instant::now();
        watch.beat("main", start, true);
        watch.request_close("main", start + Duration::from_secs(1));
        watch.beat("main", start + Duration::from_secs(2), true);
        assert_eq!(watch.sweep(start + Duration::from_secs(10), STALL, GRACE), Sweep::default());
    }

    #[test]
    fn a_page_that_never_loaded_can_still_be_closed() {
        let watch = WindowWatch::default();
        let start = Instant::now();
        watch.request_close("zu-term-window-3", start);
        let sweep = watch.sweep(start + Duration::from_secs(6), STALL, GRACE);
        assert_eq!(sweep.force_close, vec!["zu-term-window-3".to_string()]);
    }

    #[test]
    fn hidden_pages_are_not_reported_as_stalled() {
        // The OS throttles timers of hidden pages: silence there is expected.
        let watch = WindowWatch::default();
        let start = Instant::now();
        watch.beat("main", start, false);
        assert_eq!(watch.sweep(start + Duration::from_secs(60), STALL, GRACE), Sweep::default());
        assert_eq!(watch.beat("main", start + Duration::from_secs(61), true), None);
    }

    #[test]
    fn forgotten_windows_are_not_watched() {
        let watch = WindowWatch::default();
        let start = Instant::now();
        watch.beat("main", start, true);
        watch.request_close("main", start);
        watch.forget("main");
        assert_eq!(watch.sweep(start + Duration::from_secs(60), STALL, GRACE), Sweep::default());
    }
}
