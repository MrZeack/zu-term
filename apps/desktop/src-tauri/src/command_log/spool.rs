//! Records appended by the shell hooks (`zsh -c` / `bash -c`): fields split by
//! 0x1F, each record ended by 0x1E, so a command may span lines.

use std::fs;
use std::io::Read;
use std::path::Path;

pub const SPOOL_FILE_NAME: &str = "spool";
const VERSION: &str = "1";
const MAX_COMMAND_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRecord {
    pub pty_id: Option<u32>,
    pub pid: u32,
    pub ppid: u32,
    pub shell: String,
    pub cwd: String,
    pub command: String,
}

fn truncate_utf8(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

// DEFERRED(D-1)
/// Complete, well-formed records; a trailing partial one is ignored.
pub fn parse(data: &[u8]) -> Vec<ShellRecord> {
    let Some(last) = data.iter().rposition(|&b| b == 0x1e) else { return Vec::new() };
    data[..last]
        .split(|&b| b == 0x1e)
        .filter_map(|raw| {
            let text = String::from_utf8_lossy(raw);
            let fields: Vec<&str> = text.splitn(7, '\u{1f}').collect();
            let [version, pty, pid, ppid, shell, cwd, command] = fields.as_slice() else {
                return None;
            };
            if *version != VERSION || command.trim().is_empty() {
                return None;
            }
            Some(ShellRecord {
                pty_id: pty.parse().ok(),
                pid: pid.parse().ok()?,
                ppid: ppid.parse().ok()?,
                shell: truncate_utf8(shell, 16),
                cwd: truncate_utf8(cwd, 4096),
                command: truncate_utf8(command, MAX_COMMAND_BYTES),
            })
        })
        .collect()
}

/// Moves the spool aside, reads at most `max_bytes` and deletes it, so raw
/// commands stay on disk only until the next scan.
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

    fn record(fields: &[&str]) -> Vec<u8> {
        let mut out = fields.join("\u{1f}").into_bytes();
        out.push(0x1e);
        out
    }

    #[test]
    fn parses_records_with_multiline_commands_and_skips_bad_ones() {
        let mut data = record(&["1", "3", "100", "99", "zsh", "/p", "git status"]);
        data.extend(record(&["1", "", "101", "99", "bash", "/p", "echo a\necho b"]));
        data.extend(record(&["2", "3", "102", "99", "zsh", "/p", "future format"]));
        data.extend(record(&["1", "3", "x", "99", "zsh", "/p", "bad pid"]));
        data.extend(record(&["1", "3", "103", "99", "zsh", "/p", "   "]));
        data.extend(b"1\x1f3\x1f104\x1f99\x1fzsh\x1f/p\x1fpartial");

        let records = parse(&data);
        assert_eq!(records.len(), 2);
        assert_eq!(
            records[0],
            ShellRecord {
                pty_id: Some(3),
                pid: 100,
                ppid: 99,
                shell: "zsh".into(),
                cwd: "/p".into(),
                command: "git status".into(),
            }
        );
        assert_eq!(records[1].pty_id, None);
        assert_eq!(records[1].command, "echo a\necho b");
    }

    #[test]
    fn caps_huge_commands() {
        let long = "x".repeat(MAX_COMMAND_BYTES + 10);
        let records = parse(&record(&["1", "1", "5", "4", "zsh", "/", &long]));
        assert_eq!(records[0].command.len(), MAX_COMMAND_BYTES + '…'.len_utf8());
    }

    #[test]
    fn take_consumes_the_spool_once() {
        let dir = test_dir("spool-take");
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(SPOOL_FILE_NAME);
        assert!(take(&path, 1024).is_empty());
        fs::write(&path, b"abc").expect("write");
        assert_eq!(take(&path, 1024), b"abc");
        assert!(!path.exists());
        assert!(take(&path, 1024).is_empty());
        fs::remove_dir_all(dir).ok();
    }
}
