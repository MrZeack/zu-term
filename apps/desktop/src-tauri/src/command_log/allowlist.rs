// Commands the user chose to accept. An entry accepts one rule (or the
// model's verdict on one exact command), optionally only for an agent, a
// folder and its subfolders, or an exact command; any other rule the same
// command breaks still counts.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::rules::{BLOCKED_RULE, Finding};
use crate::config::write_private_file;

pub const FILE_NAME: &str = "command-allowlist.json";
pub const MAX_ENTRIES: usize = 500;
pub const MODEL_RULE: &str = "model";
const MAX_COMMAND_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AllowEntry {
    pub id: u64,
    pub rule: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The finding's reason when it was allowed, for the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub created: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AllowInput {
    pub rule: String,
    pub agent: Option<String>,
    pub cwd: Option<String>,
    pub command: Option<String>,
    pub reason: Option<String>,
}

fn clean(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

pub fn validate(input: AllowInput) -> Result<AllowInput, String> {
    let rule = input.rule.trim().to_string();
    let rule_ok = (1..=40).contains(&rule.len())
        && rule.starts_with(|c: char| c.is_ascii_lowercase())
        && rule.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !rule_ok {
        return Err("regla inválida".into());
    }
    if rule == BLOCKED_RULE {
        return Err("el modo interactivo del llavero está bloqueado y no se puede permitir".into());
    }
    let agent = clean(input.agent);
    if let Some(agent) = &agent
        && !((1..=64).contains(&agent.len())
            && agent.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)))
    {
        return Err("agente inválido".into());
    }
    let cwd = clean(input.cwd).map(|cwd| cwd.trim_end_matches('/').to_string());
    if let Some(cwd) = &cwd
        && (!cwd.starts_with('/') || cwd.len() > 4096 || cwd.chars().any(char::is_control))
    {
        return Err("la carpeta debe ser una ruta absoluta".into());
    }
    if cwd.as_deref() == Some("") {
        return Err("no se puede permitir en todo el disco (/)".into());
    }
    let command = clean(input.command);
    if command.as_ref().is_some_and(|c| c.len() > MAX_COMMAND_BYTES) {
        return Err("comando demasiado largo".into());
    }
    if rule == MODEL_RULE && command.is_none() {
        return Err("el veredicto del modelo solo se permite para un comando exacto".into());
    }
    let reason = clean(input.reason).map(|r| r.chars().take(200).collect());
    Ok(AllowInput { rule, agent, cwd, command, reason })
}

impl AllowEntry {
    pub fn matches(
        &self,
        rule: &str,
        agent: Option<&str>,
        cwd: Option<&str>,
        command: &str,
    ) -> bool {
        let in_folder = |dir: &str| {
            cwd.is_some_and(|cwd| {
                cwd == dir || cwd.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
            })
        };
        self.rule == rule
            && self.agent.as_deref().is_none_or(|a| agent == Some(a))
            && self.cwd.as_deref().is_none_or(in_folder)
            && self.command.as_deref().is_none_or(|c| c == command.trim())
    }

    fn same_scope(&self, input: &AllowInput) -> bool {
        self.rule == input.rule
            && self.agent == input.agent
            && self.cwd == input.cwd
            && self.command == input.command
    }
}

/// Findings left after the allowlist, and whether any was removed.
pub fn filter(
    findings: Vec<Finding>,
    entries: &[AllowEntry],
    agent: Option<&str>,
    cwd: Option<&str>,
    command: &str,
) -> (Vec<Finding>, bool) {
    let total = findings.len();
    let kept: Vec<Finding> = findings
        .into_iter()
        .filter(|f| !entries.iter().any(|e| e.matches(f.rule, agent, cwd, command)))
        .collect();
    let removed = kept.len() < total;
    (kept, removed)
}

pub struct Allowlist {
    path: PathBuf,
    entries: Mutex<Vec<AllowEntry>>,
}

impl Allowlist {
    /// Loads the saved list; an unreadable file starts empty and is reported.
    pub fn load(config_dir: &Path) -> (Self, Option<String>) {
        let path = config_dir.join(FILE_NAME);
        let (entries, error) = match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<Vec<AllowEntry>>(&raw) {
                Ok(entries) => (entries, None),
                Err(error) => (Vec::new(), Some(format!("{FILE_NAME} inválido: {error}"))),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None),
            Err(error) => (Vec::new(), Some(format!("{FILE_NAME}: {error}"))),
        };
        (Self { path, entries: Mutex::new(entries) }, error)
    }

    pub fn entries(&self) -> Vec<AllowEntry> {
        self.entries.lock().map(|e| e.clone()).unwrap_or_default()
    }

    fn save(&self, entries: &[AllowEntry]) -> Result<(), String> {
        let data = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
        let dir = self.path.parent().ok_or("ruta sin carpeta")?;
        write_private_file(dir, FILE_NAME, &data)
    }

    pub fn add(&self, input: AllowInput, created: String) -> Result<AllowEntry, String> {
        let input = validate(input)?;
        let mut entries = self.entries.lock().map_err(|_| "lista bloqueada")?;
        if let Some(existing) = entries.iter().find(|e| e.same_scope(&input)) {
            return Ok(existing.clone());
        }
        if entries.len() >= MAX_ENTRIES {
            return Err(format!("la lista ya tiene {MAX_ENTRIES} entradas"));
        }
        let entry = AllowEntry {
            id: entries.iter().map(|e| e.id).max().unwrap_or(0) + 1,
            rule: input.rule,
            agent: input.agent,
            cwd: input.cwd,
            command: input.command,
            reason: input.reason,
            created,
        };
        let mut next = entries.clone();
        next.push(entry.clone());
        self.save(&next)?;
        *entries = next;
        Ok(entry)
    }

    pub fn remove(&self, id: u64) -> Result<(), String> {
        let mut entries = self.entries.lock().map_err(|_| "lista bloqueada")?;
        let next: Vec<AllowEntry> = entries.iter().filter(|e| e.id != id).cloned().collect();
        if next.len() == entries.len() {
            return Err("esa entrada ya no existe".into());
        }
        self.save(&next)?;
        *entries = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::command_log::rules::Severity;

    fn input(rule: &str) -> AllowInput {
        AllowInput { rule: rule.into(), agent: None, cwd: None, command: None, reason: None }
    }

    fn entry(rule: &str) -> AllowEntry {
        AllowEntry {
            id: 1,
            rule: rule.into(),
            agent: None,
            cwd: None,
            command: None,
            reason: None,
            created: "t".into(),
        }
    }

    fn finding(rule: &'static str, severity: Severity) -> Finding {
        Finding { severity, rule, reason: rule.into() }
    }

    #[test]
    fn validates_and_trims_the_scope() {
        let ok = validate(AllowInput {
            agent: Some(" claude ".into()),
            cwd: Some("/Users/ana/proj/".into()),
            command: Some("  ".into()),
            reason: Some("push forzado".into()),
            ..input("git-force-push")
        })
        .expect("valid");
        assert_eq!(ok.agent.as_deref(), Some("claude"));
        assert_eq!(ok.cwd.as_deref(), Some("/Users/ana/proj"), "trailing slash removed");
        assert_eq!(ok.command, None, "blank means any command");
        assert!(validate(input("model")).is_err(), "the model only per exact command");
        assert!(validate(input(BLOCKED_RULE)).is_err(), "blocked, never allowed");
        assert!(validate(AllowInput { command: Some("ls x".into()), ..input("model") }).is_ok());
        for bad in [
            input("Git Push"),
            input(""),
            AllowInput { agent: Some("a b".into()), ..input("env-file") },
            AllowInput { cwd: Some("relative/dir".into()), ..input("env-file") },
            AllowInput { cwd: Some("/".into()), ..input("env-file") },
            AllowInput { command: Some("x".repeat(MAX_COMMAND_BYTES + 1)), ..input("env-file") },
        ] {
            assert!(validate(bad.clone()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn matches_only_inside_its_scope() {
        let scoped = AllowEntry {
            agent: Some("claude".into()),
            cwd: Some("/Users/ana/proj".into()),
            ..entry("git-force-push")
        };
        let m = |agent, cwd, command| scoped.matches("git-force-push", agent, cwd, command);
        assert!(m(Some("claude"), Some("/Users/ana/proj"), "git push -f"));
        assert!(m(Some("claude"), Some("/Users/ana/proj/sub"), "git push -f"));
        assert!(
            !m(Some("claude"), Some("/Users/ana/project"), "git push -f"),
            "segment, not prefix"
        );
        assert!(!m(Some("codex"), Some("/Users/ana/proj"), "git push -f"));
        assert!(!m(None, Some("/Users/ana/proj"), "git push -f"));
        assert!(!m(Some("claude"), None, "git push -f"));
        assert!(!scoped.matches("rm-root", Some("claude"), Some("/Users/ana/proj"), "x"));
        let exact = AllowEntry { command: Some("cat .env".into()), ..entry("env-file") };
        assert!(exact.matches("env-file", None, None, "cat .env"));
        assert!(!exact.matches("env-file", None, None, "cat .env.local"));
    }

    #[test]
    fn removes_only_allowed_rules_and_keeps_the_rest() {
        let entries = [entry("git-force-push")];
        let findings =
            vec![finding("git-force-push", Severity::High), finding("rm-root", Severity::Critical)];
        let (kept, removed) = filter(findings, &entries, None, None, "git push -f && rm -rf ~");
        assert!(removed);
        assert_eq!(kept.iter().map(|f| f.rule).collect::<Vec<_>>(), vec!["rm-root"]);
        let (kept, removed) =
            filter(vec![finding("env-file", Severity::Warn)], &entries, None, None, "cat .env");
        assert!(!removed);
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn saves_privately_dedupes_caps_and_removes() {
        let dir = crate::config::test_dir("allowlist");
        fs::create_dir_all(&dir).expect("dir");
        let (list, error) = Allowlist::load(&dir);
        assert!(error.is_none() && list.entries().is_empty());
        let first = list
            .add(AllowInput { agent: Some("claude".into()), ..input("env-file") }, "t1".into())
            .expect("add");
        let again = list
            .add(AllowInput { agent: Some("claude".into()), ..input("env-file") }, "t2".into())
            .expect("dedupe");
        assert_eq!(first.id, again.id, "same scope is not stored twice");
        let second = list.add(input("git-force-push"), "t3".into()).expect("add");
        assert_ne!(first.id, second.id);
        let path = dir.join(FILE_NAME);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let (reloaded, _) = Allowlist::load(&dir);
        assert_eq!(reloaded.entries(), list.entries());
        list.remove(first.id).expect("remove");
        assert_eq!(list.entries().len(), 1);
        assert!(list.remove(999).is_err());
        let (reloaded, _) = Allowlist::load(&dir);
        assert_eq!(reloaded.entries().len(), 1);
        for n in 0..MAX_ENTRIES {
            let _ = list.add(
                AllowInput { command: Some(format!("c{n}")), ..input("env-file") },
                "t".into(),
            );
        }
        assert_eq!(list.entries().len(), MAX_ENTRIES);
        assert!(
            list.add(
                AllowInput { command: Some("one more".into()), ..input("env-file") },
                "t".into()
            )
            .is_err()
        );
        fs::write(&path, "{broken").expect("write");
        let (broken, error) = Allowlist::load(&dir);
        assert!(broken.entries().is_empty());
        assert!(error.expect("reported").contains(FILE_NAME));
        fs::remove_dir_all(dir).ok();
    }
}
