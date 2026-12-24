//! Opt-in Antigravity (`agy`) `Stop` hook: appends `1\t<pty_id>\tantigravity\n`
//! to `$ZU_TERM_TURN_SPOOL` and emits `{}` on stdout (protojson StopHookResult)
//! so `agy` stops cleanly with no warnings.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::read_json_object;
use crate::agent_usage::write_json_atomic;

const HOOK_NAME: &str = "zu-term-turn";
pub const TURN_COMMAND: &str = r#"[ -n "$ZU_TERM_PTY_ID" ] && [ -n "$ZU_TERM_TURN_SPOOL" ] && { printf '1\t%s\tantigravity\n' "$ZU_TERM_PTY_ID" >> "$ZU_TERM_TURN_SPOOL"; } 2>/dev/null; printf '{}\n'; exit 0"#;

fn hooks_path(home: &Path) -> PathBuf {
    home.join(".gemini").join("config").join("hooks.json")
}

pub fn installed(home: &Path) -> bool {
    read_json_object(&hooks_path(home), "~/.gemini/config/hooks.json").is_ok_and(|hooks| {
        let Some(entry) = hooks.get(HOOK_NAME).and_then(Value::as_object) else {
            return false;
        };
        if entry.get("enabled").and_then(Value::as_bool) == Some(false) {
            return false;
        }
        entry.get("Stop").and_then(Value::as_array).is_some_and(|list| {
            list.iter()
                .any(|hook| hook.get("command").and_then(Value::as_str) == Some(TURN_COMMAND))
        })
    })
}

pub fn install(home: &Path) -> Result<bool, String> {
    let path = hooks_path(home);
    let mut hooks = read_json_object(&path, "~/.gemini/config/hooks.json")?;
    hooks.insert(
        HOOK_NAME.to_owned(),
        json!({
            "Stop": [{ "type": "command", "command": TURN_COMMAND }]
        }),
    );
    write_json_atomic(&path, &Value::Object(hooks))?;
    Ok(installed(home))
}

pub fn uninstall(home: &Path) -> Result<bool, String> {
    let path = hooks_path(home);
    let mut hooks = read_json_object(&path, "~/.gemini/config/hooks.json")?;
    if hooks.remove(HOOK_NAME).is_some() {
        if hooks.is_empty() {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
            }
        } else {
            write_json_atomic(&path, &Value::Object(hooks))?;
        }
    }
    Ok(installed(home))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_dir;

    fn home_with(hooks: Option<Value>) -> PathBuf {
        let home = test_dir("agy-stop-hook");
        fs::create_dir_all(home.join(".gemini").join("config")).expect("dir");
        if let Some(value) = hooks {
            fs::write(hooks_path(&home), value.to_string()).expect("write");
        }
        home
    }

    fn saved(home: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(hooks_path(home)).expect("read")).expect("json")
    }

    #[test]
    fn installs_next_to_users_hooks_and_removes_only_its_own() {
        let other = json!({
            "PostToolUse": [{
                "matcher": "run_command",
                "hooks": [{ "type": "command", "command": "echo ok" }]
            }]
        });
        let home = home_with(Some(json!({ "other-hook": other.clone() })));
        assert!(!installed(&home));

        assert_eq!(install(&home), Ok(true));
        assert_eq!(install(&home), Ok(true), "installing twice stays idempotent");
        let value = saved(&home);
        assert_eq!(value["other-hook"], other);
        assert_eq!(
            value[HOOK_NAME],
            json!({
                "Stop": [{ "type": "command", "command": TURN_COMMAND }]
            })
        );

        assert_eq!(uninstall(&home), Ok(false));
        assert_eq!(saved(&home), json!({ "other-hook": other }));
    }

    #[test]
    fn removes_empty_hooks_file_on_uninstall() {
        let home = home_with(None);
        assert_eq!(install(&home), Ok(true));
        assert!(hooks_path(&home).exists());
        assert_eq!(uninstall(&home), Ok(false));
        assert!(!hooks_path(&home).exists());
    }

    #[test]
    fn treats_disabled_hook_as_not_installed_and_re_enables_on_install() {
        let home = home_with(Some(json!({
            HOOK_NAME: {
                "enabled": false,
                "Stop": [{ "type": "command", "command": TURN_COMMAND }]
            }
        })));
        assert!(!installed(&home));
        assert_eq!(install(&home), Ok(true));
        assert!(installed(&home));
        assert_eq!(
            saved(&home)[HOOK_NAME],
            json!({
                "Stop": [{ "type": "command", "command": TURN_COMMAND }]
            })
        );
    }

    #[test]
    fn refuses_malformed_hooks_json_without_overwriting() {
        let home = home_with(None);
        fs::write(hooks_path(&home), "{ roto").expect("write");
        let err = install(&home).expect_err("malformed json");
        assert!(err.contains("JSON"), "{err}");
        assert!(uninstall(&home).is_err());
        assert_eq!(fs::read_to_string(hooks_path(&home)).expect("read"), "{ roto");
    }

    #[cfg(unix)]
    #[test]
    fn writes_turn_record_to_spool_and_valid_json_without_a_controlling_tty() {
        use std::process::{Command, Stdio};

        use super::super::turn_spool::{self, TurnRecord};

        let dir = test_dir("agy-hook-spool");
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
        let out = run(Some("9"), Some(&spool));
        assert!(out.status.success());
        assert!(out.stderr.is_empty(), "stderr: {:?}", String::from_utf8_lossy(&out.stderr));
        let parsed: Value = serde_json::from_slice(&out.stdout).expect("valid json stdout");
        assert_eq!(parsed, json!({}));
        let data = fs::read(&spool).expect("spool");
        assert_eq!(
            turn_spool::parse(&data),
            vec![TurnRecord { pty_id: 9, agent: "antigravity".into() }]
        );

        let absent_spool = dir.join("absent-pty").join("turns");
        let out = run(None, Some(&absent_spool));
        assert!(out.status.success());
        let parsed: Value = serde_json::from_slice(&out.stdout).expect("valid json stdout");
        assert_eq!(parsed, json!({}));
        assert!(!absent_spool.exists());

        let missing_dir_spool = dir.join("missing-dir").join("turns");
        let out = run(Some("9"), Some(&missing_dir_spool));
        assert!(out.status.success());
        let parsed: Value = serde_json::from_slice(&out.stdout).expect("valid json stdout");
        assert_eq!(parsed, json!({}));
        assert!(out.stderr.is_empty(), "stderr: {:?}", String::from_utf8_lossy(&out.stderr));
        assert!(!missing_dir_spool.exists());

        fs::remove_dir_all(dir).ok();
    }
}
