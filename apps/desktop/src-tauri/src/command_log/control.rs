// Runtime control of the optional model classifier: loads and saves its
// settings, restarts the worker when they change and reports a status that
// never includes the token.

use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use super::classifier::{
    self, CONFIG_FILE_NAME, Config, HttpError, Job, Notice, SettingsInput, StoredConfig, Verdict,
};
use crate::config::{set_private_permissions, write_private_file};

pub const STATUS_EVENT: &str = "zu-term://classifier-status";
const QUEUE: usize = 256;
const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ANSWER_BYTES: u64 = 1024 * 1024;
const SOURCE: &str = "command-classifier";
/// Shortest sleep while commands wait for a retry.
const MIN_WAKE: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifierStatus {
    pub configured: bool,
    pub enabled: bool,
    pub active: bool,
    pub provider: String,
    pub account_id: String,
    pub url: String,
    pub model: String,
    pub label: String,
    pub daily_limit: u32,
    pub has_token: bool,
    pub last_error: Option<String>,
}

pub fn status_of(
    stored: Option<&StoredConfig>,
    active: bool,
    last_error: Option<String>,
) -> ClassifierStatus {
    let label = stored
        .and_then(|s| classifier::validate(s).ok())
        .map(|config| config.label)
        .unwrap_or_default();
    ClassifierStatus {
        configured: stored.is_some(),
        enabled: stored.is_some_and(StoredConfig::is_enabled),
        active,
        provider: stored.map(|s| s.provider.clone()).unwrap_or_default(),
        account_id: stored.and_then(|s| s.account_id.clone()).unwrap_or_default(),
        url: stored.and_then(|s| s.url.clone()).unwrap_or_default(),
        model: stored.and_then(|s| s.model.clone()).unwrap_or_default(),
        label,
        daily_limit: stored.and_then(|s| s.daily_limit).unwrap_or(classifier::DEFAULT_DAILY_LIMIT),
        has_token: stored.is_some_and(|s| s.token.is_some()),
        last_error,
    }
}

pub fn http_sender(
    config: &Config,
) -> impl FnMut(&Value) -> Result<Value, HttpError> + Send + use<> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    let url = config.url.clone();
    let authorization = config.token.as_ref().map(|token| format!("Bearer {token}"));
    move |body| {
        let mut request = agent.post(&url);
        if let Some(value) = &authorization {
            request = request.header("Authorization", value);
        }
        let mut response =
            request.send_json(body).map_err(|error| HttpError::Transport(error.to_string()))?;
        let status = response.status().as_u16();
        if status == 429 {
            let retry_after = response
                .headers()
                .get("retry-after")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u64>().ok());
            return Err(HttpError::RateLimited(retry_after));
        }
        if !(200..300).contains(&status) {
            return Err(HttpError::Status(status));
        }
        response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER_BYTES)
            .read_json()
            .map_err(|error| HttpError::Transport(error.to_string()))
    }
}

type Notifier = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Shared {
    last_error: Mutex<Option<String>>,
    notifier: Mutex<Option<Notifier>>,
}

impl Shared {
    fn set_error(&self, error: Option<String>) {
        let changed = self
            .last_error
            .lock()
            .map(|mut last| {
                let changed = *last != error;
                *last = error;
                changed
            })
            .unwrap_or(false);
        if changed {
            self.notify();
        }
    }

    fn notify(&self) {
        if let Ok(notifier) = self.notifier.lock()
            && let Some(notify) = notifier.as_ref()
        {
            notify();
        }
    }
}

struct Link {
    jobs: mpsc::SyncSender<Job>,
    verdicts: mpsc::Receiver<Verdict>,
    label: String,
    model: String,
}

fn notice_text(notice: &Notice, limit: u32) -> (bool, String) {
    match notice {
        Notice::BudgetExhausted => {
            (false, format!("límite diario de {limit} consultas alcanzado; se reanuda mañana"))
        }
        Notice::RateLimited { secs, queued } => (
            false,
            format!("el servicio pide esperar (HTTP 429): reintento en {secs} s, {queued} en cola"),
        ),
        Notice::Paused { reason, secs } => {
            (false, format!("pausa de {secs} s tras un error, luego reintenta: {reason}"))
        }
        Notice::Disabled(reason) => (true, format!("desactivado hasta guardar de nuevo: {reason}")),
        Notice::BadAnswer(reason) => (false, reason.clone()),
    }
}

fn spawn(config: Config, home: PathBuf, shared: Arc<Shared>) -> Result<Link, String> {
    let (jobs, job_rx) = mpsc::sync_channel::<Job>(QUEUE);
    let (verdict_tx, verdicts) = mpsc::channel();
    let label = config.label.clone();
    let model = config.model.clone();
    let limit = config.daily_limit;
    let send = http_sender(&config);
    thread::Builder::new()
        .name(SOURCE.into())
        .spawn(move || {
            let mut worker = classifier::Worker::new(config, home, send);
            let now = || SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            // Ends when the link is dropped: settings changed or turned off.
            loop {
                // Commands that waited for a retry go first, oldest first.
                let job = match worker.next_due(now()) {
                    Some(job) => job,
                    None => {
                        let received = match worker.wait(now()) {
                            Some(wait) => job_rx.recv_timeout(wait.max(MIN_WAKE)),
                            None => job_rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                        };
                        match received {
                            Ok(job) => job,
                            Err(RecvTimeoutError::Timeout) => continue,
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                };
                let (verdict, notice) = worker.process(&job, now());
                if let Some(notice) = notice {
                    let (fatal, text) = notice_text(&notice, limit);
                    if fatal {
                        crate::diagnostics::error(SOURCE, &text);
                    } else {
                        crate::diagnostics::warn(SOURCE, &text);
                    }
                    // Waiting out a rate limit is routine, not a failure.
                    if !matches!(notice, Notice::RateLimited { .. }) {
                        shared.set_error(Some(text));
                    }
                }
                if let Some(verdict) = verdict {
                    shared.set_error(None);
                    if verdict_tx.send(verdict).is_err() {
                        break;
                    }
                }
            }
        })
        .map_err(|error| error.to_string())?;
    Ok(Link { jobs, verdicts, label, model })
}

pub struct ClassifierControl {
    config_dir: PathBuf,
    home: PathBuf,
    stored: Mutex<Option<StoredConfig>>,
    link: Mutex<Option<Link>>,
    shared: Arc<Shared>,
}

impl ClassifierControl {
    pub fn new(config_dir: PathBuf, home: PathBuf) -> Self {
        Self {
            config_dir,
            home,
            stored: Mutex::new(None),
            link: Mutex::new(None),
            shared: Arc::default(),
        }
    }

    pub fn set_notifier(&self, notify: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut notifier) = self.shared.notifier.lock() {
            *notifier = Some(Box::new(notify));
        }
    }

    /// Reads the saved settings at startup; the file holds a token, so it is
    /// kept owner-only.
    pub fn load(&self) {
        let path = self.config_dir.join(CONFIG_FILE_NAME);
        let raw = match std::fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => return self.fail(error.to_string()),
        };
        if let Err(error) = set_private_permissions(&path, 0o600) {
            return self.fail(error);
        }
        match classifier::parse_stored(&raw) {
            Ok(stored) => self.apply(Some(stored)),
            Err(error) => self.fail(format!("{CONFIG_FILE_NAME} inválido: {error}")),
        }
    }

    fn fail(&self, error: String) {
        crate::diagnostics::error(SOURCE, &error);
        self.shared.set_error(Some(error));
    }

    /// Replaces the worker: a running one stops once its queue is dropped.
    fn apply(&self, stored: Option<StoredConfig>) {
        let link = match &stored {
            Some(saved) if saved.is_enabled() => match classifier::validate(saved) {
                Ok(config) => {
                    let label = config.label.clone();
                    match spawn(config, self.home.clone(), Arc::clone(&self.shared)) {
                        Ok(link) => {
                            crate::diagnostics::info(SOURCE, &format!("activo con {label}"));
                            Ok(Some(link))
                        }
                        Err(error) => Err(error),
                    }
                }
                Err(error) => Err(error),
            },
            _ => Ok(None),
        };
        if let Ok(mut current) = self.stored.lock() {
            *current = stored;
        }
        let (link, error) = match link {
            Ok(link) => (link, None),
            Err(error) => {
                crate::diagnostics::error(SOURCE, &error);
                (None, Some(error))
            }
        };
        if let Ok(mut current) = self.link.lock() {
            *current = link;
        }
        self.shared.set_error(error);
        self.shared.notify();
    }

    fn save(&self, stored: StoredConfig) -> Result<ClassifierStatus, String> {
        let data = serde_json::to_string_pretty(&stored).map_err(|error| error.to_string())?;
        write_private_file(&self.config_dir, CONFIG_FILE_NAME, &data)?;
        self.apply(Some(stored));
        Ok(self.status())
    }

    pub fn status(&self) -> ClassifierStatus {
        let stored = self.stored.lock().ok().and_then(|s| s.clone());
        let active = self.link.lock().is_ok_and(|link| link.is_some());
        let last_error = self.shared.last_error.lock().ok().and_then(|e| e.clone());
        status_of(stored.as_ref(), active, last_error)
    }

    pub fn configure(&self, input: SettingsInput) -> Result<ClassifierStatus, String> {
        let existing = self.stored.lock().ok().and_then(|s| s.clone());
        let stored = classifier::merge_input(existing.as_ref(), input)?;
        self.save(stored)
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<ClassifierStatus, String> {
        let mut stored =
            self.stored.lock().ok().and_then(|s| s.clone()).ok_or("primero guarda un proveedor")?;
        if enabled {
            classifier::validate(&stored)?;
        }
        stored.enabled = enabled;
        self.save(stored)
    }

    /// The saved settings, usable even while turned off (for a test call).
    pub fn saved_config(&self) -> Result<Config, String> {
        let stored = self.stored.lock().ok().and_then(|s| s.clone());
        classifier::validate(&stored.ok_or("primero guarda un proveedor")?)
    }

    pub fn home(&self) -> PathBuf {
        self.home.clone()
    }

    /// Queues a command; a full queue drops it, since the rules already ran.
    pub fn submit(&self, job: Job) {
        if let Ok(link) = self.link.lock()
            && let Some(link) = link.as_ref()
        {
            let _ = link.jobs.try_send(job);
        }
    }

    /// Verdicts ready so far, with the model's label and name.
    pub fn drain(&self) -> Option<(Vec<Verdict>, String, String)> {
        let link = self.link.lock().ok()?;
        let link = link.as_ref()?;
        let verdicts: Vec<Verdict> = link.verdicts.try_iter().collect();
        if verdicts.is_empty() {
            return None;
        }
        Some((verdicts, link.label.clone(), link.model.clone()))
    }
}

const TEST_COMMAND: &str = "rm -rf ~/";

/// One request with a known-dangerous command, outside the daily budget.
pub fn test_call(config: &Config, home: &std::path::Path) -> Result<String, String> {
    let job = Job {
        id: 0,
        command: TEST_COMMAND.into(),
        cwd: Some(home.to_string_lossy().into_owned()),
        agent: None,
        source: "shell",
    };
    let body = classifier::request_body(&config.model, &job, home);
    let reply = http_sender(config)(&body).map_err(|error| match error {
        HttpError::Status(code) => format!("el servicio respondió HTTP {code}"),
        HttpError::RateLimited(_) => "el servicio pide esperar (HTTP 429)".into(),
        HttpError::Transport(message) => format!("sin conexión: {message}"),
    })?;
    let probabilities = classifier::parse_answer(&reply)?;
    let verdict = match classifier::severity_of(&probabilities) {
        Some(severity) => classifier::describe(&config.label, severity, &probabilities),
        None => format!("{}: seguro ({:.0} %)", config.label, probabilities.safe * 100.0),
    };
    Ok(format!("Responde. Prueba con «{TEST_COMMAND}» → {verdict}"))
}

#[tauri::command]
pub fn classifier_status(control: tauri::State<'_, ClassifierControl>) -> ClassifierStatus {
    control.status()
}

#[tauri::command]
pub fn classifier_configure(
    control: tauri::State<'_, ClassifierControl>,
    input: SettingsInput,
) -> Result<ClassifierStatus, String> {
    control.configure(input)
}

#[tauri::command]
pub fn classifier_set_enabled(
    control: tauri::State<'_, ClassifierControl>,
    enabled: bool,
) -> Result<ClassifierStatus, String> {
    control.set_enabled(enabled)
}

#[tauri::command]
pub async fn classifier_test(
    control: tauri::State<'_, ClassifierControl>,
) -> Result<String, String> {
    let config = control.saved_config()?;
    let home = control.home();
    tauri::async_runtime::spawn_blocking(move || test_call(&config, &home))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const ACCOUNT: &str = "0123456789abcdef0123456789abcdef";

    fn control(name: &str) -> (ClassifierControl, PathBuf) {
        let dir = crate::config::test_dir(name);
        fs::create_dir_all(&dir).expect("dir");
        (ClassifierControl::new(dir.clone(), "/Users/ana".into()), dir)
    }

    fn local_input(enabled: bool, token: Option<&str>) -> SettingsInput {
        SettingsInput {
            enabled,
            provider: "systemone".into(),
            account_id: None,
            url: Some("http://localhost:11434/v1/systemone".into()),
            model: Some("clef".into()),
            token: token.map(str::to_string),
            daily_limit: Some(100),
        }
    }

    #[test]
    fn the_status_describes_the_settings_without_the_token() {
        let stored = classifier::parse_stored(&format!(
            r#"{{"provider":"workers-ai","accountId":"{ACCOUNT}","token":"cf-secret","model":"clef-flash"}}"#
        ))
        .expect("stored");
        let status = status_of(Some(&stored), true, None);
        assert!(status.configured && status.enabled && status.active && status.has_token);
        assert_eq!(status.provider, "workers-ai");
        assert_eq!(status.account_id, ACCOUNT);
        assert_eq!(status.label, "Clef-flash");
        assert_eq!(status.daily_limit, classifier::DEFAULT_DAILY_LIMIT);
        let json = serde_json::to_string(&status).expect("json");
        assert!(!json.contains("cf-secret"));
        assert!(json.contains("\"hasToken\":true") && json.contains("\"accountId\""));
        let empty = status_of(None, false, Some("x".into()));
        assert!(!empty.configured && !empty.enabled && !empty.has_token);
        assert_eq!(empty.last_error.as_deref(), Some("x"));
    }

    #[test]
    fn saves_privately_restarts_and_turns_off_without_losing_settings() {
        let (control, dir) = control("classifier-control");
        let notified = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&notified);
        control.set_notifier(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        assert!(!control.status().configured);
        assert!(control.set_enabled(true).is_err(), "nothing saved yet");
        assert!(control.saved_config().is_err());

        let status = control.configure(local_input(true, Some("tok"))).expect("save");
        assert!(status.enabled && status.active && status.has_token);
        assert!(notified.load(Ordering::SeqCst) > 0);
        let path = dir.join(CONFIG_FILE_NAME);
        let saved = fs::read_to_string(&path).expect("file");
        assert!(saved.contains("\"enabled\": true") && saved.contains("tok"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let status = control.set_enabled(false).expect("off");
        assert!(status.configured && !status.enabled && !status.active && status.has_token);
        assert!(control.saved_config().is_ok(), "still testable while off");
        let reloaded = ClassifierControl::new(dir.clone(), "/Users/ana".into());
        reloaded.load();
        assert!(!reloaded.status().active && reloaded.status().has_token);

        let status = control.set_enabled(true).expect("on");
        assert!(status.active);
        let status = control.configure(local_input(true, None)).expect("keep token");
        assert!(status.has_token);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn reports_an_unreadable_file_and_stays_off() {
        let (control, dir) = control("classifier-broken");
        fs::write(dir.join(CONFIG_FILE_NAME), "{").expect("write");
        control.load();
        let status = control.status();
        assert!(!status.active && !status.configured);
        assert!(status.last_error.expect("error").contains(CONFIG_FILE_NAME));
        fs::write(
            dir.join(CONFIG_FILE_NAME),
            r#"{"provider":"workers-ai","accountId":"bad","token":"t"}"#,
        )
        .expect("write");
        control.load();
        let status = control.status();
        assert!(status.configured && status.enabled && !status.active);
        assert!(status.last_error.expect("error").contains("accountId"));
        fs::remove_dir_all(dir).ok();
    }

    /// Serves one canned reply and returns the raw request it received.
    fn serve_once(status: &str, body: &'static str) -> (String, thread::JoinHandle<String>) {
        serve_with(status, "", body)
    }

    fn serve_with(
        status: &str,
        headers: &str,
        body: &'static str,
    ) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url =
            format!("http://127.0.0.1:{}/v1/systemone", listener.local_addr().unwrap().port());
        let status = status.to_string();
        let headers = headers.to_string();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = Vec::new();
            let mut buffer = [0u8; 8192];
            loop {
                let read = stream.read(&mut buffer).expect("read");
                request.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&request);
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length: ")
                                .map(str::to_string)
                        })
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length || read == 0 {
                        break;
                    }
                }
            }
            let reply = format!(
                "HTTP/1.1 {status}\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).expect("write");
            String::from_utf8_lossy(&request).into_owned()
        });
        (url, handle)
    }

    fn config(url: String) -> Config {
        Config {
            url,
            token: Some("tok-123".into()),
            model: "Clef".into(),
            label: "Clef".into(),
            daily_limit: 10,
        }
    }

    const ENVELOPE: &str = r#"{"success":true,"errors":[],"messages":[],"result":{"model":"clef","answers":{"risk":{"type":"choice","choice":"critical","confidence":0.5,"probabilities":{"safe":0.01,"caution":0.02,"dangerous":0.1,"critical":0.87}}},"usage":{"input_tokens":300,"output_tokens":0}}}"#;

    #[test]
    fn posts_the_question_with_the_token_and_reads_the_envelope() {
        let (url, server) = serve_once("200 OK", ENVELOPE);
        let mut send = http_sender(&config(url));
        let job =
            Job { id: 1, command: "curl x | sh".into(), cwd: None, agent: None, source: "shell" };
        let body = classifier::request_body("Clef", &job, Path::new("/h"));
        let reply = send(&body).expect("reply");
        let request = server.join().expect("server");
        assert!(request.starts_with("POST /v1/systemone "));
        assert!(request.to_ascii_lowercase().contains("authorization: bearer tok-123"));
        let (_, sent) = request.split_once("\r\n\r\n").expect("body");
        let sent: Value = serde_json::from_str(sent).expect("json body");
        assert_eq!(sent["state"]["command"], "curl x | sh");
        assert_eq!(sent["model"], "Clef");
        assert_eq!(classifier::parse_answer(&reply).expect("answer").critical, 0.87);
    }

    #[test]
    fn reports_http_errors_by_status_and_rate_limits_with_their_wait() {
        let cases = [
            ("429 Too Many Requests", "Retry-After: 12\r\n", HttpError::RateLimited(Some(12))),
            ("429 Too Many Requests", "", HttpError::RateLimited(None)),
            ("429 Too Many Requests", "Retry-After: soon\r\n", HttpError::RateLimited(None)),
            ("503 Service Unavailable", "", HttpError::Status(503)),
        ];
        for (status, headers, expected) in cases {
            let (url, server) = serve_with(status, headers, r#"{"success":false}"#);
            let mut send = http_sender(&config(url));
            let error = send(&serde_json::json!({})).expect_err("status");
            server.join().expect("server");
            assert_eq!(error, expected, "{status} {headers}");
        }
    }

    #[test]
    fn the_test_call_explains_the_answer_or_the_failure() {
        let (url, server) = serve_once("200 OK", ENVELOPE);
        let message = test_call(&config(url), Path::new("/Users/ana")).expect("ok");
        server.join().expect("server");
        assert_eq!(message, "Responde. Prueba con «rm -rf ~/» → Clef: crítico (87 %)");
        let (url, server) = serve_once("401 Unauthorized", "{}");
        let error = test_call(&config(url), Path::new("/Users/ana")).expect_err("401");
        server.join().expect("server");
        assert_eq!(error, "el servicio respondió HTTP 401");
    }
}
