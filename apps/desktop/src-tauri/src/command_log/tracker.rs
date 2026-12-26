//! Joins exact commands from the shell hooks with processes found by scanning
//! each terminal's tree, without duplicates, and names the agent behind each.

use std::collections::HashMap;
use std::collections::hash_map::Entry as MapEntry;

use super::procs::ProcBasic;
use super::rules;
use super::spool::ShellRecord;

/// A scanned process is held one scan in case a hook record covers it.
const HOOKED_TTL_TICKS: u64 = 40;
const INTERPRETERS: &[&str] = &["node", "bun", "deno", "python", "python3", "ruby", "perl"];

pub trait ProcSource {
    fn children(&self, pid: u32) -> Vec<u32>;
    fn basic(&self, pid: u32) -> Option<ProcBasic>;
    fn argv(&self, pid: u32) -> Option<Vec<String>>;
    fn cwd(&self, pid: u32) -> Option<String>;
}

#[derive(Debug, Clone, Copy)]
pub struct Root {
    pub pty_id: u32,
    pub shell_pid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Exact text from the `zsh -c`/`bash -c` hook.
    Shell,
    /// Found by scanning; may miss short-lived commands.
    Process,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub source: Source,
    pub pty_id: Option<u32>,
    pub pid: u32,
    pub ppid: u32,
    pub agent: Option<String>,
    pub cwd: Option<String>,
    pub command: String,
    /// Started directly by the agent process, not by a shell or tool it ran.
    pub by_agent: bool,
    /// A forbidden process Zu Term terminates (`rules::forbidden_argv`).
    pub blocked: bool,
}

/// Joins argv as a shell would need to read it back: arguments with spaces
/// or special characters are single-quoted.
pub fn shell_join(argv: &[String]) -> String {
    let quote = |arg: &String| {
        let plain = !arg.is_empty()
            && arg.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:,@+%".contains(c));
        if plain { arg.clone() } else { format!("'{}'", arg.replace('\'', "'\\''")) }
    };
    argv.iter().map(quote).collect::<Vec<_>>().join(" ")
}

struct Candidate {
    entry: Entry,
    lineage: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Node {
    ppid: u32,
    start: u64,
}

#[derive(Default)]
pub struct Tracker {
    tick: u64,
    argv: HashMap<(u32, u64), Vec<String>>,
    hooked: HashMap<u32, u64>,
    pending: Vec<Candidate>,
    /// Forbidden processes seen this tick, by pid and start time.
    blocked: Vec<(u32, u64)>,
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `claude`, `codex`… or the script an interpreter runs (`node cli.js` → `cli`).
pub fn agent_label(argv: &[String]) -> Option<String> {
    let first = basename(argv.first()?);
    let name = if INTERPRETERS.contains(&first) {
        let mut args = argv.iter().skip(1);
        let mut script = None;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "-e" | "-c" | "-p" | "--eval" | "--print" => break,
                "-m" => {
                    script = args.next().map(String::as_str);
                    break;
                }
                flag if flag.starts_with('-') => {}
                path => {
                    script = Some(basename(path));
                    break;
                }
            }
        }
        script.unwrap_or(first)
    } else {
        first
    };
    let name =
        [".js", ".mjs", ".cjs", ".py"].iter().fold(name, |n, ext| n.strip_suffix(ext).unwrap_or(n));
    (!name.is_empty()).then(|| name.to_owned())
}

impl Tracker {
    /// Chain from `pid` up to (excluding) the terminal's shell, or None if
    /// the process left the terminal's tree.
    fn lineage(tree: &HashMap<u32, Node>, shell: u32, pid: u32) -> Option<Vec<u32>> {
        let mut chain = vec![pid];
        let mut current = pid;
        while let Some(node) = tree.get(&current) {
            if node.ppid == shell {
                return Some(chain);
            }
            current = node.ppid;
            chain.push(current);
            if chain.len() > 64 {
                break;
            }
        }
        None
    }

    fn label_from(&self, tree: &HashMap<u32, Node>, top: u32) -> Option<String> {
        let node = tree.get(&top)?;
        agent_label(self.argv.get(&(top, node.start))?)
    }

    fn covered(&self, lineage: &[u32]) -> bool {
        lineage.iter().any(|pid| self.hooked.contains_key(pid))
    }

    /// Forbidden processes still running as the same program; the caller
    /// terminates them.
    pub fn take_blocked(&mut self, source: &impl ProcSource) -> Vec<u32> {
        std::mem::take(&mut self.blocked)
            .into_iter()
            .filter(|(pid, start)| {
                source.basic(*pid).is_some_and(|basic| basic.start == *start)
                    && source.argv(*pid).is_some_and(|argv| rules::forbidden_argv(&argv).is_some())
            })
            .map(|(pid, _)| pid)
            .collect()
    }

    pub fn tick(
        &mut self,
        roots: &[Root],
        records: Vec<ShellRecord>,
        source: &impl ProcSource,
    ) -> Vec<Entry> {
        self.tick += 1;
        for record in &records {
            self.hooked.insert(record.pid, self.tick);
        }

        let mut tree: HashMap<u32, Node> = HashMap::new();
        let mut owner: HashMap<u32, Root> = HashMap::new();
        let mut fresh: Vec<u32> = Vec::new();
        for root in roots {
            let mut stack = vec![root.shell_pid];
            while let Some(pid) = stack.pop() {
                for child in source.children(pid) {
                    if tree.contains_key(&child) || tree.len() > 20_000 {
                        continue;
                    }
                    let Some(basic) = source.basic(child) else { continue };
                    tree.insert(child, Node { ppid: basic.ppid, start: basic.start });
                    owner.insert(child, *root);
                    stack.push(child);
                    // DEFERRED(D-1)
                    let key = (child, basic.start);
                    if let MapEntry::Vacant(slot) = self.argv.entry(key)
                        && let Some(argv) = source.argv(child).filter(|argv| !argv.is_empty())
                    {
                        slot.insert(argv);
                        fresh.push(child);
                    }
                }
            }
        }

        let shell_of = |pty: Option<u32>| {
            roots.iter().find(|root| Some(root.pty_id) == pty).map(|r| r.shell_pid)
        };
        let mut entries: Vec<Entry> = records
            .into_iter()
            .map(|record| {
                let agent = shell_of(record.pty_id)
                    .and_then(|shell| Self::lineage(&tree, shell, record.ppid))
                    .and_then(|chain| chain.last().copied())
                    .and_then(|top| self.label_from(&tree, top));
                Entry {
                    source: Source::Shell,
                    pty_id: record.pty_id,
                    pid: record.pid,
                    ppid: record.ppid,
                    agent,
                    cwd: Some(record.cwd),
                    command: record.command,
                    by_agent: false,
                    blocked: false,
                }
            })
            .collect();

        for candidate in std::mem::take(&mut self.pending) {
            if !self.covered(&candidate.lineage) {
                entries.push(candidate.entry);
            }
        }

        for pid in fresh {
            let (Some(root), Some(node)) = (owner.get(&pid), tree.get(&pid)) else { continue };
            let Some(lineage) = Self::lineage(&tree, root.shell_pid, pid) else { continue };
            let argv = self.argv.get(&(pid, node.start));
            // Blocked even when a shell hook already logged the command.
            let blocked = argv.is_some_and(|argv| rules::forbidden_argv(argv).is_some());
            if blocked {
                self.blocked.push((pid, node.start));
            }
            if self.covered(&lineage) {
                continue;
            }
            let top = *lineage.last().unwrap_or(&pid);
            let agent = if top == pid { None } else { self.label_from(&tree, top) };
            let by_agent = agent.is_some() && self.label_from(&tree, node.ppid) == agent;
            let command = argv.map(|argv| shell_join(argv)).unwrap_or_default();
            self.pending.push(Candidate {
                entry: Entry {
                    source: Source::Process,
                    pty_id: Some(root.pty_id),
                    pid,
                    ppid: node.ppid,
                    agent,
                    cwd: source.cwd(pid),
                    command,
                    by_agent,
                    blocked,
                },
                lineage,
            });
        }

        self.argv.retain(|(pid, start), _| tree.get(pid).is_some_and(|node| node.start == *start));
        let now = self.tick;
        self.hooked.retain(|_, seen| now - *seen < HOOKED_TTL_TICKS);
        entries
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct Fake {
        procs: RefCell<HashMap<u32, (u32, Vec<String>)>>,
    }

    impl Fake {
        fn add(&self, pid: u32, ppid: u32, argv: &str) {
            self.procs
                .borrow_mut()
                .insert(pid, (ppid, argv.split(' ').map(str::to_owned).collect()));
        }
        fn add_argv(&self, pid: u32, ppid: u32, argv: &[&str]) {
            self.procs
                .borrow_mut()
                .insert(pid, (ppid, argv.iter().map(|a| (*a).to_owned()).collect()));
        }
        fn exit(&self, pid: u32) {
            self.procs.borrow_mut().remove(&pid);
        }
    }

    impl ProcSource for Fake {
        fn children(&self, pid: u32) -> Vec<u32> {
            let mut out: Vec<u32> = self
                .procs
                .borrow()
                .iter()
                .filter(|(_, (ppid, _))| *ppid == pid)
                .map(|(p, _)| *p)
                .collect();
            out.sort();
            out
        }
        fn basic(&self, pid: u32) -> Option<ProcBasic> {
            self.procs
                .borrow()
                .get(&pid)
                .map(|(ppid, _)| ProcBasic { ppid: *ppid, start: u64::from(pid) * 10 })
        }
        fn argv(&self, pid: u32) -> Option<Vec<String>> {
            self.procs.borrow().get(&pid).map(|(_, argv)| argv.clone())
        }
        fn cwd(&self, _pid: u32) -> Option<String> {
            Some("/proj".into())
        }
    }

    const ROOTS: &[Root] = &[Root { pty_id: 1, shell_pid: 10 }];

    fn hook(pid: u32, ppid: u32, command: &str) -> ShellRecord {
        ShellRecord {
            pty_id: Some(1),
            pid,
            ppid,
            shell: "zsh".into(),
            cwd: "/proj".into(),
            command: command.into(),
        }
    }

    #[test]
    fn quotes_arguments_that_a_shell_would_split() {
        let join =
            |args: &[&str]| shell_join(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>());
        assert_eq!(join(&["git", "status", "--short"]), "git status --short");
        assert_eq!(
            join(&["cp", "a=b", "--k=v", "/p/q.txt", "u@h:1,2+3%"]),
            "cp a=b --k=v /p/q.txt u@h:1,2+3%"
        );
        assert_eq!(
            join(&["security", "-s", "Claude Code-credentials"]),
            "security -s 'Claude Code-credentials'"
        );
        assert_eq!(join(&["echo", "it's"]), "echo 'it'\\''s'");
        assert_eq!(join(&["sh", "-c", "a | b; c"]), "sh -c 'a | b; c'");
        assert_eq!(join(&["x", ""]), "x ''");
    }

    #[test]
    fn reports_forbidden_processes_to_block_while_they_are_the_same() {
        let fake = Fake::default();
        fake.add(20, 10, "/usr/local/bin/agy");
        fake.add(30, 20, "/usr/bin/security -i");
        fake.add(31, 20, "security list-keychains");
        let mut tracker = Tracker::default();
        tracker.tick(ROOTS, vec![], &fake);
        assert_eq!(tracker.take_blocked(&fake), vec![30]);
        assert!(tracker.take_blocked(&fake).is_empty(), "drained");
        let entries = tracker.tick(ROOTS, vec![], &fake);
        let blocked: Vec<u32> = entries.iter().filter(|e| e.blocked).map(|e| e.pid).collect();
        assert_eq!(blocked, vec![30]);
        // Gone or replaced by another program before the signal: left alone.
        fake.add(32, 20, "security -i");
        fake.add(33, 20, "security -qi");
        tracker.tick(ROOTS, vec![], &fake);
        fake.exit(32);
        fake.exit(33);
        fake.add(33, 20, "vim notes.md");
        assert!(tracker.take_blocked(&fake).is_empty());
    }

    #[test]
    fn marks_processes_the_agent_started_itself() {
        let fake = Fake::default();
        fake.add(20, 10, "/usr/local/bin/claude");
        let mut tracker = Tracker::default();
        tracker.tick(ROOTS, vec![], &fake);
        let agent = tracker.tick(ROOTS, vec![], &fake);
        assert!(!agent[0].by_agent, "the agent itself has no agent above it");
        fake.add_argv(30, 20, &["security", "find-generic-password", "-w", "-s", "Claude Code"]);
        fake.add(40, 20, "/usr/bin/python3 tool.py");
        fake.add_argv(41, 40, &["security", "find-generic-password", "-w", "-s", "Claude Code"]);
        tracker.tick(ROOTS, vec![], &fake);
        let entries = tracker.tick(ROOTS, vec![], &fake);
        let by_pid = |pid: u32| entries.iter().find(|e| e.pid == pid).expect("entry");
        assert!(by_pid(30).by_agent);
        assert_eq!(by_pid(30).command, "security find-generic-password -w -s 'Claude Code'");
        assert_eq!(by_pid(30).agent.as_deref(), Some("claude"));
        assert!(!by_pid(41).by_agent, "started by a tool, not by the agent");
        let hooked =
            tracker.tick(ROOTS, vec![hook(50, 20, "security find-generic-password")], &fake);
        assert!(!hooked[0].by_agent, "a shell ran it");
    }

    #[test]
    fn labels_agents_by_binary_or_interpreted_script() {
        let label =
            |text: &str| agent_label(&text.split(' ').map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(label("/usr/local/bin/claude --resume"), Some("claude".into()));
        assert_eq!(label("node --no-warnings /opt/codex/bin/codex.js"), Some("codex".into()));
        assert_eq!(label("python3 -u agent.py"), Some("agent".into()));
        assert_eq!(label("node"), Some("node".into()));
        // Inline code is not a script name.
        assert_eq!(label("perl -e system(\"zsh\")"), Some("perl".into()));
        assert_eq!(label("node --eval run()"), Some("node".into()));
        assert_eq!(label("python3 -c import/os"), Some("python3".into()));
        assert_eq!(label("python3 -m http.server"), Some("http.server".into()));
    }

    #[test]
    fn hook_commands_are_exact_and_name_the_agent() {
        let fake = Fake::default();
        fake.add(20, 10, "/usr/local/bin/claude");
        let mut tracker = Tracker::default();
        // First scan: the agent itself, typed by the user (no agent above it).
        assert!(tracker.tick(ROOTS, vec![], &fake).is_empty());
        let entries = tracker.tick(ROOTS, vec![], &fake);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].command, "/usr/local/bin/claude");
        assert_eq!(entries[0].agent, None);

        // The `zsh -c` already exited: the hook record still names claude.
        let entries = tracker.tick(ROOTS, vec![hook(30, 20, "git status")], &fake);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source, Source::Shell);
        assert_eq!(entries[0].command, "git status");
        assert_eq!(entries[0].agent.as_deref(), Some("claude"));
    }

    #[test]
    fn scanned_processes_covered_by_a_hook_are_not_repeated() {
        let fake = Fake::default();
        fake.add(20, 10, "claude");
        let mut tracker = Tracker::default();
        tracker.tick(ROOTS, vec![], &fake);
        tracker.tick(ROOTS, vec![], &fake);

        // Scan sees `zsh -c` and its child before the hook record is read.
        fake.add(30, 20, "/bin/zsh -c cargo test");
        fake.add(31, 30, "cargo test");
        assert!(tracker.tick(ROOTS, vec![], &fake).is_empty());
        let entries = tracker.tick(ROOTS, vec![hook(30, 20, "cargo test")], &fake);
        assert_eq!(
            entries.iter().map(|e| e.source.clone()).collect::<Vec<_>>(),
            vec![Source::Shell]
        );
        assert!(tracker.tick(ROOTS, vec![], &fake).is_empty());
    }

    #[test]
    fn commands_outside_the_hooks_are_reported_once_by_scanning() {
        let fake = Fake::default();
        fake.add(20, 10, "node /opt/codex/codex.js");
        let mut tracker = Tracker::default();
        tracker.tick(ROOTS, vec![], &fake);
        tracker.tick(ROOTS, vec![], &fake);

        fake.add(40, 20, "/bin/sh -c npm install");
        assert!(tracker.tick(ROOTS, vec![], &fake).is_empty());
        let entries = tracker.tick(ROOTS, vec![], &fake);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source, Source::Process);
        assert_eq!(entries[0].command, "/bin/sh -c npm install");
        assert_eq!(entries[0].agent.as_deref(), Some("codex"));
        assert_eq!(entries[0].cwd.as_deref(), Some("/proj"));
        assert_eq!(entries[0].pty_id, Some(1));
        assert!(tracker.tick(ROOTS, vec![], &fake).is_empty());

        // Same pid reused by a new process later: reported again.
        fake.exit(40);
        tracker.tick(ROOTS, vec![], &fake);
        fake.add(40, 20, "rg TODO");
        fake.procs.borrow_mut().get_mut(&40).expect("p").1 = vec!["rg".into(), "TODO".into()];
        tracker.tick(ROOTS, vec![], &fake);
        let entries = tracker.tick(ROOTS, vec![], &fake);
        assert_eq!(entries.iter().map(|e| e.command.as_str()).collect::<Vec<_>>(), vec!["rg TODO"]);
    }

    #[test]
    fn processes_of_other_terminals_stay_with_their_own_pty() {
        let fake = Fake::default();
        fake.add(20, 10, "claude");
        fake.add(60, 50, "vim notes.md");
        let roots = [Root { pty_id: 1, shell_pid: 10 }, Root { pty_id: 2, shell_pid: 50 }];
        let mut tracker = Tracker::default();
        tracker.tick(&roots, vec![], &fake);
        let mut entries = tracker.tick(&roots, vec![], &fake);
        entries.sort_by_key(|e| e.pid);
        assert_eq!(
            entries.iter().map(|e| (e.pid, e.pty_id)).collect::<Vec<_>>(),
            vec![(20, Some(1)), (60, Some(2))]
        );
    }
}
