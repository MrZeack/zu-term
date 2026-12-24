//! Telegram notices: a bot of the user's own messages their private chat when
//! an agent finishes its turn. The bot token is stored in a 0600 file and
//! never returned to the window.

mod antigravity_hook;
mod api;
mod claude_hook;
mod notice;
mod turn_spool;

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::{Emitter, Manager};

use crate::config::{AppPaths, set_private_permissions, write_private_file};
use crate::diagnostics;
use crate::pty::PtyRegistry;
use api::Api;
pub use notice::TurnInput;
use notice::{Throttle, turn_text};
pub use turn_spool::prepare as prepare_turn_spool;
use turn_spool::{MAX_SPOOL_READ, TURN_EVENT, TurnEvent};

pub const CONFIG_FILE_NAME: &str = "telegram.json";
const MAX_CONFIG_BYTES: u64 = 16 * 1024;
const TURN_POLL_INTERVAL: Duration = Duration::from_millis(250);
const LINKED_TEXT: &str =
    "🔗 Zu Term quedó vinculado: te escribiré aquí cuando un agente termine su turno.";
const TEST_TEXT: &str = "🔔 Prueba de Zu Term: los avisos llegan bien.";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Stored {
    token: Option<String>,
    bot: Option<String>,
    chat_id: Option<i64>,
    chat_name: Option<String>,
    enabled: bool,
}

/// What the window may know: never the token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramStatus {
    pub configured: bool,
    pub bot: Option<String>,
    pub linked: bool,
    pub chat_name: Option<String>,
    pub enabled: bool,
    pub claude_hook: bool,
    pub antigravity_hook: bool,
    pub load_error: Option<String>,
}

struct Inner {
    dir: PathBuf,
    home: PathBuf,
    base: String,
    stored: Mutex<Stored>,
    load_error: Mutex<Option<String>>,
    throttle: Mutex<Throttle>,
}

#[derive(Clone)]
pub struct Telegram(Arc<Inner>);

impl Telegram {
    pub fn load(dir: PathBuf, home: PathBuf) -> Self {
        Self::with_base(dir, home, api::BASE_URL)
    }

    fn with_base(dir: PathBuf, home: PathBuf, base: &str) -> Self {
        let path = dir.join(CONFIG_FILE_NAME);
        let (stored, load_error) = match read_stored(&path) {
            Ok(stored) => (stored, None),
            Err(error) => {
                diagnostics::error("telegram", &error);
                (Stored::default(), Some(error))
            }
        };
        Self(Arc::new(Inner {
            dir,
            home,
            base: base.to_owned(),
            stored: Mutex::new(stored),
            load_error: Mutex::new(load_error),
            throttle: Mutex::new(Throttle::default()),
        }))
    }

    fn stored(&self) -> Stored {
        self.0.stored.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn save(&self, next: Stored) -> Result<(), String> {
        let data = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
        write_private_file(&self.0.dir, CONFIG_FILE_NAME, &data)?;
        if let Ok(mut stored) = self.0.stored.lock() {
            *stored = next;
        }
        if let Ok(mut error) = self.0.load_error.lock() {
            *error = None;
        }
        Ok(())
    }

    fn api(&self) -> Result<(Api, Stored), String> {
        let stored = self.stored();
        let token = stored.token.as_deref().ok_or("Primero guarda el token del bot.")?;
        Ok((Api::new(&self.0.base, token), stored))
    }

    fn linked_api(&self) -> Result<(Api, i64), String> {
        let (api, stored) = self.api()?;
        let chat = stored.chat_id.ok_or("Primero vincula tu chat con el bot.")?;
        Ok((api, chat))
    }

    pub fn status(&self) -> TelegramStatus {
        let stored = self.stored();
        TelegramStatus {
            configured: stored.token.is_some(),
            bot: stored.bot,
            linked: stored.chat_id.is_some(),
            chat_name: stored.chat_name,
            enabled: stored.enabled && stored.chat_id.is_some(),
            claude_hook: claude_hook::installed(&self.0.home),
            antigravity_hook: antigravity_hook::installed(&self.0.home),
            load_error: self.0.load_error.lock().ok().and_then(|e| e.clone()),
        }
    }

    /// Checks the token with Telegram and stores it; a new bot starts unlinked.
    pub fn configure(&self, token: &str) -> Result<TelegramStatus, String> {
        let token = token.trim();
        if !api::valid_token(token) {
            return Err("Ese no parece un token de BotFather (número:clave).".into());
        }
        let bot = Api::new(&self.0.base, token).bot_name()?;
        let current = self.stored();
        let same = current.token.as_deref() == Some(token);
        self.save(Stored {
            token: Some(token.to_owned()),
            bot: Some(bot),
            chat_id: current.chat_id.filter(|_| same),
            chat_name: current.chat_name.filter(|_| same),
            enabled: same && current.enabled,
        })?;
        Ok(self.status())
    }

    /// Links the private chat that last sent `/start` and turns notices on.
    pub fn link(&self) -> Result<TelegramStatus, String> {
        let (api, stored) = self.api()?;
        let bot = stored.bot.clone().unwrap_or_else(|| "tu bot".into());
        let chat = api.start_chat()?.ok_or_else(|| {
            format!("No encontré tu /start: escríbele /start a @{bot} y vuelve a pulsar Vincular.")
        })?;
        api.send(chat.id, LINKED_TEXT)?;
        self.save(Stored {
            chat_id: Some(chat.id),
            chat_name: Some(chat.name).filter(|n| !n.is_empty()),
            enabled: true,
            ..stored
        })?;
        Ok(self.status())
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<TelegramStatus, String> {
        let stored = self.stored();
        if enabled && stored.chat_id.is_none() {
            return Err("Primero vincula tu chat con el bot.".into());
        }
        self.save(Stored { enabled, ..stored })?;
        Ok(self.status())
    }

    pub fn forget(&self) -> Result<TelegramStatus, String> {
        match fs::remove_file(self.0.dir.join(CONFIG_FILE_NAME)) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        if let Ok(mut stored) = self.0.stored.lock() {
            *stored = Stored::default();
        }
        if let Ok(mut error) = self.0.load_error.lock() {
            *error = None;
        }
        Ok(self.status())
    }

    pub fn test(&self) -> Result<String, String> {
        let (api, chat) = self.linked_api()?;
        api.send(chat, TEST_TEXT)?;
        Ok("Mensaje de prueba enviado.".into())
    }

    /// Sends a turn notice; `Ok(false)` when off, unlinked or throttled.
    pub fn notify_turn(&self, input: &TurnInput) -> Result<bool, String> {
        let Some(text) = turn_text(input) else {
            return Err("agente desconocido".into());
        };
        let stored = self.stored();
        let (Some(token), Some(chat), true) = (stored.token, stored.chat_id, stored.enabled) else {
            return Ok(false);
        };
        let allowed = self
            .0
            .throttle
            .lock()
            .map(|mut t| t.allow(&input.pane_key, Instant::now()))
            .unwrap_or(false);
        if !allowed {
            return Ok(false);
        }
        Api::new(&self.0.base, &token).send(chat, &text)?;
        Ok(true)
    }

    pub fn install_claude_hook(&self) -> Result<TelegramStatus, String> {
        claude_hook::install(&self.0.home)?;
        Ok(self.status())
    }

    pub fn uninstall_claude_hook(&self) -> Result<TelegramStatus, String> {
        claude_hook::uninstall(&self.0.home)?;
        Ok(self.status())
    }

    pub fn install_antigravity_hook(&self) -> Result<TelegramStatus, String> {
        antigravity_hook::install(&self.0.home)?;
        Ok(self.status())
    }

    pub fn uninstall_antigravity_hook(&self) -> Result<TelegramStatus, String> {
        antigravity_hook::uninstall(&self.0.home)?;
        Ok(self.status())
    }
}

/// Polls the private turn spool and notifies the window owning each PTY.
pub fn start<R: tauri::Runtime>(app: tauri::AppHandle<R>, paths: &AppPaths) -> Result<(), String> {
    let spool = turn_spool::prepare(&paths.config)?;
    thread::Builder::new()
        .name("telegram-turns".into())
        .spawn(move || {
            loop {
                thread::sleep(TURN_POLL_INTERVAL);
                let records = turn_spool::parse(&turn_spool::take(&spool, MAX_SPOOL_READ));
                if records.is_empty() {
                    continue;
                }
                let Some(registry) = app.try_state::<PtyRegistry>() else {
                    continue;
                };
                for record in records {
                    if let Some(owner) = registry.owner_of(record.pty_id) {
                        let event = TurnEvent { pty_id: record.pty_id, agent: record.agent };
                        let _ = app.emit_to(owner.as_str(), TURN_EVENT, &event);
                    }
                }
            }
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Reads a JSON settings object (`{}` if absent); refuses malformed content.
pub(crate) fn read_json_object(path: &Path, display: &str) -> Result<Map<String, Value>, String> {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str::<Value>(&raw)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .ok_or_else(|| format!("{display} no es un objeto JSON válido.")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Map::new()),
        Err(error) => Err(error.to_string()),
    }
}

fn read_stored(path: &std::path::Path) -> Result<Stored, String> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Stored::default()),
        Err(error) => return Err(format!("{CONFIG_FILE_NAME}: {error}")),
    };
    if metadata.len() > MAX_CONFIG_BYTES {
        return Err(format!("{CONFIG_FILE_NAME} es demasiado grande."));
    }
    set_private_permissions(path, 0o600)?;
    let raw = fs::read_to_string(path).map_err(|e| format!("{CONFIG_FILE_NAME}: {e}"))?;
    let stored: Stored =
        serde_json::from_str(&raw).map_err(|e| format!("{CONFIG_FILE_NAME} inválido: {e}"))?;
    if stored.token.as_deref().is_some_and(|t| !api::valid_token(t)) {
        return Err(format!("{CONFIG_FILE_NAME} tiene un token inválido."));
    }
    Ok(stored)
}

/// Runs blocking work (network, files) off the main thread.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn telegram_status(telegram: tauri::State<'_, Telegram>) -> TelegramStatus {
    telegram.status()
}

#[tauri::command]
pub async fn telegram_configure(
    telegram: tauri::State<'_, Telegram>,
    token: String,
) -> Result<TelegramStatus, String> {
    let telegram = telegram.inner().clone();
    blocking(move || telegram.configure(&token)).await
}

#[tauri::command]
pub async fn telegram_link(telegram: tauri::State<'_, Telegram>) -> Result<TelegramStatus, String> {
    let telegram = telegram.inner().clone();
    blocking(move || telegram.link()).await
}

#[tauri::command]
pub fn telegram_set_enabled(
    telegram: tauri::State<'_, Telegram>,
    enabled: bool,
) -> Result<TelegramStatus, String> {
    telegram.set_enabled(enabled)
}

#[tauri::command]
pub fn telegram_forget(telegram: tauri::State<'_, Telegram>) -> Result<TelegramStatus, String> {
    telegram.forget()
}

#[tauri::command]
pub async fn telegram_test(telegram: tauri::State<'_, Telegram>) -> Result<String, String> {
    let telegram = telegram.inner().clone();
    blocking(move || telegram.test()).await
}

#[tauri::command]
pub async fn telegram_notify_turn(
    telegram: tauri::State<'_, Telegram>,
    input: TurnInput,
) -> Result<bool, String> {
    let telegram = telegram.inner().clone();
    blocking(move || {
        telegram.notify_turn(&input).inspect_err(|error| {
            diagnostics::warn("telegram", &format!("aviso de fin de turno: {error}"));
        })
    })
    .await
}

#[tauri::command]
pub fn telegram_install_claude_hook(
    telegram: tauri::State<'_, Telegram>,
) -> Result<TelegramStatus, String> {
    telegram.install_claude_hook()
}

#[tauri::command]
pub fn telegram_uninstall_claude_hook(
    telegram: tauri::State<'_, Telegram>,
) -> Result<TelegramStatus, String> {
    telegram.uninstall_claude_hook()
}

#[tauri::command]
pub fn telegram_install_antigravity_hook(
    telegram: tauri::State<'_, Telegram>,
) -> Result<TelegramStatus, String> {
    telegram.install_antigravity_hook()
}

#[tauri::command]
pub fn telegram_uninstall_antigravity_hook(
    telegram: tauri::State<'_, Telegram>,
) -> Result<TelegramStatus, String> {
    telegram.uninstall_antigravity_hook()
}

#[cfg(test)]
mod tests {
    use super::api::tests::{TOKEN, serve, serve_many};
    use super::*;
    use crate::config::test_dir;

    const ME: &str = r#"{"ok":true,"result":{"id":1,"is_bot":true,"username":"zu_bot"}}"#;
    const START: &str = r#"{"ok":true,"result":[{"update_id":1,"message":{"text":"/start","chat":{"id":42,"type":"private","first_name":"Ana"}}}]}"#;
    const SENT: &str = r#"{"ok":true,"result":{"message_id":1}}"#;

    fn telegram(base: &str) -> (Telegram, PathBuf) {
        let dir = test_dir("telegram");
        (Telegram::with_base(dir.clone(), dir.join("home"), base), dir)
    }

    fn turn(pane: &str) -> TurnInput {
        TurnInput {
            agent: "claude".into(),
            pane_key: pane.into(),
            workspace: Some("zu".into()),
            place: "desktop".into(),
        }
    }

    /// Sets up a stored, linked bot without going through the network.
    fn linked(base: &str) -> (Telegram, PathBuf) {
        let (telegram, dir) = telegram(base);
        telegram
            .save(Stored {
                token: Some(TOKEN.into()),
                bot: Some("zu_bot".into()),
                chat_id: Some(42),
                chat_name: Some("Ana".into()),
                enabled: true,
            })
            .expect("save");
        (telegram, dir)
    }

    #[test]
    fn stores_a_checked_token_privately_and_never_reports_it() {
        let (base, server) = serve("200 OK", ME);
        let (telegram, dir) = telegram(&base);
        assert!(telegram.configure("no-es-token").is_err());
        let status = telegram.configure(&format!("  {TOKEN}\n")).expect("configure");
        server.join().expect("server");
        assert!(status.configured && !status.linked && !status.enabled);
        assert_eq!(status.bot.as_deref(), Some("zu_bot"));
        assert!(!serde_json::to_string(&status).expect("json").contains("AAH_"));

        let path = dir.join(CONFIG_FILE_NAME);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).expect("meta").permissions().mode() & 0o777, 0o600);
        }
        let reloaded = Telegram::with_base(dir.clone(), dir.join("home"), &base);
        assert_eq!(reloaded.status(), status);
    }

    #[test]
    fn links_the_start_chat_and_confirms_there() {
        let (base, server) = serve_many(vec![("200 OK".into(), START), ("200 OK".into(), SENT)]);
        let (telegram, _dir) = linked(&base);
        telegram
            .save(Stored { chat_id: None, chat_name: None, enabled: false, ..telegram.stored() })
            .expect("save");
        let status = telegram.link().expect("link");
        let requests = server.join().expect("server");
        assert!(requests[0].contains("/getUpdates "), "{}", requests[0]);
        assert!(requests[1].contains("/sendMessage "), "{}", requests[1]);
        let body: serde_json::Value =
            serde_json::from_str(requests[1].split("\r\n\r\n").nth(1).expect("body"))
                .expect("json");
        assert_eq!(body["chat_id"], 42);
        assert!(status.linked && status.enabled);
        assert_eq!(status.chat_name.as_deref(), Some("Ana"));
    }

    #[test]
    fn link_needs_a_start_message() {
        let (base, server) = serve("200 OK", r#"{"ok":true,"result":[]}"#);
        let (telegram, _dir) = linked(&base);
        let error = telegram.link().expect_err("no start");
        server.join().expect("server");
        assert!(error.contains("/start a @zu_bot"), "{error}");
    }

    #[test]
    fn sends_turn_notices_only_when_on_and_not_too_often() {
        let (base, server) = serve("200 OK", SENT);
        let (telegram, _dir) = linked(&base);
        assert_eq!(telegram.notify_turn(&turn("p1")), Ok(true));
        let request = server.join().expect("server");
        assert!(request.contains("Claude termin"), "{request}");
        assert_eq!(telegram.notify_turn(&turn("p1")), Ok(false), "same pane right away");

        telegram.set_enabled(false).expect("off");
        assert_eq!(telegram.notify_turn(&turn("p2")), Ok(false));
        let mut unknown = turn("p3");
        unknown.agent = "bash".into();
        assert!(telegram.notify_turn(&unknown).is_err());
    }

    #[test]
    fn cannot_turn_on_without_a_chat_and_forget_removes_everything() {
        let (telegram, dir) = linked("http://127.0.0.1:9");
        telegram.save(Stored { chat_id: None, ..telegram.stored() }).expect("save");
        assert!(telegram.set_enabled(true).is_err());
        assert!(!telegram.status().enabled);

        let status = telegram.forget().expect("forget");
        assert!(!status.configured && status.bot.is_none());
        assert!(!dir.join(CONFIG_FILE_NAME).exists());
    }

    #[test]
    fn reports_a_broken_file_without_using_it() {
        let dir = test_dir("telegram-broken");
        fs::create_dir_all(&dir).expect("dir");
        fs::write(dir.join(CONFIG_FILE_NAME), r#"{"token":"x"}"#).expect("write");
        let telegram = Telegram::with_base(dir.clone(), dir.join("home"), "http://127.0.0.1:9");
        let status = telegram.status();
        assert!(!status.configured);
        assert!(status.load_error.expect("error").contains("token inválido"));
    }

    #[test]
    fn install_and_uninstall_antigravity_hook_updates_status() {
        let (telegram, _dir) = telegram("http://127.0.0.1:9");
        assert!(!telegram.status().antigravity_hook);
        let installed = telegram.install_antigravity_hook().expect("install");
        assert!(installed.antigravity_hook);
        let removed = telegram.uninstall_antigravity_hook().expect("uninstall");
        assert!(!removed.antigravity_hook);
    }
}
