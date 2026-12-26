use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::{SinkExt, StreamExt};
use hkdf::Hkdf;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, Uri};

use crate::agent_usage::AgentUsageSnapshot;
use crate::config::{AppPaths, write_private_file};
use crate::pty::{PtyRegistry, RemoteSubscription};

pub const REMOTE_STATUS_EVENT: &str = "zu-term://remote-status";
const REMOTE_CONFIG_FILE: &str = "remote.json";
const MAX_REMOTE_CONFIG_BYTES: usize = 64 * 1024;
// E2E protocol v2; must match apps/web/src/core/crypto/e2e.ts.
const E2E_PROTOCOL: &[u8] = b"zu-term-e2e-v2";
const DESKTOP_TO_PHONE: &[u8] = b"zu-term-v2 desktop->phone";
const PHONE_TO_DESKTOP: &[u8] = b"zu-term-v2 phone->desktop";
const STREAM_NONCE_BYTES: usize = 16;
const IDENTITY_FILE: &str = "remote-identity.key";
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
const STABLE_SESSION_THRESHOLD: Duration = Duration::from_secs(10);
const CLOSE_CODE_REPLACED: u16 = 4001;
const CLOSE_CODE_REVOKED: u16 = 4003;
const MAX_SNAPSHOT_CHUNK_BYTES: usize = 48 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteConfig {
    /// No default relay: the user enters the one they host or trust.
    pub server_url: String,
    #[serde(default)]
    pub device_token: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub keep_awake: bool,
    /// Public keys of the phones the user approved after comparing
    /// fingerprints; nothing else can open a stream.
    #[serde(default)]
    pub authorized_clients: Vec<String>,
}

impl RemoteConfig {
    pub fn authorizes(&self, public_key: &str) -> bool {
        self.authorized_clients.iter().any(|key| key == public_key)
    }
}

pub const MAX_PENDING_CLIENTS: usize = 8;
pub const MAX_ACTIVE_STREAMS: usize = 32;

fn is_valid_p256_public_key(public_key: &str) -> bool {
    public_key_bytes(public_key).is_ok_and(|bytes| PublicKey::from_sec1_bytes(&bytes).is_ok())
}

fn fingerprint_of(public_key: &str) -> String {
    BASE64.decode(public_key).map(|raw| format_fingerprint(&raw)).unwrap_or_default()
}

// DEFERRED(D-4)
/// Records a phone that asked for a stream and is not approved yet. Rejects
/// invalid keys and rotates oldest entries so floods cannot block pairing.
pub fn note_pending(pending: &mut Vec<String>, public_key: &str) -> bool {
    if !is_valid_p256_public_key(public_key) || pending.iter().any(|key| key == public_key) {
        return false;
    }
    if pending.len() >= MAX_PENDING_CLIENTS {
        pending.remove(0);
    }
    pending.push(public_key.to_owned());
    true
}

pub fn resolve_pending(
    pending: &mut Vec<String>,
    config: &mut RemoteConfig,
    fingerprint: &str,
    allow: bool,
) -> Result<(), String> {
    let index = pending
        .iter()
        .position(|key| fingerprint_of(key) == fingerprint)
        .ok_or("Esa solicitud ya no está pendiente.")?;
    let key = pending.remove(index);
    if allow && !config.authorizes(&key) {
        config.authorized_clients.push(key);
    }
    Ok(())
}

/// Removes an approved phone; returns its key so its streams can be closed.
pub fn revoke_client(config: &mut RemoteConfig, fingerprint: &str) -> Option<String> {
    let index =
        config.authorized_clients.iter().position(|key| fingerprint_of(key) == fingerprint)?;
    Some(config.authorized_clients.remove(index))
}

/// Phone input of one stream: opened with the stream key, and only the next
/// counter is accepted, so the relay cannot replay, drop or reorder it.
pub struct InputStream {
    pty_id: u32,
    key: [u8; 32],
    next: u64,
}

impl InputStream {
    pub fn new(pty_id: u32, key: [u8; 32]) -> Self {
        Self { pty_id, key, next: 0 }
    }

    pub fn open(&mut self, seq: u64, ciphertext_b64: &str) -> Result<Vec<u8>, String> {
        if seq != self.next {
            return Err("out-of-order input frame".into());
        }
        let plain = open_frame(&self.key, seq, &input_aad(self.pty_id), ciphertext_b64)?;
        self.next += 1;
        Ok(plain)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAgentInfo {
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<AgentUsageSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAttentionInfo {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemotePaneSummary {
    pub pane_id: String,
    pub pty_id: u32,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<RemoteAgentInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attention: Option<RemoteAttentionInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWindowSummary {
    pub window_id: String,
    pub workspace_id: Option<String>,
    pub workspace_name: Option<String>,
    pub active_pane_id: String,
    pub panes: Vec<RemotePaneSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    pub state: String,
    pub server_url: String,
    pub has_token: bool,
    pub enabled: bool,
    pub keep_awake: bool,
    pub viewers: u32,
    pub fingerprint: String,
    pub last_error: Option<String>,
    /// Fingerprints of phones waiting for approval and of approved phones.
    pub pending_clients: Vec<String>,
    pub authorized_clients: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
enum RelayInbound {
    #[serde(rename = "relay.subscribe")]
    Subscribe {
        #[serde(rename = "clientId")]
        client_id: String,
        #[serde(rename = "ptyId")]
        pty_id: u32,
        #[serde(rename = "clientE2ePublicKey")]
        client_e2e_public_key: String,
        #[serde(rename = "clientNonce")]
        client_nonce: String,
    },
    #[serde(rename = "relay.unsubscribe")]
    Unsubscribe {
        #[serde(rename = "clientId")]
        client_id: String,
        #[serde(rename = "ptyId")]
        pty_id: u32,
    },
    #[serde(rename = "relay.pty_input")]
    PtyInput {
        #[serde(rename = "clientId")]
        client_id: String,
        #[serde(rename = "ptyId")]
        pty_id: u32,
        seq: u64,
        ciphertext: String,
    },
    #[serde(rename = "relay.viewers")]
    Viewers { count: u32 },
    #[serde(rename = "ping")]
    Ping { ts: Option<u64> },
    #[serde(rename = "pong")]
    Pong {},
}

pub struct RemoteKeyPair {
    secret: SecretKey,
    public_b64: String,
    fingerprint: String,
}

/// Keys of one PTY stream, seen from the desktop: `send` seals output for the
/// phone, `receive` opens the phone's input.
#[derive(Clone, Copy)]
pub struct StreamKeys {
    pub send: [u8; 32],
    pub receive: [u8; 32],
}

impl RemoteKeyPair {
    pub fn generate() -> Result<Self, String> {
        let mut raw = [0u8; 32];
        let secret = loop {
            getrandom::fill(&mut raw).map_err(|e| format!("rng error: {e}"))?;
            if let Ok(sk) = SecretKey::from_slice(&raw) {
                break sk;
            }
        };
        Ok(Self::from_secret(secret))
    }

    /// The identity phones pin: created once and kept in a private file, so
    /// its fingerprint never changes across restarts.
    pub fn load_or_create(dir: &Path) -> Result<Self, String> {
        let path = dir.join(IDENTITY_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let raw = BASE64.decode(text.trim()).map_err(|_| "remote identity is corrupt")?;
                let secret =
                    SecretKey::from_slice(&raw).map_err(|_| "remote identity is corrupt")?;
                Ok(Self::from_secret(secret))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let keys = Self::generate()?;
                write_private_file(dir, IDENTITY_FILE, &BASE64.encode(keys.secret.to_bytes()))?;
                Ok(keys)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    fn from_secret(secret: SecretKey) -> Self {
        let public = secret.public_key();
        let point = public.to_sec1_point(false);
        let pub_bytes = point.as_bytes();
        let public_b64 = BASE64.encode(pub_bytes);
        let fingerprint = format_fingerprint(pub_bytes);
        Self { secret, public_b64, fingerprint }
    }

    pub fn public_key_b64(&self) -> &str {
        &self.public_b64
    }

    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Fresh keys for one stream: ECDH of both identities, salted with both
    /// public keys and a random nonce from each side, one key per direction.
    pub fn derive_stream_keys(
        &self,
        phone_public_b64: &str,
        client_nonce_b64: &str,
        desktop_nonce_b64: &str,
    ) -> Result<StreamKeys, String> {
        let phone_bytes = public_key_bytes(phone_public_b64)?;
        let phone_pub =
            PublicKey::from_sec1_bytes(&phone_bytes).map_err(|_| "invalid P-256 point")?;
        let shared =
            p256::ecdh::diffie_hellman(self.secret.to_nonzero_scalar(), phone_pub.as_affine());
        let desktop_bytes = BASE64.decode(&self.public_b64).map_err(|_| "invalid own key")?;
        let mut transcript = Sha256::new();
        transcript.update(E2E_PROTOCOL);
        transcript.update(&desktop_bytes);
        transcript.update(&phone_bytes);
        transcript.update(stream_nonce(client_nonce_b64)?);
        transcript.update(stream_nonce(desktop_nonce_b64)?);
        let salt = transcript.finalize();
        let hk = Hkdf::<Sha256>::new(Some(salt.as_slice()), shared.raw_secret_bytes().as_slice());
        let mut keys = StreamKeys { send: [0; 32], receive: [0; 32] };
        hk.expand(DESKTOP_TO_PHONE, &mut keys.send).map_err(|_| "hkdf expand failed")?;
        hk.expand(PHONE_TO_DESKTOP, &mut keys.receive).map_err(|_| "hkdf expand failed")?;
        Ok(keys)
    }
}

fn public_key_bytes(public_b64: &str) -> Result<Vec<u8>, String> {
    let bytes = BASE64.decode(public_b64).map_err(|_| "invalid public key base64")?;
    if bytes.len() != 65 || bytes[0] != 0x04 {
        return Err("invalid uncompressed P-256 public key".into());
    }
    Ok(bytes)
}

fn stream_nonce(nonce_b64: &str) -> Result<[u8; STREAM_NONCE_BYTES], String> {
    let bytes = BASE64.decode(nonce_b64).map_err(|_| "invalid stream nonce")?;
    bytes.try_into().map_err(|_| "invalid stream nonce".into())
}

/// 128 bits as 8 groups of 4 hex digits, the same text the phone shows.
pub fn format_fingerprint(raw_pub: &[u8]) -> String {
    let digest = Sha256::digest(raw_pub);
    let hex: String = digest[..16].iter().map(|b| format!("{b:02X}")).collect();
    hex.as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn output_aad(pty_id: u32, snapshot: bool) -> String {
    format!("zu-term-v2|{pty_id}|{}", if snapshot { "snapshot" } else { "output" })
}

pub fn input_aad(pty_id: u32) -> String {
    format!("zu-term-v2|{pty_id}|input")
}

/// The frame counter is the AES-GCM nonce: 4 zero bytes and the counter as
/// u64 big-endian, so a key never sees the same nonce twice.
fn frame_nonce(seq: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..].copy_from_slice(&seq.to_be_bytes());
    nonce
}

pub fn seal_frame(key: &[u8; 32], seq: u64, aad: &str, plaintext: &[u8]) -> Result<String, String> {
    let cipher = Aes256Gcm::new(key.into());
    let sealed = cipher
        .encrypt((&frame_nonce(seq)).into(), Payload { msg: plaintext, aad: aad.as_bytes() })
        .map_err(|_| "aes-gcm encrypt failed")?;
    Ok(BASE64.encode(sealed))
}

pub fn open_frame(
    key: &[u8; 32],
    seq: u64,
    aad: &str,
    ciphertext_b64: &str,
) -> Result<Vec<u8>, String> {
    let ciphertext = BASE64.decode(ciphertext_b64).map_err(|_| "invalid ciphertext base64")?;
    let cipher = Aes256Gcm::new(key.into());
    cipher
        .decrypt((&frame_nonce(seq)).into(), Payload { msg: &ciphertext, aad: aad.as_bytes() })
        .map_err(|_| "aes-gcm decrypt failed".into())
}

pub fn normalize_server_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("La URL del servidor no puede estar vacía.".into());
    }
    if trimmed.chars().any(char::is_whitespace) || trimmed.contains('?') || trimmed.contains('#') {
        return Err("URL del servidor inválida.".into());
    }
    let (scheme, is_plain, rest) = if let Some(rest) = trimmed.strip_prefix("https://") {
        ("https", false, rest)
    } else if let Some(rest) = trimmed.strip_prefix("wss://") {
        ("https", false, rest)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        ("http", true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("ws://") {
        ("http", true, rest)
    } else {
        return Err("La URL debe empezar con https:// (o http://127.0.0.1 en desarrollo).".into());
    };
    if rest.is_empty() {
        return Err("URL del servidor inválida.".into());
    }
    let uri: Uri =
        format!("{scheme}://{rest}").parse().map_err(|_| "URL del servidor inválida.")?;
    let authority = uri.authority().ok_or("URL del servidor inválida.")?;
    if authority.as_str().contains('@') {
        return Err("URL del servidor inválida.".into());
    }
    let host = uri.host().ok_or("URL del servidor inválida.")?;
    if host.is_empty() {
        return Err("URL del servidor inválida.".into());
    }
    if is_plain && !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return Err(
            "Por seguridad, solo se permite http/ws en localhost; usa https:// en producción."
                .into(),
        );
    }
    let path = uri.path().trim_end_matches('/');
    Ok(format!("{scheme}://{authority}{path}"))
}

pub fn desktop_ws_url(normalized_server_url: &str) -> Result<String, String> {
    let base = normalize_server_url(normalized_server_url)?;
    if let Some(rest) = base.strip_prefix("https://") {
        Ok(format!("wss://{rest}/v1/ws/desktop"))
    } else if let Some(rest) = base.strip_prefix("http://") {
        Ok(format!("ws://{rest}/v1/ws/desktop"))
    } else {
        Err("URL inválida.".into())
    }
}

fn read_remote_config(dir: &Path) -> RemoteConfig {
    let file = match File::open(dir.join(REMOTE_CONFIG_FILE)) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return RemoteConfig::default(),
        Err(_) => return RemoteConfig::default(),
    };
    let mut bytes = Vec::new();
    if file.take(MAX_REMOTE_CONFIG_BYTES as u64 + 1).read_to_end(&mut bytes).is_err()
        || bytes.len() > MAX_REMOTE_CONFIG_BYTES
    {
        return RemoteConfig::default();
    }
    serde_json::from_slice::<RemoteConfig>(&bytes).unwrap_or_default()
}

fn write_remote_config(dir: &Path, config: &RemoteConfig) -> Result<(), String> {
    let serialized = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    write_private_file(dir, REMOTE_CONFIG_FILE, &serialized)
}

#[derive(Default)]
struct KeepAwakeGuard {
    child: Option<Child>,
}

impl KeepAwakeGuard {
    fn set(&mut self, active: bool) {
        if !active {
            self.stop();
            return;
        }
        if let Some(child) = self.child.as_mut()
            && child.try_wait().ok().flatten().is_none()
        {
            return;
        }
        self.stop();
        self.child = spawn_keep_awake();
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for KeepAwakeGuard {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_keep_awake() -> Option<Child> {
    #[cfg(target_os = "macos")]
    {
        let pid = std::process::id().to_string();
        Command::new("caffeinate")
            .args(["-i", "-w", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("systemd-inhibit")
            .args([
                "--what=idle",
                "--who=ZuTerm",
                "--why=Remote agent control",
                "--mode=block",
                "sleep",
                "infinity",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

struct RemoteState {
    config: RemoteConfig,
    connection_state: String,
    viewers: u32,
    last_error: Option<String>,
    windows: BTreeMap<String, RemoteWindowSummary>,
    pending_clients: Vec<String>,
    keep_awake: KeepAwakeGuard,
    worker_shutdown: Option<watch::Sender<bool>>,
    worker_events: Option<mpsc::UnboundedSender<WorkerCommand>>,
}

enum WorkerCommand {
    PushState(Vec<RemoteWindowSummary>),
    Attention(serde_json::Value),
    /// Closes every stream of a phone whose approval was removed.
    RevokeClient(String),
}

pub struct RemoteManager {
    config_dir: PathBuf,
    app_handle: AppHandle,
    keys: Arc<RemoteKeyPair>,
    state: Arc<Mutex<RemoteState>>,
}

impl RemoteManager {
    pub fn new(app_handle: AppHandle, paths: &AppPaths) -> Result<Self, String> {
        let config = read_remote_config(&paths.config);
        let keys = Arc::new(RemoteKeyPair::load_or_create(&paths.config)?);
        let manager = Self {
            config_dir: paths.config.clone(),
            app_handle,
            keys,
            state: Arc::new(Mutex::new(RemoteState {
                config: config.clone(),
                connection_state: "disconnected".into(),
                viewers: 0,
                last_error: None,
                windows: BTreeMap::new(),
                pending_clients: Vec::new(),
                keep_awake: KeepAwakeGuard::default(),
                worker_shutdown: None,
                worker_events: None,
            })),
        };
        if config.enabled && config.device_token.as_deref().is_some_and(|t| !t.is_empty()) {
            manager.start_worker();
        }
        Ok(manager)
    }

    pub fn status(&self) -> RemoteStatus {
        let guard = self.state.lock().expect("remote state mutex");
        status_from(&guard, self.keys.fingerprint())
    }

    pub fn configure(
        &self,
        server_url: String,
        device_token: Option<String>,
        enabled: bool,
        keep_awake: bool,
    ) -> Result<RemoteStatus, String> {
        let normalized_url = normalize_server_url(&server_url)?;
        let next_config = {
            let mut guard = self.state.lock().map_err(|_| "remote state poisoned")?;
            let resolved_token = match device_token {
                Some(raw) if !raw.trim().is_empty() => Some(raw.trim().to_string()),
                _ => guard.config.device_token.clone(),
            };
            if enabled && resolved_token.is_none() {
                return Err("Ingresa un token de dispositivo antes de conectar.".into());
            }
            guard.config.server_url = normalized_url;
            guard.config.device_token = resolved_token;
            guard.config.enabled = enabled;
            guard.config.keep_awake = keep_awake;
            guard.last_error = None;
            guard.config.clone()
        };

        write_remote_config(&self.config_dir, &next_config)?;
        self.stop_worker();
        if next_config.enabled && next_config.device_token.is_some() {
            self.start_worker();
        } else if let Ok(mut guard) = self.state.lock() {
            guard.keep_awake.set(false);
        }
        let status = self.status();
        self.emit_status(&status);
        Ok(status)
    }

    pub fn disconnect(&self) -> Result<RemoteStatus, String> {
        let next_config = {
            let mut guard = self.state.lock().map_err(|_| "remote state poisoned")?;
            guard.config.enabled = false;
            guard.keep_awake.set(false);
            guard.last_error = None;
            guard.config.clone()
        };
        write_remote_config(&self.config_dir, &next_config)?;
        self.stop_worker();
        let status = self.status();
        self.emit_status(&status);
        Ok(status)
    }

    pub fn set_keep_awake(&self, keep_awake: bool) -> Result<RemoteStatus, String> {
        let next_config = {
            let mut guard = self.state.lock().map_err(|_| "remote state poisoned")?;
            guard.config.keep_awake = keep_awake;
            let active = keep_awake && guard.config.enabled;
            guard.keep_awake.set(active);
            guard.config.clone()
        };
        write_remote_config(&self.config_dir, &next_config)?;
        let status = self.status();
        self.emit_status(&status);
        Ok(status)
    }

    pub fn publish_window(&self, summary: RemoteWindowSummary) {
        if let Ok(mut guard) = self.state.lock() {
            guard.windows.insert(summary.window_id.clone(), summary);
            let snapshot: Vec<RemoteWindowSummary> = guard.windows.values().cloned().collect();
            if let Some(tx) = guard.worker_events.as_ref() {
                let _ = tx.send(WorkerCommand::PushState(snapshot));
            }
        }
    }

    pub fn remove_window(&self, window_id: &str) {
        if let Ok(mut guard) = self.state.lock()
            && guard.windows.remove(window_id).is_some()
        {
            let snapshot: Vec<RemoteWindowSummary> = guard.windows.values().cloned().collect();
            if let Some(tx) = guard.worker_events.as_ref() {
                let _ = tx.send(WorkerCommand::PushState(snapshot));
            }
        }
    }

    pub fn notify_attention(
        &self,
        window_id: String,
        workspace_name: Option<String>,
        pane_id: String,
        pane_title: String,
        kind: String,
        message: Option<String>,
    ) {
        if let Ok(guard) = self.state.lock()
            && let Some(tx) = guard.worker_events.as_ref()
        {
            let mut attention = serde_json::Map::new();
            attention.insert("kind".into(), serde_json::Value::String(kind));
            if let Some(msg) = message {
                attention.insert("message".into(), serde_json::Value::String(msg));
            }
            let payload = serde_json::json!({
                "type": "desktop.attention",
                "windowId": window_id,
                "workspaceName": workspace_name,
                "paneId": pane_id,
                "paneTitle": pane_title,
                "attention": attention,
            });
            let _ = tx.send(WorkerCommand::Attention(payload));
        }
    }

    /// Approves or rejects a phone waiting for a stream, by fingerprint.
    pub fn authorize_client(&self, fingerprint: &str, allow: bool) -> Result<RemoteStatus, String> {
        let config = {
            let mut guard = self.state.lock().map_err(|_| "remote state poisoned")?;
            let state = &mut *guard;
            resolve_pending(&mut state.pending_clients, &mut state.config, fingerprint, allow)?;
            state.config.clone()
        };
        write_remote_config(&self.config_dir, &config)?;
        let status = self.status();
        self.emit_status(&status);
        Ok(status)
    }

    pub fn revoke_client(&self, fingerprint: &str) -> Result<RemoteStatus, String> {
        let (config, key, events) = {
            let mut guard = self.state.lock().map_err(|_| "remote state poisoned")?;
            let key = revoke_client(&mut guard.config, fingerprint)
                .ok_or("Ese celular ya no estaba autorizado.")?;
            (guard.config.clone(), key, guard.worker_events.clone())
        };
        write_remote_config(&self.config_dir, &config)?;
        if let Some(events) = events {
            let _ = events.send(WorkerCommand::RevokeClient(key));
        }
        let status = self.status();
        self.emit_status(&status);
        Ok(status)
    }

    pub fn shutdown(&self) {
        self.stop_worker();
        if let Ok(mut guard) = self.state.lock() {
            guard.keep_awake.stop();
        }
    }

    fn emit_status(&self, status: &RemoteStatus) {
        let _ = self.app_handle.emit(REMOTE_STATUS_EVENT, status);
    }

    fn stop_worker(&self) {
        self.app_handle.state::<PtyRegistry>().set_remote_capture(false);
        if let Ok(mut guard) = self.state.lock() {
            if let Some(stop_tx) = guard.worker_shutdown.take() {
                let _ = stop_tx.send(true);
            }
            guard.worker_events = None;
            guard.connection_state = "disconnected".into();
            guard.viewers = 0;
        }
    }

    fn start_worker(&self) {
        self.stop_worker();
        let (server_url, device_token) = {
            let Ok(mut guard) = self.state.lock() else { return };
            let Some(token) = guard.config.device_token.clone() else { return };
            let keep_awake = guard.config.keep_awake;
            guard.keep_awake.set(keep_awake);
            (guard.config.server_url.clone(), token)
        };

        self.app_handle.state::<PtyRegistry>().set_remote_capture(true);
        let (stop_tx, stop_rx) = watch::channel(false);
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        if let Ok(mut guard) = self.state.lock() {
            guard.worker_shutdown = Some(stop_tx);
            guard.worker_events = Some(cmd_tx);
        }

        let state = Arc::clone(&self.state);
        let keys = Arc::clone(&self.keys);
        let app_handle = self.app_handle.clone();
        let (report_handle, report_state, fingerprint) =
            (app_handle.clone(), Arc::clone(&state), keys.fingerprint().to_owned());

        tauri::async_runtime::spawn(supervise(
            run_worker_loop(app_handle, state, keys, server_url, device_token, stop_rx, cmd_rx),
            move |message| {
                update_status(
                    &report_handle,
                    &report_state,
                    &fingerprint,
                    "disconnected",
                    Some(0),
                    Some(Some(format!(
                        "El acceso remoto se detuvo por un error interno: {message}"
                    ))),
                );
            },
        ));
    }
}

/// rustls needs a process-wide crypto provider before the first TLS
/// connection; tokio-tungstenite does not pick one.
pub fn install_tls_provider() {
    // Fails only when a provider is already installed, which is fine.
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Runs the worker in its own task so a panic surfaces as an error the user
/// sees, instead of a status stuck at "connecting".
async fn supervise<F>(worker: F, on_panic: impl FnOnce(String))
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if let Err(error) = tokio::spawn(worker).await
        && error.is_panic()
    {
        let payload = error.into_panic();
        let message = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "pánico sin mensaje".to_owned());
        on_panic(message);
    }
}

fn status_from(state: &RemoteState, fingerprint: &str) -> RemoteStatus {
    RemoteStatus {
        state: state.connection_state.clone(),
        server_url: state.config.server_url.clone(),
        has_token: state.config.device_token.as_deref().is_some_and(|t| !t.is_empty()),
        enabled: state.config.enabled,
        keep_awake: state.config.keep_awake,
        viewers: state.viewers,
        fingerprint: fingerprint.to_string(),
        last_error: state.last_error.clone(),
        pending_clients: state.pending_clients.iter().map(|key| fingerprint_of(key)).collect(),
        authorized_clients: state
            .config
            .authorized_clients
            .iter()
            .map(|key| fingerprint_of(key))
            .collect(),
    }
}

fn update_status(
    app_handle: &AppHandle,
    state: &Arc<Mutex<RemoteState>>,
    fingerprint: &str,
    conn_state: &str,
    viewers: Option<u32>,
    last_error: Option<Option<String>>,
) {
    let status = {
        let Ok(mut guard) = state.lock() else { return };
        if guard.connection_state != conn_state {
            crate::diagnostics::info("remote", &format!("estado: {conn_state}"));
        }
        guard.connection_state = conn_state.into();
        if let Some(count) = viewers {
            guard.viewers = count;
        }
        if let Some(err) = last_error {
            if let Some(message) = err.as_deref()
                && guard.last_error.as_deref() != Some(message)
            {
                crate::diagnostics::warn("remote", message);
            }
            guard.last_error = err;
        }
        status_from(&guard, fingerprint)
    };
    let _ = app_handle.emit(REMOTE_STATUS_EVENT, &status);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SessionOutcome {
    Stopped,
    Closed { code: Option<u16>, reason: Option<String>, duration: Duration },
    Error { message: String, duration: Duration },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PostSessionAction {
    Stop { error: Option<String> },
    Reconnect { next_attempt: u32, backoff_secs: u64, error: Option<String> },
}

fn format_close_error(code: u16, reason: Option<&str>) -> String {
    match reason.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => format!("El relay cerró la conexión ({code}: {text})."),
        None => format!("El relay cerró la conexión ({code})."),
    }
}

fn post_session_action(outcome: &SessionOutcome, attempt: u32) -> PostSessionAction {
    match outcome {
        SessionOutcome::Stopped => PostSessionAction::Stop { error: None },
        SessionOutcome::Closed { code: Some(CLOSE_CODE_REPLACED), .. } => PostSessionAction::Stop {
            error: Some(
                "Otra instancia de Zu Term reemplazó esta conexión en el relay. Cierra la otra instancia o vuelve a conectar."
                    .into(),
            ),
        },
        SessionOutcome::Closed { code: Some(CLOSE_CODE_REVOKED), .. } => PostSessionAction::Stop {
            error: Some(
                "Este dispositivo fue revocado en el relay. Genera un token nuevo para reconectar."
                    .into(),
            ),
        },
        SessionOutcome::Closed { code, reason, duration } => {
            let effective_attempt =
                if *duration >= STABLE_SESSION_THRESHOLD { 0 } else { attempt };
            let backoff_secs = 1u64 << effective_attempt.min(4);
            let next_attempt = effective_attempt.saturating_add(1);
            let error = match code {
                Some(1000 | 1001) | None => None,
                Some(code) => Some(format_close_error(*code, reason.as_deref())),
            };
            PostSessionAction::Reconnect { next_attempt, backoff_secs, error }
        }
        SessionOutcome::Error { message, duration } => {
            let effective_attempt =
                if *duration >= STABLE_SESSION_THRESHOLD { 0 } else { attempt };
            let backoff_secs = 1u64 << effective_attempt.min(4);
            let next_attempt = effective_attempt.saturating_add(1);
            PostSessionAction::Reconnect {
                next_attempt,
                backoff_secs,
                error: Some(format!("Conexión perdida con el relay: {message}")),
            }
        }
    }
}

async fn run_worker_loop(
    app_handle: AppHandle,
    state: Arc<Mutex<RemoteState>>,
    keys: Arc<RemoteKeyPair>,
    server_url: String,
    device_token: String,
    mut stop_rx: watch::Receiver<bool>,
    mut cmd_rx: mpsc::UnboundedReceiver<WorkerCommand>,
) {
    let ws_url = match desktop_ws_url(&server_url) {
        Ok(url) => url,
        Err(err) => {
            update_status(
                &app_handle,
                &state,
                keys.fingerprint(),
                "disconnected",
                Some(0),
                Some(Some(err)),
            );
            return;
        }
    };

    let mut attempt: u32 = 0;

    while !*stop_rx.borrow() {
        update_status(&app_handle, &state, keys.fingerprint(), "connecting", Some(0), None);

        let req_res = ws_url.as_str().into_client_request().map(|mut req| {
            let auth_header = format!("Bearer {device_token}");
            if let Ok(value) = HeaderValue::from_str(&auth_header) {
                req.headers_mut().insert("Authorization", value);
            }
            req
        });

        let req = match req_res {
            Ok(r) => r,
            Err(err) => {
                update_status(
                    &app_handle,
                    &state,
                    keys.fingerprint(),
                    "disconnected",
                    Some(0),
                    Some(Some(format!("URL WS inválida: {err}"))),
                );
                return;
            }
        };

        let connect_result = tokio::select! {
            _ = stop_rx.changed() => break,
            res = connect_async(req) => res,
        };

        let backoff_secs = match connect_result {
            Ok((ws_stream, _)) => {
                update_status(
                    &app_handle,
                    &state,
                    keys.fingerprint(),
                    "connected",
                    Some(0),
                    Some(None),
                );
                let outcome = run_connected_session(
                    &app_handle,
                    &state,
                    &keys,
                    ws_stream,
                    &mut stop_rx,
                    &mut cmd_rx,
                )
                .await;
                match post_session_action(&outcome, attempt) {
                    PostSessionAction::Stop { error } => {
                        update_status(
                            &app_handle,
                            &state,
                            keys.fingerprint(),
                            "disconnected",
                            Some(0),
                            error.map(Some),
                        );
                        return;
                    }
                    PostSessionAction::Reconnect { next_attempt, backoff_secs, error } => {
                        attempt = next_attempt;
                        update_status(
                            &app_handle,
                            &state,
                            keys.fingerprint(),
                            "disconnected",
                            Some(0),
                            error.map(Some),
                        );
                        backoff_secs
                    }
                }
            }
            Err(err) => {
                update_status(
                    &app_handle,
                    &state,
                    keys.fingerprint(),
                    "disconnected",
                    Some(0),
                    Some(Some(format!("No se pudo conectar al relay: {err}"))),
                );
                let secs = 1u64 << attempt.min(4);
                attempt = attempt.saturating_add(1);
                secs
            }
        };

        if *stop_rx.borrow() {
            break;
        }
        tokio::select! {
            _ = stop_rx.changed() => break,
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
        }
    }

    update_status(&app_handle, &state, keys.fingerprint(), "disconnected", Some(0), None);
}

enum OutboundMessage {
    Control(Message),
    Stream { client_id: String, pty_id: u32, generation: u64, msg: Message },
}

fn is_current_stream_gen(active_gen: Option<u64>, frame_gen: u64) -> bool {
    active_gen == Some(frame_gen)
}

fn stream_opening_frame(
    pty_id: u32,
    client_id: &str,
    client_nonce: &str,
    desktop_nonce: &str,
) -> Message {
    let opening = serde_json::json!({
        "type": "desktop.stream",
        "ptyId": pty_id,
        "recipientClientId": client_id,
        "clientNonce": client_nonce,
        "desktopNonce": desktop_nonce,
    });
    Message::Text(opening.to_string().into())
}

struct RemoteSubGuard {
    handle: AppHandle,
    pty_id: u32,
    sub_id: u64,
}

impl Drop for RemoteSubGuard {
    fn drop(&mut self) {
        self.handle.state::<PtyRegistry>().unsubscribe_remote(self.pty_id, self.sub_id);
    }
}

struct ActiveStream {
    generation: u64,
    client_key: String,
    input: InputStream,
    task: JoinHandle<()>,
}

/// Ensures at most one active stream per `(client_key, pty_id)` (and per
/// `(client_id, pty_id)`) and bounds the total number of concurrent streams so
/// a compromised relay cannot exhaust desktop tasks or PTY subscribers.
fn prepare_stream_slot(
    streams: &mut HashMap<(String, u32), ActiveStream>,
    client_id: &str,
    pty_id: u32,
    client_key: &str,
) -> bool {
    streams.retain(|(existing_client_id, existing_pty_id), stream| {
        let replace = *existing_pty_id == pty_id
            && (existing_client_id == client_id || stream.client_key == client_key);
        if replace {
            stream.task.abort();
        }
        !replace
    });
    streams.len() < MAX_ACTIVE_STREAMS
}

async fn run_connected_session<S>(
    app_handle: &AppHandle,
    state: &Arc<Mutex<RemoteState>>,
    keys: &Arc<RemoteKeyPair>,
    ws_stream: tokio_tungstenite::WebSocketStream<S>,
    stop_rx: &mut watch::Receiver<bool>,
    cmd_rx: &mut mpsc::UnboundedReceiver<WorkerCommand>,
) -> SessionOutcome
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let started = Instant::now();
    let (mut ws_write, mut ws_read) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::channel::<OutboundMessage>(256);

    // Send desktop.hello + current windows snapshot immediately.
    let hello = serde_json::json!({
        "type": "desktop.hello",
        "appVersion": env!("CARGO_PKG_VERSION"),
        "e2ePublicKey": keys.public_key_b64(),
    });
    let _ = out_tx.send(OutboundMessage::Control(Message::Text(hello.to_string().into()))).await;

    let initial_windows =
        state.lock().map(|g| g.windows.values().cloned().collect::<Vec<_>>()).unwrap_or_default();
    let initial_state = serde_json::json!({
        "type": "desktop.state",
        "windows": initial_windows,
    });
    let _ = out_tx
        .send(OutboundMessage::Control(Message::Text(initial_state.to_string().into())))
        .await;

    let mut streams: HashMap<(String, u32), ActiveStream> = HashMap::new();
    let mut next_stream_gen: u64 = 0;
    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    heartbeat.tick().await;

    let outcome = loop {
        tokio::select! {
            _ = stop_rx.changed() => break SessionOutcome::Stopped,
            _ = heartbeat.tick() => {
                if let Err(err) = ws_write.send(Message::Ping(Vec::new().into())).await {
                    break SessionOutcome::Error {
                        message: err.to_string(),
                        duration: started.elapsed(),
                    };
                }
            }
            Some(out) = out_rx.recv() => {
                let msg = match out {
                    OutboundMessage::Control(msg) => Some(msg),
                    OutboundMessage::Stream { client_id, pty_id, generation, msg } => {
                        let current = streams.get(&(client_id, pty_id)).map(|s| s.generation);
                        is_current_stream_gen(current, generation).then_some(msg)
                    }
                };
                if let Some(msg) = msg
                    && let Err(err) = ws_write.send(msg).await
                {
                    break SessionOutcome::Error {
                        message: err.to_string(),
                        duration: started.elapsed(),
                    };
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                let text = match cmd {
                    WorkerCommand::PushState(windows) => serde_json::json!({
                        "type": "desktop.state",
                        "windows": windows,
                    }).to_string(),
                    WorkerCommand::Attention(payload) => payload.to_string(),
                    WorkerCommand::RevokeClient(key) => {
                        streams.retain(|_, stream| {
                            let keep = stream.client_key != key;
                            if !keep {
                                stream.task.abort();
                            }
                            keep
                        });
                        continue;
                    }
                };
                if let Err(err) = ws_write.send(Message::Text(text.into())).await {
                    break SessionOutcome::Error {
                        message: err.to_string(),
                        duration: started.elapsed(),
                    };
                }
            }
            incoming = ws_read.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(frame) = serde_json::from_str::<RelayInbound>(text.as_str()) {
                            handle_relay_frame(
                                app_handle,
                                state,
                                keys,
                                &out_tx,
                                &mut streams,
                                &mut next_stream_gen,
                                frame,
                            );
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = out_tx.try_send(OutboundMessage::Control(Message::Pong(payload)));
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(frame))) => {
                        let code = frame.as_ref().map(|f| u16::from(f.code));
                        let reason = frame
                            .as_ref()
                            .map(|f| f.reason.to_string())
                            .filter(|s| !s.is_empty());
                        break SessionOutcome::Closed {
                            code,
                            reason,
                            duration: started.elapsed(),
                        };
                    }
                    None => {
                        break SessionOutcome::Closed {
                            code: None,
                            reason: None,
                            duration: started.elapsed(),
                        };
                    }
                    Some(Err(err)) => {
                        break SessionOutcome::Error {
                            message: err.to_string(),
                            duration: started.elapsed(),
                        };
                    }
                    _ => {}
                }
            }
        }
    };

    for (_, stream) in streams.drain() {
        stream.task.abort();
    }
    outcome
}

/// Output for one phone, sealed with its stream key and the next counter.
struct OutputStream {
    pty_id: u32,
    client_id: String,
    key: [u8; 32],
    next: u64,
}

impl OutputStream {
    fn frame(&mut self, snapshot: bool, bytes: &[u8]) -> Option<Message> {
        let seq = self.next;
        let ciphertext =
            seal_frame(&self.key, seq, &output_aad(self.pty_id, snapshot), bytes).ok()?;
        self.next += 1;
        let frame = serde_json::json!({
            "type": "desktop.pty_output",
            "ptyId": self.pty_id,
            "recipientClientId": self.client_id,
            "seq": seq,
            "isSnapshot": snapshot,
            "ciphertext": ciphertext,
        });
        Some(Message::Text(frame.to_string().into()))
    }
}

fn handle_relay_frame(
    app_handle: &AppHandle,
    state: &Arc<Mutex<RemoteState>>,
    keys: &Arc<RemoteKeyPair>,
    out_tx: &mpsc::Sender<OutboundMessage>,
    streams: &mut HashMap<(String, u32), ActiveStream>,
    next_stream_gen: &mut u64,
    frame: RelayInbound,
) {
    let registry = app_handle.state::<PtyRegistry>();
    match frame {
        RelayInbound::Ping { ts } => {
            let pong = match ts {
                Some(ts) => serde_json::json!({ "type": "pong", "ts": ts }),
                None => serde_json::json!({ "type": "pong" }),
            };
            let _ =
                out_tx.try_send(OutboundMessage::Control(Message::Text(pong.to_string().into())));
        }
        RelayInbound::Pong {} => {}
        RelayInbound::Viewers { count } => {
            update_status(app_handle, state, keys.fingerprint(), "connected", Some(count), None);
        }
        RelayInbound::Subscribe { client_id, pty_id, client_e2e_public_key, client_nonce } => {
            if !is_valid_p256_public_key(&client_e2e_public_key) {
                return;
            }
            // Only phones the user approved after comparing fingerprints.
            let (authorized, newly_pending) = {
                let Ok(mut guard) = state.lock() else { return };
                if guard.config.authorizes(&client_e2e_public_key) {
                    (true, false)
                } else {
                    (false, note_pending(&mut guard.pending_clients, &client_e2e_public_key))
                }
            };
            if !authorized {
                if newly_pending && let Ok(guard) = state.lock() {
                    let _ = app_handle
                        .emit(REMOTE_STATUS_EVENT, status_from(&guard, keys.fingerprint()));
                }
                return;
            }

            let mut raw_nonce = [0u8; STREAM_NONCE_BYTES];
            if getrandom::fill(&mut raw_nonce).is_err() {
                return;
            }
            let desktop_nonce = BASE64.encode(raw_nonce);
            let Ok(stream_keys) =
                keys.derive_stream_keys(&client_e2e_public_key, &client_nonce, &desktop_nonce)
            else {
                return;
            };

            if !prepare_stream_slot(streams, &client_id, pty_id, &client_e2e_public_key) {
                return;
            }

            let Ok(RemoteSubscription { mut snapshot, id: sub_id, mut rx }) =
                registry.subscribe_remote(pty_id)
            else {
                return;
            };
            *next_stream_gen = next_stream_gen.wrapping_add(1);
            let generation = *next_stream_gen;
            // The phone correlates desktopNonce with its clientNonce and derives
            // the same stream keys. Sending opening from the stream task avoids
            // try_send drops and guarantees ordering before seq 0.
            let opening = stream_opening_frame(pty_id, &client_id, &client_nonce, &desktop_nonce);
            let tx = out_tx.clone();
            let stream_client_id = client_id.clone();
            let mut output = OutputStream {
                pty_id,
                client_id: client_id.clone(),
                key: stream_keys.send,
                next: 0,
            };
            let handle = app_handle.clone();
            let task = tokio::spawn(async move {
                let mut sub_guard = RemoteSubGuard { handle: handle.clone(), pty_id, sub_id };
                if tx
                    .send(OutboundMessage::Stream {
                        client_id: stream_client_id.clone(),
                        pty_id,
                        generation,
                        msg: opening,
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                loop {
                    // The first chunk of a snapshot tells the viewer to reset.
                    for (idx, chunk) in snapshot.chunks(MAX_SNAPSHOT_CHUNK_BYTES).enumerate() {
                        if let Some(msg) = output.frame(idx == 0, chunk)
                            && tx
                                .send(OutboundMessage::Stream {
                                    client_id: stream_client_id.clone(),
                                    pty_id,
                                    generation,
                                    msg,
                                })
                                .await
                                .is_err()
                        {
                            return;
                        }
                    }
                    while let Some(chunk) = rx.recv().await {
                        if let Some(msg) = output.frame(false, &chunk)
                            && tx
                                .send(OutboundMessage::Stream {
                                    client_id: stream_client_id.clone(),
                                    pty_id,
                                    generation,
                                    msg,
                                })
                                .await
                                .is_err()
                        {
                            return;
                        }
                    }
                    // The stream ended: the viewer fell behind (start over from a
                    // fresh snapshot) or the PTY exited (nothing more to send).
                    match handle.state::<PtyRegistry>().subscribe_remote(pty_id) {
                        Ok(next) => {
                            sub_guard.sub_id = next.id;
                            (snapshot, rx) = (next.snapshot, next.rx);
                        }
                        Err(_) => return,
                    }
                }
            });
            streams.insert(
                (client_id, pty_id),
                ActiveStream {
                    generation,
                    client_key: client_e2e_public_key,
                    input: InputStream::new(pty_id, stream_keys.receive),
                    task,
                },
            );
        }
        RelayInbound::Unsubscribe { client_id, pty_id } => {
            if let Some(prev) = streams.remove(&(client_id, pty_id)) {
                prev.task.abort();
            }
        }
        RelayInbound::PtyInput { client_id, pty_id, seq, ciphertext } => {
            // Input only reaches a PTY the phone opened a stream for, from a
            // phone that is still approved, in order and once.
            let Some(stream) = streams.get_mut(&(client_id, pty_id)) else { return };
            let still_authorized = state
                .lock()
                .map(|guard| guard.config.authorizes(&stream.client_key))
                .unwrap_or(false);
            if !still_authorized {
                return;
            }
            if let Ok(bytes) = stream.input.open(seq, &ciphertext) {
                let _ = registry.write_remote(pty_id, &bytes);
            }
        }
    }
}

#[tauri::command]
pub fn remote_status(manager: State<'_, RemoteManager>) -> RemoteStatus {
    manager.status()
}

#[tauri::command]
pub fn remote_configure(
    manager: State<'_, RemoteManager>,
    server_url: String,
    device_token: Option<String>,
    enabled: bool,
    keep_awake: bool,
) -> Result<RemoteStatus, String> {
    manager.configure(server_url, device_token, enabled, keep_awake)
}

#[tauri::command]
pub fn remote_authorize_client(
    manager: State<'_, RemoteManager>,
    fingerprint: String,
    allow: bool,
) -> Result<RemoteStatus, String> {
    manager.authorize_client(&fingerprint, allow)
}

#[tauri::command]
pub fn remote_revoke_client(
    manager: State<'_, RemoteManager>,
    fingerprint: String,
) -> Result<RemoteStatus, String> {
    manager.revoke_client(&fingerprint)
}

#[tauri::command]
pub fn remote_disconnect(manager: State<'_, RemoteManager>) -> Result<RemoteStatus, String> {
    manager.disconnect()
}

#[tauri::command]
pub fn remote_set_keep_awake(
    manager: State<'_, RemoteManager>,
    keep_awake: bool,
) -> Result<RemoteStatus, String> {
    manager.set_keep_awake(keep_awake)
}

#[tauri::command]
pub fn remote_publish_window(
    window: WebviewWindow,
    manager: State<'_, RemoteManager>,
    mut summary: RemoteWindowSummary,
) {
    // Always bind windowId to the real Tauri window label.
    summary.window_id = window.label().to_string();
    manager.publish_window(summary);
}

#[tauri::command]
pub fn remote_notify_attention(
    window: WebviewWindow,
    manager: State<'_, RemoteManager>,
    workspace_name: Option<String>,
    pane_id: String,
    pane_title: String,
    kind: String,
    message: Option<String>,
) {
    manager.notify_attention(
        window.label().to_string(),
        workspace_name,
        pane_id,
        pane_title,
        kind,
        message,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_dir;
    use std::fs;

    const PHONE_PUB: &str =
        "BNZak5d8qj0bCBhS/1ennkZfFmBXcwS66tUF3TpIWJzzUBheiVNy32Ih6joTdVfkc/3bZ1XwW9UHw8Uz/OnJEoU=";

    fn fixed_desktop() -> RemoteKeyPair {
        RemoteKeyPair::from_secret(SecretKey::from_slice(&[0x11; 32]).expect("scalar"))
    }

    fn fixed_stream() -> StreamKeys {
        let nonces = (BASE64.encode([0x33; 16]), BASE64.encode([0x44; 16]));
        fixed_desktop().derive_stream_keys(PHONE_PUB, &nonces.0, &nonces.1).expect("keys")
    }

    #[test]
    fn matches_the_fixed_vector_shared_with_the_phone() {
        // Same vector as apps/web/src/core/crypto/e2e.test.ts.
        let desktop = fixed_desktop();
        assert_eq!(
            desktop.public_key_b64(),
            "BAIX5hfwtkQ5KCePlpmeaaI6TywVK99tbN9m5bgCgtTtGUp968uXcS0t2jyoWqh2Wlb0X8dYWZZS8ol8ZTBuV5Q="
        );
        assert_eq!(desktop.fingerprint(), "2BAD 0FD6 10D9 9EAE 443E 932A 2614 2BCA");
        let keys = fixed_stream();
        assert_eq!(
            seal_frame(&keys.send, 7, &output_aad(3, true), b"hola").expect("seal"),
            "fF4Oc0rvEkZigIK/U6IJaDoG+xU="
        );
        assert_eq!(
            open_frame(&keys.receive, 0, &input_aad(3), "EpAkOXUTMzL0+pcAggpfx0uFVQ==")
                .expect("phone input"),
            b"ls\r"
        );
    }

    #[test]
    fn frames_only_open_with_their_direction_counter_and_pty() {
        let keys = fixed_stream();
        let out = seal_frame(&keys.send, 0, &output_aad(3, false), b"salida").expect("seal");
        // Reflection as input, another counter, PTY or kind: all rejected.
        assert!(open_frame(&keys.receive, 0, &output_aad(3, false), &out).is_err());
        assert!(open_frame(&keys.send, 1, &output_aad(3, false), &out).is_err());
        assert!(open_frame(&keys.send, 0, &output_aad(4, false), &out).is_err());
        assert!(open_frame(&keys.send, 0, &output_aad(3, true), &out).is_err());
        assert_eq!(open_frame(&keys.send, 0, &output_aad(3, false), &out).expect("own"), b"salida");
        assert!(fixed_desktop().derive_stream_keys("AAAA", "x", "y").is_err());
    }

    #[test]
    fn the_desktop_identity_survives_restarts_in_a_private_file() {
        let dir = test_dir("remote-identity");
        let first = RemoteKeyPair::load_or_create(&dir).expect("create");
        let again = RemoteKeyPair::load_or_create(&dir).expect("load");
        assert_eq!(first.public_key_b64(), again.public_key_b64(), "the pinned key never changes");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                fs::metadata(dir.join(IDENTITY_FILE)).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn normalizes_urls_and_blocks_non_local_plaintext_http() {
        assert_eq!(
            desktop_ws_url("https://relay.example.com/").as_deref(),
            Ok("wss://relay.example.com/v1/ws/desktop")
        );
        assert_eq!(
            desktop_ws_url("wss://relay.example.com/sub/").as_deref(),
            Ok("wss://relay.example.com/sub/v1/ws/desktop")
        );
        assert_eq!(
            desktop_ws_url("http://127.0.0.1:17602").as_deref(),
            Ok("ws://127.0.0.1:17602/v1/ws/desktop")
        );
        assert_eq!(
            desktop_ws_url("http://localhost:17602").as_deref(),
            Ok("ws://localhost:17602/v1/ws/desktop")
        );
        assert_eq!(
            desktop_ws_url("http://[::1]:17602").as_deref(),
            Ok("ws://[::1]:17602/v1/ws/desktop")
        );
        for bad in [
            "http://relay.example.com",
            "ftp://relay.example.com",
            "http://localhost:80@evil.example",
            "ws://127.0.0.1:17602@evil.example",
            "http://localhost@evil.example",
            "https://user:pass@relay.example.com",
            "http://localhost.evil.example",
            "https://relay.example.com?a=1",
            "https://relay.example.com#x",
        ] {
            assert!(desktop_ws_url(bad).is_err(), "expected {bad} to be rejected");
        }
    }

    #[test]
    fn persists_remote_config_with_private_permissions() {
        let dir = test_dir("remote-config");
        let cfg = RemoteConfig {
            server_url: "https://relay.example.com".into(),
            device_token: Some("secret-token-value".into()),
            enabled: true,
            keep_awake: true,
            authorized_clients: vec![PHONE_PUB.into()],
        };
        write_remote_config(&dir, &cfg).expect("write");
        let loaded = read_remote_config(&dir);
        assert_eq!(loaded, cfg);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                fs::metadata(dir.join(REMOTE_CONFIG_FILE)).expect("meta").permissions().mode()
                    & 0o777;
            assert_eq!(mode, 0o600);
        }
        fs::remove_dir_all(dir).expect("cleanup");
    }
    #[test]
    fn the_relay_cannot_resize_a_pty() {
        // The PTY size follows the desktop window; viewers adapt to it.
        let frame = r#"{"type":"relay.pty_resize","clientId":"c","ptyId":1,"cols":40,"rows":20}"#;
        assert!(serde_json::from_str::<RelayInbound>(frame).is_err());
    }
    #[test]
    fn phone_input_is_accepted_only_once_and_in_order() {
        let keys = fixed_stream();
        let mut input = InputStream::new(3, keys.receive);
        // Sealed by the phone with its `send` key (= desktop `receive`).
        let frame = |seq: u64, text: &[u8]| {
            seal_frame(&keys.receive, seq, &input_aad(3), text).expect("seal")
        };
        let first = frame(0, b"ls\r");

        assert!(input.open(1, &frame(1, b"skip")).is_err(), "a skipped frame is refused");
        assert_eq!(input.open(0, &first).expect("first"), b"ls\r");
        assert!(input.open(0, &first).is_err(), "a replayed frame is refused");
        assert!(input.open(1, "AAAA").is_err());
        assert_eq!(input.open(1, &frame(1, b"pwd\r")).expect("next"), b"pwd\r");
    }

    #[test]
    fn unknown_phones_wait_for_approval_and_can_be_revoked() {
        let desktop = fixed_desktop();
        let phone_fp = format_fingerprint(&BASE64.decode(PHONE_PUB).unwrap());
        let mut config = RemoteConfig::default();
        let mut pending = Vec::new();

        assert!(!config.authorizes(PHONE_PUB));
        assert!(note_pending(&mut pending, PHONE_PUB));
        assert!(!note_pending(&mut pending, PHONE_PUB), "asked once");
        assert!(resolve_pending(&mut pending, &mut config, "0000 0000", true).is_err());

        resolve_pending(&mut pending, &mut config, &phone_fp, true).expect("allow");
        assert!(config.authorizes(PHONE_PUB));
        assert!(pending.is_empty());
        assert!(!config.authorizes(desktop.public_key_b64()));

        assert_eq!(revoke_client(&mut config, &phone_fp).as_deref(), Some(PHONE_PUB));
        assert!(!config.authorizes(PHONE_PUB));

        note_pending(&mut pending, PHONE_PUB);
        resolve_pending(&mut pending, &mut config, &phone_fp, false).expect("deny");
        assert!(!config.authorizes(PHONE_PUB) && pending.is_empty());

        // Invalid keys are rejected so they cannot pollute pending_clients or collide on "".
        for invalid in ["key-0", "not-base64!", "AAAA"] {
            assert!(!note_pending(&mut pending, invalid), "expected {invalid} to be rejected");
        }
        assert!(pending.is_empty());

        // Valid P-256 keys rotate FIFO at MAX_PENDING_CLIENTS so floods cannot block new phones.
        let mut last_key = String::new();
        for _ in 0..20 {
            last_key = RemoteKeyPair::generate().expect("key").public_key_b64().to_owned();
            assert!(note_pending(&mut pending, &last_key));
        }
        assert_eq!(pending.len(), MAX_PENDING_CLIENTS, "a flood of requests stays bounded");
        assert_eq!(pending.last().map(String::as_str), Some(last_key.as_str()));
    }

    #[test]
    fn stream_slots_deduplicate_per_key_and_pty_and_cap_total_streams() {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(async {
            let mut streams: HashMap<(String, u32), ActiveStream> = HashMap::new();
            let keys = fixed_stream();
            let make_stream = |client_key: &str, pty_id: u32, generation: u64| ActiveStream {
                generation,
                client_key: client_key.to_owned(),
                input: InputStream::new(pty_id, keys.receive),
                task: tokio::spawn(async {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }),
            };

            // Same authorized phone key + same ptyId with a different clientId replaces the old stream.
            assert!(prepare_stream_slot(&mut streams, "c-1", 1, PHONE_PUB));
            streams.insert(("c-1".into(), 1), make_stream(PHONE_PUB, 1, 1));
            assert!(prepare_stream_slot(&mut streams, "c-2", 1, PHONE_PUB));
            assert!(!streams.contains_key(&("c-1".into(), 1)));
            streams.insert(("c-2".into(), 1), make_stream(PHONE_PUB, 1, 2));
            assert_eq!(streams.len(), 1);

            // Fill remaining slots up to MAX_ACTIVE_STREAMS.
            for pty_id in 2..=(MAX_ACTIVE_STREAMS as u32) {
                let cid = format!("c-{pty_id}");
                assert!(prepare_stream_slot(&mut streams, &cid, pty_id, PHONE_PUB));
                streams.insert((cid, pty_id), make_stream(PHONE_PUB, pty_id, pty_id as u64));
            }
            assert_eq!(streams.len(), MAX_ACTIVE_STREAMS);

            // A new distinct (client_key, pty_id) beyond MAX_ACTIVE_STREAMS is refused.
            assert!(!prepare_stream_slot(&mut streams, "c-overflow", 999, PHONE_PUB));
            assert_eq!(streams.len(), MAX_ACTIVE_STREAMS);

            for (_, stream) in streams.drain() {
                stream.task.abort();
            }
        });
    }

    #[test]
    fn the_relay_cannot_send_plaintext_input() {
        let raw =
            r#"{"type":"relay.pty_input","clientId":"c","ptyId":1,"encoding":"raw","data":"rm\r"}"#;
        assert!(serde_json::from_str::<RelayInbound>(raw).is_err());
        let unkeyed = r#"{"type":"relay.subscribe","clientId":"c","ptyId":1}"#;
        assert!(serde_json::from_str::<RelayInbound>(unkeyed).is_err(), "a stream needs keys");
    }
    #[test]
    fn there_is_no_default_relay() {
        // A public app must not send anyone's terminals to the author's server.
        assert_eq!(RemoteConfig::default().server_url, "");
        assert!(normalize_server_url(&RemoteConfig::default().server_url).is_err());
    }
    #[test]
    fn tls_connections_have_a_crypto_provider() {
        // Without one, rustls panics on the first wss:// connect and the
        // worker dies with the status stuck at "connecting".
        install_tls_provider();
        install_tls_provider(); // idempotent
        assert!(rustls::crypto::CryptoProvider::get_default().is_some());
    }

    #[test]
    fn a_crashing_worker_is_reported_instead_of_hanging() {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let reported = std::sync::Arc::new(std::sync::Mutex::new(None));
        let sink = std::sync::Arc::clone(&reported);
        runtime.block_on(supervise(async { panic!("boom") }, move |message| {
            *sink.lock().unwrap() = Some(message);
        }));
        let message = reported.lock().unwrap().clone().expect("reported");
        assert!(message.contains("boom"), "{message}");

        let untouched = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let sink = std::sync::Arc::clone(&untouched);
        runtime.block_on(supervise(async {}, move |message| *sink.lock().unwrap() = Some(message)));
        assert!(untouched.lock().unwrap().is_none(), "a clean exit reports nothing");
    }

    #[test]
    fn stops_reconnecting_when_replaced_or_revoked_by_the_relay() {
        let replaced = post_session_action(
            &SessionOutcome::Closed {
                code: Some(CLOSE_CODE_REPLACED),
                reason: Some("Replaced by newer connection".into()),
                duration: Duration::from_millis(95),
            },
            0,
        );
        match replaced {
            PostSessionAction::Stop { error: Some(msg) } => {
                assert!(msg.contains("Otra instancia"), "{msg}");
            }
            other => panic!("expected Stop on 4001, got {other:?}"),
        }

        let revoked = post_session_action(
            &SessionOutcome::Closed {
                code: Some(CLOSE_CODE_REVOKED),
                reason: Some("Device revoked".into()),
                duration: Duration::from_secs(60),
            },
            0,
        );
        match revoked {
            PostSessionAction::Stop { error: Some(msg) } => {
                assert!(msg.contains("revocado"), "{msg}");
            }
            other => panic!("expected Stop on 4003, got {other:?}"),
        }

        assert_eq!(
            post_session_action(&SessionOutcome::Stopped, 3),
            PostSessionAction::Stop { error: None }
        );
    }

    #[test]
    fn backs_off_rapid_disconnects_and_resets_only_after_a_stable_session() {
        let first_short = post_session_action(
            &SessionOutcome::Closed {
                code: Some(1008),
                reason: Some("Invalid protocol frame".into()),
                duration: Duration::from_millis(90),
            },
            0,
        );
        assert_eq!(
            first_short,
            PostSessionAction::Reconnect {
                next_attempt: 1,
                backoff_secs: 1,
                error: Some("El relay cerró la conexión (1008: Invalid protocol frame).".into()),
            }
        );

        let second_short = post_session_action(
            &SessionOutcome::Closed {
                code: Some(1008),
                reason: Some("Invalid protocol frame".into()),
                duration: Duration::from_millis(90),
            },
            1,
        );
        assert_eq!(
            second_short,
            PostSessionAction::Reconnect {
                next_attempt: 2,
                backoff_secs: 2,
                error: Some("El relay cerró la conexión (1008: Invalid protocol frame).".into()),
            }
        );

        let after_stable = post_session_action(
            &SessionOutcome::Closed {
                code: Some(1001),
                reason: Some("Server shutting down".into()),
                duration: Duration::from_secs(30),
            },
            4,
        );
        assert_eq!(
            after_stable,
            PostSessionAction::Reconnect { next_attempt: 1, backoff_secs: 1, error: None }
        );
    }

    #[test]
    fn stream_opening_echoes_client_nonce_and_generation_filters_stale_frames() {
        let msg = stream_opening_frame(
            7,
            "mob-1",
            "MzMzMzMzMzMzMzMzMzMzMw==",
            "NDQ0NDQ0NDQ0NDQ0NDQ0NA==",
        );
        let Message::Text(raw) = msg else { panic!("expected text frame") };
        let parsed: serde_json::Value = serde_json::from_str(raw.as_str()).expect("json");
        assert_eq!(parsed["type"], "desktop.stream");
        assert_eq!(parsed["ptyId"], 7);
        assert_eq!(parsed["recipientClientId"], "mob-1");
        assert_eq!(parsed["clientNonce"], "MzMzMzMzMzMzMzMzMzMzMw==");
        assert_eq!(parsed["desktopNonce"], "NDQ0NDQ0NDQ0NDQ0NDQ0NA==");

        assert!(is_current_stream_gen(Some(2), 2));
        assert!(!is_current_stream_gen(Some(2), 1));
        assert!(!is_current_stream_gen(None, 2));
    }
}
