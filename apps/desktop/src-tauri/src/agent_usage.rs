use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::config::{AppPaths, ensure_private_dir, set_private_permissions, write_private_file};

const CACHE_TTL: Duration = Duration::from_secs(45);
const CLI_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CLI_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_USAGE_FILE_BYTES: usize = 128 * 1024;
const MAX_WINDOWS: usize = 8;

const CLAUDE_USAGE_FILE: &str = "claude-usage.json";
const CLAUDE_HOOK_SCRIPT: &str = "claude-statusline.sh";
const CLAUDE_PREV_HOOK_FILE: &str = "claude-statusline-prev.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentUsageWindow {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    pub remaining_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentUsageSnapshot {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    pub windows: Vec<AgentUsageWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeHookStatus {
    pub installed: bool,
    pub has_usage_file: bool,
}

#[derive(Default)]
pub struct AgentUsageCache {
    entries: Mutex<HashMap<String, (Instant, AgentUsageSnapshot)>>,
}

impl AgentUsageCache {
    fn get_fresh(&self, provider: &str) -> Option<AgentUsageSnapshot> {
        let guard = self.entries.lock().ok()?;
        let (ts, snapshot) = guard.get(provider)?;
        (ts.elapsed() < CACHE_TTL).then(|| snapshot.clone())
    }

    fn put(&self, provider: &str, snapshot: AgentUsageSnapshot) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.insert(provider.to_owned(), (Instant::now(), snapshot));
        }
    }

    fn invalidate(&self, provider: &str) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.remove(provider);
        }
    }
}

fn round_pct(value: f64) -> f64 {
    let clamped = if value.is_finite() { value.clamp(0.0, 100.0) } else { 0.0 };
    (clamped * 10.0).round() / 10.0
}

fn truncate_str(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn make_window(
    id: impl Into<String>,
    label: impl Into<String>,
    used_percent: f64,
    resets_at: Option<String>,
    detail: Option<String>,
) -> AgentUsageWindow {
    let used = round_pct(used_percent);
    let remaining = round_pct(100.0 - used);
    AgentUsageWindow {
        id: truncate_str(&id.into(), 64),
        label: truncate_str(&label.into(), 64),
        used_percent: used,
        remaining_percent: remaining,
        resets_at: resets_at
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && !s.starts_with("1970-01-01"))
            .map(|s| truncate_str(&s, 64)),
        detail: detail
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(|s| truncate_str(&s, 96)),
    }
}

/// Converts Unix epoch seconds to RFC 3339 UTC (`YYYY-MM-DDTHH:MM:SSZ`) using
/// Howard Hinnant's civil-from-days algorithm (zero external date crates).
pub fn format_unix_secs_utc(secs: i64) -> Option<String> {
    if secs <= 0 {
        return None;
    }
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if month <= 2 { 1 } else { 0 };
    Some(format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"))
}

fn now_iso_utc() -> String {
    let secs =
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(1);
    format_unix_secs_utc(secs).unwrap_or_else(|| "1970-01-01T00:00:01Z".into())
}

fn format_window_duration(mins: i64) -> String {
    if mins <= 0 {
        return "Cuota".into();
    }
    if mins == 300 {
        return "5h".into();
    }
    if mins == 10_080 {
        return "7d".into();
    }
    if mins == 43_200 {
        return "30d".into();
    }
    if mins < 60 {
        format!("{mins}m")
    } else if mins % 1_440 == 0 {
        format!("{}d", mins / 1_440)
    } else if mins % 60 == 0 {
        format!("{}h", mins / 60)
    } else {
        format!("{}h {}m", mins / 60, mins % 60)
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn shorten_agy_group(name: &str) -> String {
    let lower = name.to_lowercase();
    if lower.contains("gemini") {
        "Gemini".into()
    } else if lower.contains("claude") || lower.contains("gpt") {
        "Claude/GPT".into()
    } else {
        truncate_str(name.trim(), 24)
    }
}

/// Parses `agy usage --json` output.
pub fn parse_antigravity_usage(raw: &str, now_iso: &str) -> Option<AgentUsageSnapshot> {
    let root: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let groups = root.pointer("/command/data/groups")?.as_array()?;
    let mut windows = Vec::new();
    for group in groups {
        let group_name = group.get("name").and_then(|v| v.as_str()).unwrap_or("Cuota");
        let short_group = shorten_agy_group(group_name);
        let Some(buckets) = group.get("buckets").and_then(|v| v.as_array()) else { continue };
        for bucket in buckets {
            if windows.len() >= MAX_WINDOWS {
                break;
            }
            let Some(remaining_fraction) =
                bucket.get("remaining_fraction").and_then(|v| v.as_f64())
            else {
                continue;
            };
            let id = bucket.get("id").and_then(|v| v.as_str()).unwrap_or("bucket").to_owned();
            let window_tag = match bucket.get("window").and_then(|v| v.as_str()) {
                Some("5h") => "5h",
                Some("weekly") => "7d",
                Some(other) => other,
                None => "cuota",
            };
            let resets_at = bucket.get("reset_time").and_then(|v| v.as_str()).map(str::to_owned);
            let used = (1.0 - remaining_fraction.clamp(0.0, 1.0)) * 100.0;
            windows.push(make_window(
                id,
                format!("{short_group} · {window_tag}"),
                used,
                resets_at,
                None,
            ));
        }
    }
    if windows.is_empty() {
        return None;
    }
    Some(AgentUsageSnapshot {
        status: "ok".into(),
        plan: None,
        windows,
        note: None,
        updated_at: now_iso.to_owned(),
    })
}

fn parse_codex_rate_limits_object(
    rl: &serde_json::Value,
    now_iso: &str,
    note: Option<String>,
) -> Option<AgentUsageSnapshot> {
    let mut windows = Vec::new();
    let prefix = rl
        .get("limitName")
        .or_else(|| rl.get("limit_name"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());

    for (key, id_suffix) in [("primary", "primary"), ("secondary", "secondary")] {
        let Some(win) = rl.get(key).filter(|v| v.is_object()) else { continue };
        let Some(used) =
            win.get("usedPercent").or_else(|| win.get("used_percent")).and_then(|v| v.as_f64())
        else {
            continue;
        };
        let duration_mins = win
            .get("windowDurationMins")
            .or_else(|| win.get("window_minutes"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let duration_label = format_window_duration(duration_mins);
        let label = match prefix {
            Some(name) => format!("{name} · {duration_label}"),
            None => duration_label,
        };
        let resets_at = win
            .get("resetsAt")
            .or_else(|| win.get("resets_at"))
            .and_then(|v| v.as_i64())
            .and_then(format_unix_secs_utc);
        windows.push(make_window(format!("codex-{id_suffix}"), label, used, resets_at, None));
    }

    let plan = rl
        .get("planType")
        .or_else(|| rl.get("plan_type"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(capitalize);

    let credits_note = rl.get("credits").and_then(|credits| {
        if credits.get("unlimited").and_then(|v| v.as_bool()) == Some(true) {
            return Some("Créditos ilimitados".to_owned());
        }
        let has = credits
            .get("hasCredits")
            .or_else(|| credits.get("has_credits"))
            .and_then(|v| v.as_bool())
            == Some(true);
        let balance = credits.get("balance").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        if has { balance.map(|b| format!("Créditos: {b}")) } else { None }
    });

    let combined_note = match (credits_note, note) {
        (Some(c), Some(n)) => Some(truncate_str(&format!("{c} · {n}"), 200)),
        (Some(c), None) => Some(truncate_str(&c, 200)),
        (None, Some(n)) => Some(truncate_str(&n, 200)),
        (None, None) => None,
    };

    if windows.is_empty() && combined_note.is_none() {
        return None;
    }

    Some(AgentUsageSnapshot {
        status: "ok".into(),
        plan,
        windows,
        note: combined_note,
        updated_at: now_iso.to_owned(),
    })
}

/// Parses JSON-RPC response from `codex app-server` `account/rateLimits/read`.
pub fn parse_codex_rpc_usage(raw: &str, now_iso: &str) -> Option<AgentUsageSnapshot> {
    let root: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let rl = root.pointer("/result/rateLimits")?;
    parse_codex_rate_limits_object(rl, now_iso, None)
}

/// Parses the latest `token_count.rate_limits` event from a Codex session JSONL file.
pub fn parse_codex_jsonl_rate_limits(raw: &str, now_iso: &str) -> Option<AgentUsageSnapshot> {
    let mut latest = None;
    for line in raw.lines() {
        if !line.contains("token_count") {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(payload) = obj.get("payload") else { continue };
        if payload.get("type").and_then(|v| v.as_str()) != Some("token_count") {
            continue;
        }
        if let Some(rl) = payload.get("rate_limits").filter(|v| v.is_object()) {
            latest = Some(rl.clone());
        }
    }
    parse_codex_rate_limits_object(
        &latest?,
        now_iso,
        Some("Último registro local de sesión".into()),
    )
}

/// Parses `muse usage --json` output (`schemaVersion: 1`).
pub fn parse_muse_usage(raw: &str, now_iso: &str) -> Option<AgentUsageSnapshot> {
    // Muse occasionally prints an auto-update line before the JSON object.
    let trimmed = raw.trim();
    let root: serde_json::Value = serde_json::from_str(trimmed)
        .or_else(|_| {
            let start = trimmed.find('{').ok_or(())?;
            serde_json::from_str(&trimmed[start..]).map_err(|_| ())
        })
        .ok()?;
    let allowance = root.get("allowance");
    if allowance.is_none() || allowance == Some(&serde_json::Value::Null) {
        let hint = root
            .get("hint")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| truncate_str(s, 200));
        let reason = root.get("reason").and_then(|v| v.as_str()).unwrap_or("no_allowance");
        let note = hint.unwrap_or_else(|| {
            if reason == "no_allowance" {
                "Sin cuota de suscripción activa en Muse.".into()
            } else {
                truncate_str(&format!("Muse no reportó cuota ({reason})."), 200)
            }
        });
        return Some(AgentUsageSnapshot {
            status: "no_allowance".into(),
            plan: None,
            windows: Vec::new(),
            note: Some(note),
            updated_at: now_iso.to_owned(),
        });
    }

    let allowance = allowance?.as_object()?;
    let plan =
        allowance.get("tier").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(capitalize);
    let mut windows = Vec::new();
    for (field, id, label) in [("window", "muse-5h", "5h"), ("weekly", "muse-7d", "7d")] {
        let Some(bucket) = allowance.get(field).and_then(|v| v.as_object()) else { continue };
        let Some(used) = bucket
            .get("usedPercent")
            .or_else(|| bucket.get("used_percent"))
            .and_then(|v| v.as_f64())
        else {
            continue;
        };
        let resets_at = bucket
            .get("resetsAtMs")
            .or_else(|| bucket.get("resets_at_ms"))
            .and_then(|v| v.as_i64())
            .and_then(|ms| format_unix_secs_utc(ms / 1_000));
        windows.push(make_window(id, label, used, resets_at, None));
    }

    Some(AgentUsageSnapshot {
        status: "ok".into(),
        plan,
        windows,
        note: None,
        updated_at: now_iso.to_owned(),
    })
}

/// Parses the JSON payload Claude Code pipes into `statusLine`.
pub fn parse_claude_statusline_usage(raw: &str, now_iso: &str) -> Option<AgentUsageSnapshot> {
    let root: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let mut windows = Vec::new();
    let mut has_rate_limits = false;

    if let Some(rl) = root.get("rate_limits").and_then(|v| v.as_object()) {
        for (field, id, label) in
            [("five_hour", "claude-5h", "5h"), ("seven_day", "claude-7d", "7d")]
        {
            let Some(bucket) = rl.get(field).and_then(|v| v.as_object()) else { continue };
            let Some(used) = bucket.get("used_percentage").and_then(|v| v.as_f64()) else {
                continue;
            };
            has_rate_limits = true;
            let resets_at =
                bucket.get("resets_at").and_then(|v| v.as_i64()).and_then(format_unix_secs_utc);
            windows.push(make_window(id, label, used, resets_at, None));
        }
    }

    if let Some(ctx) = root.get("context_window").and_then(|v| v.as_object())
        && let Some(used) = ctx.get("used_percentage").and_then(|v| v.as_f64())
    {
        let size = ctx.get("context_window_size").and_then(|v| v.as_u64());
        let detail = size.map(|tokens| {
            if tokens >= 1_000_000 {
                format!("Ventana {:.0}M tokens", tokens as f64 / 1_000_000.0)
            } else {
                format!("Ventana {}k tokens", tokens / 1_000)
            }
        });
        windows.push(make_window("claude-context", "Contexto", used, None, detail));
    }

    let model = root
        .pointer("/model/display_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| truncate_str(s, 64));

    let cost_note = root
        .pointer("/cost/total_cost_usd")
        .and_then(|v| v.as_f64())
        .filter(|c| c.is_finite() && *c > 0.0)
        .map(|c| format!("Sesión: ${c:.2} USD"));

    let note = match (has_rate_limits, cost_note) {
        (true, cost) => cost,
        (false, Some(cost)) => {
            Some(format!("{cost} · Los límites 5h/7d aparecen tras la primera respuesta."))
        }
        (false, None) => Some("Los límites 5h/7d aparecen tras la primera respuesta.".into()),
    };

    if windows.is_empty() {
        return None;
    }

    Some(AgentUsageSnapshot {
        status: "ok".into(),
        plan: model,
        windows,
        note,
        updated_at: now_iso.to_owned(),
    })
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// GUI apps on macOS inherit a minimal `PATH`; also check standard user/Homebrew bin dirs.
fn resolve_binary(name: &str, home: &Path) -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    for dir in [
        home.join(".local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        home.join(".cargo/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ] {
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn kill_process_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as libc::pid_t;
        if pid > 0 {
            // SAFETY: child was spawned with process_group(0), so -pid targets only its group.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn run_cli_capture(binary: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut command = Command::new(binary);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);

    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(MAX_CLI_OUTPUT_BYTES as u64).read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                kill_process_group(&mut child);
                let _ = reader.join();
                return None;
            }
        }
    }

    let bytes = reader.join().ok()?;
    String::from_utf8(bytes).ok()
}

fn query_codex_app_server(binary: &Path, timeout: Duration) -> Option<String> {
    let mut command = Command::new(binary);
    command.arg("app-server").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);

    let mut child = command.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;

    let payload = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"zu-term","version":"0.1.22"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"account/rateLimits/read","params":{}}"#,
        "\n"
    );
    if stdin.write_all(payload.as_bytes()).is_err() || stdin.flush().is_err() {
        kill_process_group(&mut child);
        return None;
    }

    let (tx, rx) = std::sync::mpsc::channel::<Option<String>>();
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader};
        let reader = BufReader::new(stdout);
        for line in reader.lines().take(32).flatten() {
            if let Ok(obj) = serde_json::from_str::<serde_json::Value>(&line)
                && obj.get("id").and_then(|v| v.as_i64()) == Some(2)
            {
                let _ = tx.send(Some(line));
                return;
            }
        }
        let _ = tx.send(None);
    });

    let response = rx.recv_timeout(timeout).ok().flatten();
    drop(stdin);
    kill_process_group(&mut child);
    response
}

fn find_latest_codex_session(home: &Path) -> Option<PathBuf> {
    let sessions_root = home.join(".codex/sessions");
    let mut latest: Option<(SystemTime, PathBuf)> = None;
    let mut stack = vec![sessions_root];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl")
                && let Ok(modified) = meta.modified()
                && latest.as_ref().is_none_or(|(best, _)| modified > *best)
            {
                latest = Some((modified, path));
            }
        }
    }
    latest.map(|(_, path)| path)
}

fn read_small_file(path: &Path, limit: usize) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > limit {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn claude_settings_path(home: &Path) -> PathBuf {
    home.join(".claude").join("settings.json")
}

fn claude_hook_script_path(config_dir: &Path) -> PathBuf {
    config_dir.join(CLAUDE_HOOK_SCRIPT)
}

fn claude_usage_file_path(config_dir: &Path) -> PathBuf {
    config_dir.join(CLAUDE_USAGE_FILE)
}

fn claude_prev_hook_path(config_dir: &Path) -> PathBuf {
    config_dir.join(CLAUDE_PREV_HOOK_FILE)
}

pub fn claude_hook_status(home: &Path, config_dir: &Path) -> ClaudeHookStatus {
    let script_path = claude_hook_script_path(config_dir);
    let installed = read_small_file(&claude_settings_path(home), MAX_USAGE_FILE_BYTES)
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|val| {
            val.pointer("/statusLine/command").and_then(|v| v.as_str()).map(str::to_owned)
        })
        .is_some_and(|cmd| Path::new(&cmd) == script_path && script_path.is_file());
    let has_usage_file = claude_usage_file_path(config_dir).is_file();
    ClaudeHookStatus { installed, has_usage_file }
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn build_claude_hook_script(usage_path: &Path, previous_command: Option<&str>) -> String {
    let usage_q = shell_single_quote(&usage_path.to_string_lossy());
    let tmp_q = shell_single_quote(&format!("{}.tmp.$$", usage_path.to_string_lossy()));
    let mut script = format!(
        "#!/bin/sh\n\
         # Managed by Zu Term: captures Claude Code's official statusLine JSON.\n\
         umask 077\n\
         TMP_FILE={tmp_q}\n\
         DEST_FILE={usage_q}\n\
         cat > \"$TMP_FILE\" || exit 0\n\
         mv -f \"$TMP_FILE\" \"$DEST_FILE\" 2>/dev/null || rm -f \"$TMP_FILE\"\n"
    );
    if let Some(prev) = previous_command.map(str::trim).filter(|s| !s.is_empty()) {
        let prev_q = shell_single_quote(prev);
        script.push_str(&format!("sh -c {prev_q} < \"$DEST_FILE\"\n"));
    }
    script
}

// DEFERRED(D-6)
pub(crate) fn write_json_atomic(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err("ruta de configuración inválida".into());
    };
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let serialized = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("settings"),
        std::process::id()
    ));
    fs::write(&tmp, format!("{serialized}\n")).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Opt-in installer for Claude Code's official `statusLine` hook.
/// Preserves any existing `statusLine` command by chaining it and backing it up.
pub fn install_claude_hook(home: &Path, config_dir: &Path) -> Result<ClaudeHookStatus, String> {
    ensure_private_dir(config_dir)?;
    let settings_path = claude_settings_path(home);
    let script_path = claude_hook_script_path(config_dir);
    let usage_path = claude_usage_file_path(config_dir);
    let prev_path = claude_prev_hook_path(config_dir);

    let mut settings: serde_json::Map<String, serde_json::Value> =
        match fs::read_to_string(&settings_path) {
            Ok(raw) => serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .and_then(|v| v.as_object().cloned())
                .ok_or_else(|| "~/.claude/settings.json no es un objeto JSON válido.".to_owned())?,
            Err(err) if err.kind() == ErrorKind::NotFound => serde_json::Map::new(),
            Err(err) => return Err(err.to_string()),
        };

    let current_cmd = settings
        .get("statusLine")
        .and_then(|v| v.get("command"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let already_ours = current_cmd.as_deref().is_some_and(|cmd| Path::new(cmd) == script_path);

    let previous_command = if already_ours {
        read_small_file(&prev_path, MAX_USAGE_FILE_BYTES)
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|v| v.get("command").and_then(|c| c.as_str()).map(str::to_owned))
    } else {
        if let Some(prev_status_line) = settings.get("statusLine") {
            let serialized =
                serde_json::to_string_pretty(prev_status_line).map_err(|e| e.to_string())?;
            write_private_file(config_dir, CLAUDE_PREV_HOOK_FILE, &serialized)?;
        }
        current_cmd
    };

    let script = build_claude_hook_script(&usage_path, previous_command.as_deref());
    write_private_file(config_dir, CLAUDE_HOOK_SCRIPT, &script)?;
    set_private_permissions(&script_path, 0o700)?;

    settings.insert(
        "statusLine".into(),
        serde_json::json!({
            "type": "command",
            "command": script_path.to_string_lossy(),
        }),
    );
    write_json_atomic(&settings_path, &serde_json::Value::Object(settings))?;
    Ok(claude_hook_status(home, config_dir))
}

/// Removes Zu Term's Claude `statusLine` hook and restores any previous setting.
pub fn uninstall_claude_hook(home: &Path, config_dir: &Path) -> Result<ClaudeHookStatus, String> {
    let settings_path = claude_settings_path(home);
    let script_path = claude_hook_script_path(config_dir);
    let prev_path = claude_prev_hook_path(config_dir);

    if let Ok(raw) = fs::read_to_string(&settings_path)
        && let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(obj) = value.as_object_mut()
    {
        let points_to_us = obj
            .get("statusLine")
            .and_then(|v| v.get("command"))
            .and_then(|v| v.as_str())
            .is_some_and(|cmd| Path::new(cmd) == script_path);
        if points_to_us {
            if let Some(prev_raw) = read_small_file(&prev_path, MAX_USAGE_FILE_BYTES)
                && let Ok(prev_val) = serde_json::from_str::<serde_json::Value>(&prev_raw)
            {
                obj.insert("statusLine".into(), prev_val);
            } else {
                obj.remove("statusLine");
            }
            write_json_atomic(&settings_path, &serde_json::Value::Object(obj.clone()))?;
        }
    }

    let _ = fs::remove_file(&script_path);
    let _ = fs::remove_file(&prev_path);
    Ok(claude_hook_status(home, config_dir))
}

fn fetch_provider_uncached(provider: &str, home: &Path, config_dir: &Path) -> AgentUsageSnapshot {
    let now_iso = now_iso_utc();
    match provider {
        "antigravity" => {
            let Some(bin) = resolve_binary("agy", home) else {
                return AgentUsageSnapshot {
                    status: "unavailable".into(),
                    plan: None,
                    windows: Vec::new(),
                    note: Some("No se encontró el binario `agy` en PATH.".into()),
                    updated_at: now_iso,
                };
            };
            match run_cli_capture(&bin, &["usage", "--json"], CLI_TIMEOUT)
                .and_then(|raw| parse_antigravity_usage(&raw, &now_iso))
            {
                Some(snapshot) => snapshot,
                None => AgentUsageSnapshot {
                    status: "unavailable".into(),
                    plan: None,
                    windows: Vec::new(),
                    note: Some("No se pudo leer la cuota desde `agy usage --json`.".into()),
                    updated_at: now_iso,
                },
            }
        }
        "codex" => {
            if let Some(bin) = resolve_binary("codex", home)
                && let Some(raw) = query_codex_app_server(&bin, CLI_TIMEOUT)
                && let Some(snapshot) = parse_codex_rpc_usage(&raw, &now_iso)
            {
                return snapshot;
            }
            if let Some(path) = find_latest_codex_session(home)
                && let Ok(content) = fs::read_to_string(path)
                && let Some(snapshot) = parse_codex_jsonl_rate_limits(&content, &now_iso)
            {
                return snapshot;
            }
            AgentUsageSnapshot {
                status: "unavailable".into(),
                plan: None,
                windows: Vec::new(),
                note: Some("No se pudo consultar la cuota de Codex.".into()),
                updated_at: now_iso,
            }
        }
        "muse" => {
            let Some(bin) = resolve_binary("muse", home) else {
                return AgentUsageSnapshot {
                    status: "unavailable".into(),
                    plan: None,
                    windows: Vec::new(),
                    note: Some("No se encontró el binario `muse` en PATH.".into()),
                    updated_at: now_iso,
                };
            };
            match run_cli_capture(&bin, &["usage", "--json"], CLI_TIMEOUT)
                .and_then(|raw| parse_muse_usage(&raw, &now_iso))
            {
                Some(snapshot) => snapshot,
                None => AgentUsageSnapshot {
                    status: "unavailable".into(),
                    plan: None,
                    windows: Vec::new(),
                    note: Some("No se pudo leer la cuota desde `muse usage --json`.".into()),
                    updated_at: now_iso,
                },
            }
        }
        "claude" => {
            if let Some(raw) =
                read_small_file(&claude_usage_file_path(config_dir), MAX_USAGE_FILE_BYTES)
                && let Some(snapshot) = parse_claude_statusline_usage(&raw, &now_iso)
            {
                return snapshot;
            }
            let hook = claude_hook_status(home, config_dir);
            if hook.installed {
                AgentUsageSnapshot {
                    status: "unavailable".into(),
                    plan: None,
                    windows: Vec::new(),
                    note: Some(
                        "Hook statusLine activo. Envía un mensaje en Claude para ver tu cuota."
                            .into(),
                    ),
                    updated_at: now_iso,
                }
            } else {
                AgentUsageSnapshot {
                    status: "setup_required".into(),
                    plan: None,
                    windows: Vec::new(),
                    note: Some(
                        "Activa el hook oficial statusLine de Claude para leer tu cuota sin tocar credenciales."
                            .into(),
                    ),
                    updated_at: now_iso,
                }
            }
        }
        "kiro" => AgentUsageSnapshot {
            status: "interactive_only".into(),
            plan: None,
            windows: Vec::new(),
            note: Some("kiro-cli solo expone créditos con `/usage` dentro del chat.".into()),
            updated_at: now_iso,
        },
        _ => AgentUsageSnapshot {
            status: "unavailable".into(),
            plan: None,
            windows: Vec::new(),
            note: Some("Proveedor de agente no soportado.".into()),
            updated_at: now_iso,
        },
    }
}

#[tauri::command]
pub async fn agent_usage_fetch(
    paths: State<'_, AppPaths>,
    cache: State<'_, AgentUsageCache>,
    providers: Vec<String>,
    force: Option<bool>,
) -> Result<HashMap<String, AgentUsageSnapshot>, String> {
    let force = force.unwrap_or(false);
    let home = paths.home.clone();
    let config_dir = paths.config.clone();

    let mut results = HashMap::new();
    let mut to_fetch = Vec::new();

    for provider in providers {
        if !matches!(provider.as_str(), "antigravity" | "codex" | "muse" | "claude" | "kiro") {
            continue;
        }
        // Claude reads a tiny local file and Kiro is static, so always read fresh.
        if !force
            && !matches!(provider.as_str(), "claude" | "kiro")
            && let Some(cached) = cache.get_fresh(&provider)
        {
            results.insert(provider, cached);
            continue;
        }
        if !to_fetch.contains(&provider) {
            to_fetch.push(provider);
        }
    }

    if to_fetch.is_empty() {
        return Ok(results);
    }

    let fetched = tauri::async_runtime::spawn_blocking(move || {
        to_fetch
            .into_iter()
            .map(|provider| {
                let snapshot = fetch_provider_uncached(&provider, &home, &config_dir);
                (provider, snapshot)
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| e.to_string())?;

    for (provider, snapshot) in fetched {
        if !matches!(provider.as_str(), "claude" | "kiro") {
            cache.put(&provider, snapshot.clone());
        }
        results.insert(provider, snapshot);
    }

    Ok(results)
}

#[tauri::command]
pub fn agent_usage_claude_hook_status(paths: State<'_, AppPaths>) -> ClaudeHookStatus {
    claude_hook_status(&paths.home, &paths.config)
}

#[tauri::command]
pub fn agent_usage_install_claude_hook(
    paths: State<'_, AppPaths>,
    cache: State<'_, AgentUsageCache>,
) -> Result<ClaudeHookStatus, String> {
    let status = install_claude_hook(&paths.home, &paths.config)?;
    cache.invalidate("claude");
    Ok(status)
}

#[tauri::command]
pub fn agent_usage_uninstall_claude_hook(
    paths: State<'_, AppPaths>,
    cache: State<'_, AgentUsageCache>,
) -> Result<ClaudeHookStatus, String> {
    let status = uninstall_claude_hook(&paths.home, &paths.config)?;
    cache.invalidate("claude");
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_dir;

    #[test]
    fn formats_unix_timestamps_into_utc_iso_8601() {
        assert_eq!(format_unix_secs_utc(0), None);
        assert_eq!(format_unix_secs_utc(1_709_164_800).as_deref(), Some("2024-02-29T00:00:00Z"));
        assert_eq!(format_unix_secs_utc(1_746_540_000).as_deref(), Some("2025-05-06T14:00:00Z"));
    }

    #[test]
    fn parses_antigravity_usage_json_with_remaining_and_used_percentages() {
        let raw = r#"{
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                {"id": "gemini-5h", "window": "5h", "remaining_fraction": 0.9588, "reset_time": "2026-12-02T21:56:28Z"},
                                {"id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.94, "reset_time": "2026-12-08T07:18:48Z"}
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {"id": "3p-5h", "window": "5h", "remaining_fraction": 1.0, "reset_time": "1970-01-01T00:00:00Z"}
                            ]
                        }
                    ]
                }
            }
        }"#;
        let parsed = parse_antigravity_usage(raw, "2026-12-02T17:00:00Z").expect("parsed");
        assert_eq!(parsed.status, "ok");
        assert_eq!(parsed.windows.len(), 3);
        assert_eq!(parsed.windows[0].label, "Gemini · 5h");
        assert_eq!(parsed.windows[0].used_percent, 4.1);
        assert_eq!(parsed.windows[0].remaining_percent, 95.9);
        assert_eq!(parsed.windows[0].resets_at.as_deref(), Some("2026-12-02T21:56:28Z"));
        assert_eq!(parsed.windows[2].label, "Claude/GPT · 5h");
        assert_eq!(parsed.windows[2].used_percent, 0.0);
        assert_eq!(parsed.windows[2].resets_at, None, "epoch 0 reset_time is omitted");
    }

    #[test]
    fn parses_codex_rpc_and_jsonl_rate_limits() {
        let rpc = r#"{
            "id": 2,
            "result": {
                "rateLimits": {
                    "limitId": "codex",
                    "primary": {"usedPercent": 12.5, "windowDurationMins": 300, "resetsAt": 1746540000},
                    "secondary": {"usedPercent": 40, "windowDurationMins": 10080, "resetsAt": 1747144800},
                    "credits": {"hasCredits": true, "unlimited": false, "balance": "12.50"},
                    "planType": "plus"
                }
            }
        }"#;
        let parsed = parse_codex_rpc_usage(rpc, "2026-12-02T17:00:00Z").expect("rpc");
        assert_eq!(parsed.plan.as_deref(), Some("Plus"));
        assert_eq!(parsed.windows.len(), 2);
        assert_eq!(parsed.windows[0].label, "5h");
        assert_eq!(parsed.windows[0].used_percent, 12.5);
        assert_eq!(parsed.windows[0].remaining_percent, 87.5);
        assert_eq!(parsed.windows[1].label, "7d");
        assert_eq!(parsed.note.as_deref(), Some("Créditos: 12.50"));

        let jsonl = concat!(
            r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":null}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":1.0,"window_minutes":300,"resets_at":1746540000},"secondary":{"used_percent":9.0,"window_minutes":10080,"resets_at":1747144800},"plan_type":"plus"}}}"#
        );
        let fallback = parse_codex_jsonl_rate_limits(jsonl, "2026-12-02T17:00:00Z").expect("jsonl");
        assert_eq!(fallback.windows[0].used_percent, 1.0);
        assert_eq!(fallback.windows[1].used_percent, 9.0);
        assert!(fallback.note.as_deref().unwrap_or("").contains("local"));
    }

    #[test]
    fn parses_muse_allowance_and_no_allowance_states() {
        let no_allowance = "Muse Code updated 1.4.13 -> 1.4.14\n{\"schemaVersion\":1,\"allowance\":null,\"reason\":\"no_allowance\",\"hint\":null}\n";
        let empty = parse_muse_usage(no_allowance, "2026-12-02T17:00:00Z").expect("no_allowance");
        assert_eq!(empty.status, "no_allowance");
        assert!(empty.windows.is_empty());

        let active = r#"{
            "schemaVersion": 1,
            "allowance": {
                "tier": "power",
                "window": {"usedPercent": 22.0, "resetsAtMs": 1746540000000},
                "weekly": {"usedPercent": 55.5, "resetsAtMs": 1747144800000}
            }
        }"#;
        let ok = parse_muse_usage(active, "2026-12-02T17:00:00Z").expect("active");
        assert_eq!(ok.status, "ok");
        assert_eq!(ok.plan.as_deref(), Some("Power"));
        assert_eq!(ok.windows[0].used_percent, 22.0);
        assert_eq!(ok.windows[0].remaining_percent, 78.0);
        assert_eq!(ok.windows[1].used_percent, 55.5);
    }

    #[test]
    fn parses_claude_statusline_rate_limits_and_context_window() {
        let raw = r#"{
            "model": {"display_name": "Claude Opus"},
            "context_window": {"used_percentage": 31.4, "context_window_size": 200000},
            "cost": {"total_cost_usd": 0.42},
            "rate_limits": {
                "five_hour": {"used_percentage": 34, "resets_at": 1746540000},
                "seven_day": {"used_percentage": 12, "resets_at": 1747144800}
            }
        }"#;
        let parsed = parse_claude_statusline_usage(raw, "2026-12-02T17:00:00Z").expect("claude");
        assert_eq!(parsed.status, "ok");
        assert_eq!(parsed.plan.as_deref(), Some("Claude Opus"));
        assert_eq!(parsed.windows.len(), 3);
        assert_eq!(parsed.windows[0].label, "5h");
        assert_eq!(parsed.windows[0].used_percent, 34.0);
        assert_eq!(parsed.windows[0].remaining_percent, 66.0);
        assert_eq!(parsed.windows[2].label, "Contexto");
        assert_eq!(parsed.windows[2].detail.as_deref(), Some("Ventana 200k tokens"));
        assert_eq!(parsed.note.as_deref(), Some("Sesión: $0.42 USD"));
    }

    #[test]
    fn installs_chains_and_uninstalls_claude_statusline_hook_safely() {
        let root = test_dir("claude-hook");
        let home = root.join("home");
        let config_dir = home.join(".config/zu-term");
        let claude_dir = home.join(".claude");
        fs::create_dir_all(&claude_dir).expect("claude dir");
        fs::write(
            claude_dir.join("settings.json"),
            r#"{"theme":"dark","statusLine":{"type":"command","command":"echo custom-bar"}}"#,
        )
        .expect("write settings");

        assert!(!claude_hook_status(&home, &config_dir).installed);

        let installed = install_claude_hook(&home, &config_dir).expect("install");
        assert!(installed.installed);

        // Idempotent second install must NOT overwrite the backed-up previous hook with itself.
        let again = install_claude_hook(&home, &config_dir).expect("reinstall");
        assert!(again.installed);

        let script = fs::read_to_string(config_dir.join(CLAUDE_HOOK_SCRIPT)).expect("script");
        assert!(script.contains("echo custom-bar"), "chains previous statusLine command");

        // Running the installed script captures stdin JSON into claude-usage.json and runs chained command.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                fs::metadata(config_dir.join(CLAUDE_HOOK_SCRIPT)).unwrap().permissions().mode()
                    & 0o777;
            assert_eq!(mode, 0o700);
            let mut child = Command::new(config_dir.join(CLAUDE_HOOK_SCRIPT))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("run hook");
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(br#"{"rate_limits":{"five_hour":{"used_percentage":15,"resets_at":1746540000}}}"#)
                .expect("stdin");
            let out = child.wait_with_output().expect("output");
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "custom-bar");
            assert!(claude_hook_status(&home, &config_dir).has_usage_file);
        }

        // Uninstalling restores the user's previous statusLine and preserves all other settings.
        let removed = uninstall_claude_hook(&home, &config_dir).expect("uninstall");
        assert!(!removed.installed);
        let restored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(claude_dir.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(restored.pointer("/theme").and_then(|v| v.as_str()), Some("dark"));
        assert_eq!(
            restored.pointer("/statusLine/command").and_then(|v| v.as_str()),
            Some("echo custom-bar")
        );

        fs::remove_dir_all(root).expect("cleanup");
    }
}
