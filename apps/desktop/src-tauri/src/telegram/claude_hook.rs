//! Opt-in Claude Code `Stop` hook: when a turn ends inside a Zu Term terminal
//! it appends a record to `$ZU_TERM_TURN_SPOOL`, which the backend polls and
//! forwards to the owning window. Outside Zu Term (`ZU_TERM_PTY_ID` or
//! `ZU_TERM_TURN_SPOOL` unset) it does nothing, and it always exits 0 so it
//! can never keep Claude from stopping.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::read_json_object;
use crate::agent_usage::write_json_atomic;

/// Identifies Zu Term's hook among the user's own `Stop` hooks (plus legacy
/// `/dev/tty` hooks so reinstalling or uninstalling cleans them up).
const MARKER: &str = "ZU_TERM_TURN_SPOOL";
const LEGACY_MARKER: &str = "ZuTermTurn=";
pub const TURN_COMMAND: &str = r#"[ -n "$ZU_TERM_PTY_ID" ] && [ -n "$ZU_TERM_TURN_SPOOL" ] && { printf '1\t%s\tclaude\n' "$ZU_TERM_PTY_ID" >> "$ZU_TERM_TURN_SPOOL"; } 2>/dev/null; exit 0"#;

fn settings_path(home: &Path) -> PathBuf {
    home.join(".claude").join("settings.json")
}

fn read_settings(path: &Path) -> Result<Map<String, Value>, String> {
    read_json_object(path, "~/.claude/settings.json")
}

fn is_ours(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains(MARKER) || c.contains(LEGACY_MARKER))
}

fn stop_groups(settings: &Map<String, Value>) -> impl Iterator<Item = &Value> {
    settings
        .get("hooks")
        .and_then(|h| h.get("Stop"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn group_hooks(group: &Value) -> impl Iterator<Item = &Value> {
    group.get("hooks").and_then(Value::as_array).into_iter().flatten()
}

pub fn installed(home: &Path) -> bool {
    read_settings(&settings_path(home)).is_ok_and(|settings| {
        stop_groups(&settings)
            .flat_map(group_hooks)
            .any(|hook| hook.get("command").and_then(Value::as_str) == Some(TURN_COMMAND))
    })
}

/// Drops Zu Term's hooks and any group or section left empty by that.
fn without_ours(mut settings: Map<String, Value>) -> Map<String, Value> {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return settings;
    };
    if let Some(groups) = hooks.get_mut("Stop").and_then(Value::as_array_mut) {
        for group in groups.iter_mut() {
            if let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                list.retain(|hook| !is_ours(hook));
            }
        }
        groups.retain(|group| group_hooks(group).next().is_some() || group.get("hooks").is_none());
        if groups.is_empty() {
            hooks.remove("Stop");
        }
    }
    if hooks.is_empty() {
        settings.remove("hooks");
    }
    settings
}

pub fn install(home: &Path) -> Result<bool, String> {
    let path = settings_path(home);
    let mut settings = without_ours(read_settings(&path)?);
    let hooks = settings.entry("hooks").or_insert_with(|| json!({}));
    let Some(hooks) = hooks.as_object_mut() else {
        return Err("«hooks» en ~/.claude/settings.json no es un objeto.".into());
    };
    let stop = hooks.entry("Stop").or_insert_with(|| json!([]));
    let Some(stop) = stop.as_array_mut() else {
        return Err("«hooks.Stop» en ~/.claude/settings.json no es una lista.".into());
    };
    stop.push(json!({ "hooks": [{ "type": "command", "command": TURN_COMMAND }] }));
    write_json_atomic(&path, &Value::Object(settings))?;
    Ok(installed(home))
}

pub fn uninstall(home: &Path) -> Result<bool, String> {
    let path = settings_path(home);
    let settings = read_settings(&path)?;
    let cleaned = without_ours(settings.clone());
    if cleaned != settings {
        write_json_atomic(&path, &Value::Object(cleaned))?;
    }
    Ok(installed(home))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::config::test_dir;

    fn home_with(settings: Option<Value>) -> PathBuf {
        let home = test_dir("claude-stop-hook");
        fs::create_dir_all(home.join(".claude")).expect("dir");
        if let Some(value) = settings {
            fs::write(settings_path(&home), value.to_string()).expect("write");
        }
        home
    }

    fn saved(home: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(settings_path(home)).expect("read")).expect("json")
    }

    #[test]
    fn installs_next_to_the_users_hooks_and_removes_only_its_own() {
        let user_hook = json!({ "hooks": [{ "type": "command", "command": "say listo" }] });
        let home = home_with(Some(json!({
            "model": "opus",
            "statusLine": { "type": "command", "command": "/x/statusline.sh" },
            "hooks": { "Stop": [user_hook.clone()], "PreToolUse": [] }
        })));
        assert!(!installed(&home));

        assert_eq!(install(&home), Ok(true));
        assert_eq!(install(&home), Ok(true), "installing twice keeps one copy");
        let value = saved(&home);
        assert_eq!(value["model"], "opus");
        assert_eq!(value["statusLine"]["command"], "/x/statusline.sh");
        let stop = value["hooks"]["Stop"].as_array().expect("stop");
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0], user_hook);
        assert_eq!(stop[1]["hooks"][0]["command"], TURN_COMMAND);

        assert_eq!(uninstall(&home), Ok(false));
        let value = saved(&home);
        assert_eq!(value["hooks"]["Stop"], json!([user_hook]));
        assert_eq!(value["hooks"]["PreToolUse"], json!([]));
    }

    #[test]
    fn leaves_no_empty_sections_behind() {
        let home = home_with(None);
        assert_eq!(install(&home), Ok(true));
        assert_eq!(uninstall(&home), Ok(false));
        assert_eq!(saved(&home), json!({}));
    }

    #[test]
    fn replaces_legacy_tty_hook_without_duplicating() {
        let user_hook = json!({ "hooks": [{ "type": "command", "command": "say listo" }] });
        let legacy_hook = json!({
            "hooks": [{
                "type": "command",
                "command": r#"[ -n "$ZU_TERM_PTY_ID" ] && printf '\033]1337;ZuTermTurn=claude\007' 2>/dev/null >/dev/tty; exit 0"#
            }]
        });
        let home = home_with(Some(json!({
            "hooks": { "Stop": [user_hook.clone(), legacy_hook] }
        })));
        assert!(!installed(&home), "legacy /dev/tty hook must not count as active");

        assert_eq!(install(&home), Ok(true));
        let value = saved(&home);
        let stop = value["hooks"]["Stop"].as_array().expect("stop");
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0], user_hook);
        assert_eq!(stop[1]["hooks"][0]["command"], TURN_COMMAND);

        assert_eq!(uninstall(&home), Ok(false));
        assert_eq!(saved(&home)["hooks"]["Stop"], json!([user_hook]));
    }

    #[test]
    fn refuses_settings_it_cannot_understand() {
        let home = home_with(None);
        fs::write(settings_path(&home), "{ roto").expect("write");
        assert!(install(&home).is_err());
        assert_eq!(fs::read_to_string(settings_path(&home)).expect("read"), "{ roto");

        let home = home_with(Some(json!({ "hooks": { "Stop": "x" } })));
        assert!(install(&home).is_err());
    }

    /// Runs the hook detached (stdin `/dev/null`, no controlling TTY) to check
    /// that it writes only inside Zu Term and never fails or prints to stderr.
    #[cfg(unix)]
    #[test]
    fn writes_turn_record_to_spool_without_a_controlling_tty() {
        use std::process::{Command, Stdio};

        use super::super::turn_spool::{self, TurnRecord};

        let dir = test_dir("claude-hook-spool");
        let run = |pty_id: Option<&str>, spool: Option<&Path>| {
            let mut command = Command::new("/bin/sh");
            command
                .args(["-c", TURN_COMMAND])
                .stdin(Stdio::null())
                .env_remove("ZU_TERM_PTY_ID")
                .env_remove("ZU_TERM_TURN_SPOOL");
            if let Some(id) = pty_id {
                command.env("ZU_TERM_PTY_ID", id);
            }
            if let Some(path) = spool {
                command.env("ZU_TERM_TURN_SPOOL", path);
            }
            command.output().expect("sh")
        };

        let spool = turn_spool::prepare(&dir).expect("prepare");
        let out = run(Some("7"), Some(&spool));
        assert!(out.status.success());
        assert!(out.stderr.is_empty(), "stderr: {:?}", String::from_utf8_lossy(&out.stderr));
        let data = fs::read(&spool).expect("spool");
        assert_eq!(
            turn_spool::parse(&data),
            vec![TurnRecord { pty_id: 7, agent: "claude".into() }]
        );

        let absent_spool = dir.join("absent-pty").join("turns");
        let out = run(None, Some(&absent_spool));
        assert!(out.status.success());
        assert!(!absent_spool.exists());

        let out = run(Some("7"), None);
        assert!(out.status.success());

        let missing_dir_spool = dir.join("missing-dir").join("turns");
        let out = run(Some("7"), Some(&missing_dir_spool));
        assert!(out.status.success());
        assert!(out.stderr.is_empty(), "stderr: {:?}", String::from_utf8_lossy(&out.stderr));
        assert!(!missing_dir_spool.exists());

        fs::remove_dir_all(dir).ok();
    }
}
