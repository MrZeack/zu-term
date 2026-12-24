//! Records appended by agent `Stop` hooks (which run without a controlling
//! TTY): tab-separated `1\t<pty_id>\t<agent>\n` in a private spool file.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::ensure_private_dir;

const SPOOL_DIR_NAME: &str = "telegram";
pub const SPOOL_FILE_NAME: &str = "turns";
pub const TURN_EVENT: &str = "zu-term://agent-turn";
pub const MAX_SPOOL_READ: u64 = 64 * 1024;
const VERSION: &str = "1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnRecord {
    pub pty_id: u32,
    pub agent: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnEvent {
    pub pty_id: u32,
    pub agent: String,
}

pub fn spool_path(config: &Path) -> PathBuf {
    config.join(SPOOL_DIR_NAME).join(SPOOL_FILE_NAME)
}

/// Creates the private (0700) folder the agent hooks append to.
pub fn prepare(config: &Path) -> Result<PathBuf, String> {
    ensure_private_dir(&config.join(SPOOL_DIR_NAME))?;
    Ok(spool_path(config))
}

/// Complete, well-formed records; a trailing partial line without `\n` is ignored.
pub fn parse(data: &[u8]) -> Vec<TurnRecord> {
    let Some(last) = data.iter().rposition(|&b| b == b'\n') else {
        return Vec::new();
    };
    data[..last]
        .split(|&b| b == b'\n')
        .filter_map(|raw| {
            let line = String::from_utf8_lossy(raw);
            let line = line.strip_suffix('\r').unwrap_or(&line);
            let mut parts = line.split('\t');
            let (Some(version), Some(pty), Some(agent), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return None;
            };
            if version != VERSION || !super::notice::is_known_agent(agent) {
                return None;
            }
            Some(TurnRecord { pty_id: pty.parse().ok()?, agent: agent.to_owned() })
        })
        .collect()
}

/// Moves the spool aside, reads at most `max_bytes` and deletes it.
pub fn take(path: &Path, max_bytes: u64) -> Vec<u8> {
    let mut reading = path.as_os_str().to_owned();
    reading.push(".reading");
    if fs::rename(path, &reading).is_err() {
        return Vec::new();
    }
    let mut data = Vec::new();
    if let Ok(file) = fs::File::open(&reading) {
        let _ = file.take(max_bytes).read_to_end(&mut data);
    }
    let _ = fs::remove_file(&reading);
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_dir;

    #[test]
    fn parses_all_known_agents_and_skips_malformed_or_partial_lines() {
        let input = concat!(
            "1\t1\tclaude\n",
            "1\t2\tcodex\r\n",
            "1\t3\tkiro\n",
            "1\t4\tmuse\n",
            "1\t5\tantigravity\n",
            "1\t6\tunknown\n",
            "2\t7\tclaude\n",
            "1\tabc\tclaude\n",
            "1\t8\n",
            "1\t9\tclaude\textra\n",
            "1\t10\tclaude",
        );

        let records = parse(input.as_bytes());
        assert_eq!(
            records,
            vec![
                TurnRecord { pty_id: 1, agent: "claude".into() },
                TurnRecord { pty_id: 2, agent: "codex".into() },
                TurnRecord { pty_id: 3, agent: "kiro".into() },
                TurnRecord { pty_id: 4, agent: "muse".into() },
                TurnRecord { pty_id: 5, agent: "antigravity".into() },
            ]
        );
    }

    #[test]
    fn prepare_creates_private_directory_and_returns_spool_path() {
        let config = test_dir("turn-spool-prepare");
        let path = prepare(&config).expect("prepare");
        assert_eq!(path, config.join(SPOOL_DIR_NAME).join(SPOOL_FILE_NAME));
        assert!(config.join(SPOOL_DIR_NAME).is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                fs::metadata(config.join(SPOOL_DIR_NAME)).expect("meta").permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        fs::remove_dir_all(config).ok();
    }

    #[test]
    fn take_consumes_the_spool_once_and_caps_bytes() {
        let dir = test_dir("turn-spool-take");
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(SPOOL_FILE_NAME);
        assert!(take(&path, 1024).is_empty());

        fs::write(&path, b"1\t7\tclaude\n").expect("write");
        assert_eq!(take(&path, 4), b"1\t7\t");
        assert!(!path.exists());
        let mut reading = path.as_os_str().to_owned();
        reading.push(".reading");
        assert!(!std::path::PathBuf::from(reading).exists());
        assert!(take(&path, 1024).is_empty());

        fs::remove_dir_all(dir).ok();
    }
}
