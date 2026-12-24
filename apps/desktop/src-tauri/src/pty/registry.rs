use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc as async_mpsc;

use super::options::validate_size;
use super::output::{MAX_OUTPUT_BATCH_BYTES, OUTPUT_FLUSH_INTERVAL, forward_output};

pub const MAX_WRITE_BYTES: usize = 1 << 20;
/// Pending input chunks per session; a full queue rejects writes instead of
/// blocking the caller (Tauri runs sync commands on the main thread).
pub const MAX_QUEUED_WRITES: usize = 16;
const READ_BUFFER_BYTES: usize = 16 * 1024;
/// Read chunks waiting to be forwarded; a full queue stops reading, so the
/// PTY applies backpressure to the program instead of growing memory.
const MAX_QUEUED_READS: usize = 64;
/// Bounded scrollback snapshot retained per live PTY for remote clients.
pub const REMOTE_SCROLLBACK_BYTES: usize = 1024 * 1024;
const MAX_REMOTE_SUBSCRIBER_QUEUE: usize = 64;

/// Snapshot + live byte stream returned to a remote subscriber.
pub struct RemoteSubscription {
    pub snapshot: Vec<u8>,
    pub id: u64,
    pub rx: async_mpsc::Receiver<Vec<u8>>,
}

/// Output is raw bytes: xterm.js decodes UTF-8 across chunk boundaries.
#[derive(Debug, Clone, PartialEq)]
pub enum PtyEvent {
    Output(Vec<u8>),
    Exit(Option<u32>),
}

#[derive(Default)]
struct RemoteFanout {
    // Shared with the registry: on only while remote access is connected.
    capture: Arc<AtomicBool>,
    scrollback: VecDeque<u8>,
    subscribers: HashMap<u64, async_mpsc::Sender<Vec<u8>>>,
    exited: bool,
}

impl RemoteFanout {
    fn push_and_broadcast(&mut self, batch: &[u8]) {
        if !self.capture.load(Ordering::Relaxed) {
            if !self.scrollback.is_empty() {
                self.scrollback = VecDeque::new();
            }
            return;
        }
        if batch.len() >= REMOTE_SCROLLBACK_BYTES {
            self.scrollback.clear();
            let start = batch.len() - REMOTE_SCROLLBACK_BYTES;
            self.scrollback.extend(&batch[start..]);
        } else {
            let overflow =
                (self.scrollback.len() + batch.len()).saturating_sub(REMOTE_SCROLLBACK_BYTES);
            if overflow > 0 {
                self.scrollback.drain(..overflow);
            }
            self.scrollback.extend(batch);
        }

        if self.subscribers.is_empty() {
            return;
        }
        let payload = batch.to_vec();
        // A viewer whose queue is full is dropped rather than skipped: a lost
        // chunk can cut an escape sequence. Its stream ends and it starts
        // again from a fresh snapshot.
        self.subscribers.retain(|_, tx| tx.try_send(payload.clone()).is_ok());
    }

    fn snapshot(&self) -> Vec<u8> {
        let (a, b) = self.scrollback.as_slices();
        let mut out = Vec::with_capacity(self.scrollback.len());
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        out
    }
}

struct Session {
    owner: String,
    shell_pid: Option<u32>,
    master: Box<dyn MasterPty + Send>,
    input: SyncSender<Vec<u8>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    remote: Arc<Mutex<RemoteFanout>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.killer.kill();
    }
}

/// Live PTY sessions by id, each owned by the window that spawned it.
/// Dropping a session kills its process.
#[derive(Default)]
pub struct PtyRegistry {
    next_id: AtomicU32,
    next_remote_sub: AtomicU64,
    remote_capture: Arc<AtomicBool>,
    sessions: Mutex<HashMap<u32, Session>>,
}

fn pty_size(cols: u16, rows: u16) -> Result<PtySize, String> {
    let (cols, rows) = validate_size(cols, rows)?;
    Ok(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
}

/// Forwards queued input from a dedicated thread, so a process that stops
/// reading only stalls its own queue.
fn spawn_input_writer(
    id: u32,
    mut writer: Box<dyn Write + Send>,
) -> Result<SyncSender<Vec<u8>>, String> {
    let (input, queue) = mpsc::sync_channel::<Vec<u8>>(MAX_QUEUED_WRITES);
    thread::Builder::new()
        .name(format!("pty-{id}-input"))
        .spawn(move || {
            for data in queue {
                if writer.write_all(&data).and_then(|()| writer.flush()).is_err() {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(input)
}

impl PtyRegistry {
    fn sessions(&self) -> Result<MutexGuard<'_, HashMap<u32, Session>>, String> {
        self.sessions.lock().map_err(|_| "pty registry poisoned".to_string())
    }

    /// Starts `command` in a new PTY; a reader thread queues its output and a
    /// forwarder thread reports it to `sink` in batches, then the exit.
    pub fn spawn(
        &self,
        owner: &str,
        mut command: CommandBuilder,
        cols: u16,
        rows: u16,
        sink: impl Fn(PtyEvent) + Send + 'static,
    ) -> Result<u32, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        // Lets the shell hooks tell which terminal a logged command came from.
        command.env("ZU_TERM_PTY_ID", id.to_string());
        let pair = native_pty_system().openpty(pty_size(cols, rows)?).map_err(|e| e.to_string())?;
        let mut child = pair.slave.spawn_command(command).map_err(|e| e.to_string())?;
        // Close our copy of the slave so reads end when the child exits.
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let shell_pid = child.process_id();
        let killer = child.clone_killer();

        let input = spawn_input_writer(id, writer)?;
        let remote = Arc::new(Mutex::new(self.new_fanout()));
        let remote_for_output = Arc::clone(&remote);
        self.sessions()?.insert(
            id,
            Session {
                owner: owner.to_owned(),
                shell_pid,
                master: pair.master,
                input,
                killer,
                remote,
            },
        );

        let (chunks_tx, chunks) = mpsc::sync_channel::<Vec<u8>>(MAX_QUEUED_READS);
        thread::Builder::new()
            .name(format!("pty-{id}"))
            .spawn(move || {
                let mut buffer = [0u8; READ_BUFFER_BYTES];
                while let Ok(read @ 1..) = reader.read(&mut buffer) {
                    if chunks_tx.send(buffer[..read].to_vec()).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        thread::Builder::new()
            .name(format!("pty-{id}-output"))
            .spawn(move || {
                forward_output(&chunks, OUTPUT_FLUSH_INTERVAL, MAX_OUTPUT_BATCH_BYTES, |batch| {
                    if let Ok(mut fanout) = remote_for_output.lock() {
                        fanout.push_and_broadcast(&batch);
                    }
                    sink(PtyEvent::Output(batch));
                });
                if let Ok(mut fanout) = remote_for_output.lock() {
                    fanout.subscribers.clear();
                    fanout.exited = true;
                }
                sink(PtyEvent::Exit(child.wait().ok().map(|status| status.exit_code())));
            })
            .map_err(|e| e.to_string())?;
        Ok(id)
    }

    pub fn write(&self, owner: &str, id: u32, data: &str) -> Result<(), String> {
        if data.len() > MAX_WRITE_BYTES {
            return Err("input too large".into());
        }
        let sessions = self.sessions()?;
        let session = owned(&sessions, owner, id)?;
        session.input.try_send(data.as_bytes().to_vec()).map_err(|error| match error {
            TrySendError::Full(_) => "pty input queue is full".to_string(),
            TrySendError::Disconnected(_) => "pty is closed".to_string(),
        })
    }

    pub fn resize(&self, owner: &str, id: u32, cols: u16, rows: u16) -> Result<(), String> {
        let sessions = self.sessions()?;
        let session = owned(&sessions, owner, id)?;
        session.master.resize(pty_size(cols, rows)?).map_err(|e| e.to_string())
    }

    /// Reports whether the PTY's foreground process group differs from the login
    /// shell itself, which indicates a running child command even without shell
    /// integration hooks.
    pub fn has_foreground_process(&self, owner: &str, id: u32) -> Result<bool, String> {
        let sessions = self.sessions()?;
        let session = owned(&sessions, owner, id)?;
        #[cfg(unix)]
        {
            let Some(shell_pid) = session.shell_pid else {
                return Ok(false);
            };
            let Some(fg_pgid) = session.master.process_group_leader() else {
                return Ok(false);
            };
            Ok(fg_pgid > 0 && fg_pgid as u32 != shell_pid)
        }
        #[cfg(not(unix))]
        {
            let _ = session;
            Ok(false)
        }
    }

    pub fn kill(&self, owner: &str, id: u32) {
        if let Ok(mut sessions) = self.sessions()
            && sessions.get(&id).is_some_and(|session| session.owner == owner)
        {
            sessions.remove(&id);
        }
    }

    /// Window label that owns a terminal.
    pub fn owner_of(&self, id: u32) -> Option<String> {
        self.sessions().ok()?.get(&id).map(|session| session.owner.clone())
    }

    /// `(pty id, shell pid)` of every live terminal, for the command log.
    pub fn shell_roots(&self) -> Vec<(u32, u32)> {
        self.sessions()
            .map(|sessions| {
                sessions.iter().filter_map(|(id, s)| s.shell_pid.map(|pid| (*id, pid))).collect()
            })
            .unwrap_or_default()
    }

    /// Kills every session of a window, e.g. when it is destroyed.
    pub fn kill_owned_by(&self, owner: &str) {
        if let Ok(mut sessions) = self.sessions() {
            sessions.retain(|_, session| session.owner != owner);
        }
    }

    /// Terminal output is kept for remote viewers only while remote access is
    /// connected; turning it off drops what was kept on the next output.
    pub fn set_remote_capture(&self, on: bool) {
        self.remote_capture.store(on, Ordering::Relaxed);
    }

    fn new_fanout(&self) -> RemoteFanout {
        RemoteFanout { capture: Arc::clone(&self.remote_capture), ..RemoteFanout::default() }
    }

    /// Subscribes a remote client to a live PTY across any open window, returning
    /// the current bounded scrollback snapshot plus a live byte stream.
    pub fn subscribe_remote(&self, id: u32) -> Result<RemoteSubscription, String> {
        let remote = {
            let sessions = self.sessions()?;
            let session = sessions.get(&id).ok_or_else(|| "unknown pty".to_string())?;
            Arc::clone(&session.remote)
        };
        let sub_id = self.next_remote_sub.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = async_mpsc::channel(MAX_REMOTE_SUBSCRIBER_QUEUE);
        let mut fanout = remote.lock().map_err(|_| "pty fanout poisoned".to_string())?;
        if fanout.exited {
            return Err("pty has exited".into());
        }
        let snapshot = fanout.snapshot();
        fanout.subscribers.insert(sub_id, tx);
        Ok(RemoteSubscription { snapshot, id: sub_id, rx })
    }

    pub fn unsubscribe_remote(&self, id: u32, sub_id: u64) {
        let remote = self
            .sessions()
            .ok()
            .and_then(|sessions| sessions.get(&id).map(|session| Arc::clone(&session.remote)));
        if let Some(remote) = remote
            && let Ok(mut fanout) = remote.lock()
        {
            fanout.subscribers.remove(&sub_id);
        }
    }

    /// Writes remote input bytes directly to a live PTY without altering window ownership.
    pub fn write_remote(&self, id: u32, data: &[u8]) -> Result<(), String> {
        if data.len() > MAX_WRITE_BYTES {
            return Err("input too large".into());
        }
        let sessions = self.sessions()?;
        let session = sessions.get(&id).ok_or_else(|| "unknown pty".to_string())?;
        session.input.try_send(data.to_vec()).map_err(|error| match error {
            TrySendError::Full(_) => "pty input queue is full".to_string(),
            TrySendError::Disconnected(_) => "pty is closed".to_string(),
        })
    }
}

fn owned<'a>(
    sessions: &'a HashMap<u32, Session>,
    owner: &str,
    id: u32,
) -> Result<&'a Session, String> {
    sessions.get(&id).filter(|session| session.owner == owner).ok_or_else(|| "unknown pty".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn sh(script: &str) -> CommandBuilder {
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    fn collect(rx: &mpsc::Receiver<PtyEvent>) -> (String, Option<u32>) {
        let mut output = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).expect("pty event") {
                PtyEvent::Output(bytes) => output.extend(bytes),
                PtyEvent::Exit(code) => return (String::from_utf8_lossy(&output).into(), code),
            }
        }
    }

    const OWNER: &str = "main";

    #[test]
    fn streams_output_then_exit_code() {
        let registry = PtyRegistry::default();
        let (tx, rx) = mpsc::channel();
        registry
            .spawn(OWNER, sh("printf 'hola ñ'; exit 3"), 80, 24, move |event| {
                let _ = tx.send(event);
            })
            .expect("spawn");
        let (output, code) = collect(&rx);
        assert!(output.contains("hola ñ"), "output was {output:?}");
        assert_eq!(code, Some(3));
    }

    #[test]
    fn forwards_input_to_the_process() {
        let registry = PtyRegistry::default();
        let (tx, rx) = mpsc::channel();
        let id = registry
            .spawn(OWNER, sh("read line; echo \"got:$line\""), 80, 24, move |event| {
                let _ = tx.send(event);
            })
            .expect("spawn");
        registry.write(OWNER, id, "ping\n").expect("write");
        let (output, _) = collect(&rx);
        assert!(output.contains("got:ping"), "output was {output:?}");
    }

    #[test]
    fn rejects_unknown_ids_invalid_sizes_and_huge_writes() {
        let registry = PtyRegistry::default();
        assert!(registry.write(OWNER, 99, "x").is_err());
        assert!(registry.resize(OWNER, 99, 80, 24).is_err());
        assert!(registry.spawn(OWNER, sh("true"), 0, 24, |_| {}).is_err());

        let id = registry.spawn(OWNER, sh("sleep 5"), 80, 24, |_| {}).expect("spawn");
        assert!(registry.resize(OWNER, id, 0, 24).is_err());
        assert!(registry.write(OWNER, id, &"x".repeat(MAX_WRITE_BYTES + 1)).is_err());
        registry.kill(OWNER, id);
        assert!(registry.write(OWNER, id, "x").is_err());
    }

    #[test]
    fn a_process_that_never_reads_does_not_block_writes_or_other_sessions() {
        let registry = PtyRegistry::default();
        let stuck = registry.spawn(OWNER, sh("sleep 30"), 80, 24, |_| {}).expect("spawn");
        let (tx, rx) = mpsc::channel();
        let other = registry
            .spawn(OWNER, sh("read line; echo \"got:$line\""), 80, 24, move |event| {
                let _ = tx.send(event);
            })
            .expect("spawn");

        let chunk = "x".repeat(MAX_WRITE_BYTES);
        let started = Instant::now();
        let rejected = (0..MAX_QUEUED_WRITES + 4)
            .map(|_| registry.write(OWNER, stuck, &chunk))
            .filter(Result::is_err)
            .count();
        assert!(rejected > 0, "a full input queue must reject writes instead of blocking");
        assert!(started.elapsed() < Duration::from_secs(2), "writes blocked the caller");

        registry.write(OWNER, other, "ping\n").expect("write to the other session");
        let (output, _) = collect(&rx);
        assert!(output.contains("got:ping"), "output was {output:?}");
        registry.kill(OWNER, stuck);
    }

    #[test]
    fn sessions_belong_to_the_window_that_spawned_them() {
        let registry = PtyRegistry::default();
        let (tx, rx) = mpsc::channel();
        let id = registry
            .spawn(OWNER, sh("sleep 30"), 80, 24, move |event| {
                let _ = tx.send(event);
            })
            .expect("spawn");

        assert!(registry.write("other-window", id, "x").is_err());
        assert!(registry.resize("other-window", id, 100, 30).is_err());
        registry.kill("other-window", id);
        assert!(registry.write(OWNER, id, "x").is_ok());

        registry.kill_owned_by(OWNER);
        assert!(registry.write(OWNER, id, "x").is_err());
        let (_, code) = collect(&rx);
        assert_ne!(code, Some(0), "the shell must be terminated");
    }

    #[cfg(unix)]
    #[test]
    fn detects_whether_a_pty_has_a_foreground_child_process() {
        let registry = PtyRegistry::default();
        let mut cmd = CommandBuilder::new("zsh");
        cmd.args(["-f", "-d", "-i"]);
        cmd.env("PS1", "PROMPT_READY> ");
        cmd.env("TERM", "dumb");
        cmd.env("skip_global_compinit", "1");
        let (tx, rx) = mpsc::channel();
        let id = registry
            .spawn(OWNER, cmd, 80, 24, move |event| {
                let _ = tx.send(event);
            })
            .expect("spawn interactive shell");

        let mut output = Vec::new();
        while !String::from_utf8_lossy(&output).contains("PROMPT_READY>") {
            match rx.recv_timeout(Duration::from_secs(5)).expect("shell prompt") {
                PtyEvent::Output(bytes) => output.extend(bytes),
                PtyEvent::Exit(_) => panic!("interactive shell exited early"),
            }
        }
        assert_eq!(registry.has_foreground_process(OWNER, id), Ok(false));
        assert!(registry.has_foreground_process("other-window", id).is_err());

        registry.write(OWNER, id, "sleep 5\n").expect("start foreground command");

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut detected = false;
        while Instant::now() < deadline {
            if registry.has_foreground_process(OWNER, id) == Ok(true) {
                detected = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        registry.kill(OWNER, id);
        assert!(detected, "expected foreground child process group to be detected");
    }

    #[test]
    fn remote_fanout_caps_scrollback_and_streams_live_output_and_input() {
        let registry = PtyRegistry::default();
        registry.set_remote_capture(true);
        let mut fanout = registry.new_fanout();
        fanout.push_and_broadcast(&vec![b'a'; REMOTE_SCROLLBACK_BYTES + 256]);
        let snap = fanout.snapshot();
        assert_eq!(snap.len(), REMOTE_SCROLLBACK_BYTES);

        let (tx, rx) = mpsc::channel();
        let id = registry
            .spawn(OWNER, sh("echo ready; read line; echo remote:$line"), 80, 24, move |event| {
                let _ = tx.send(event);
            })
            .expect("spawn");

        // Wait until initial "ready" line has arrived in local stream.
        let mut initial = Vec::new();
        while !String::from_utf8_lossy(&initial).contains("ready") {
            match rx.recv_timeout(Duration::from_secs(5)).expect("ready") {
                PtyEvent::Output(bytes) => initial.extend(bytes),
                PtyEvent::Exit(_) => panic!("exited before ready"),
            }
        }

        let RemoteSubscription { snapshot, id: sub_id, rx: mut remote_rx } =
            registry.subscribe_remote(id).expect("subscribe remote");
        assert!(
            String::from_utf8_lossy(&snapshot).contains("ready"),
            "remote snapshot must contain recent output"
        );

        registry.write_remote(id, b"hola\n").expect("write remote");
        let (all_local, _) = collect(&rx);
        assert!(all_local.contains("remote:hola"));

        let mut remote_live = Vec::new();
        while let Ok(chunk) = remote_rx.try_recv() {
            remote_live.extend(chunk);
        }
        assert!(
            String::from_utf8_lossy(&remote_live).contains("remote:hola"),
            "remote subscriber must receive live chunks"
        );
        registry.unsubscribe_remote(id, sub_id);
    }
    #[test]
    fn a_viewer_that_falls_behind_is_dropped_instead_of_losing_bytes() {
        // A missing chunk can cut an escape sequence and garble the viewer:
        // it is disconnected so it subscribes again from a fresh snapshot.
        let registry = PtyRegistry::default();
        registry.set_remote_capture(true);
        let mut fanout = registry.new_fanout();
        let (tx, mut rx) = async_mpsc::channel(1);
        fanout.subscribers.insert(1, tx);

        fanout.push_and_broadcast(b"one");
        fanout.push_and_broadcast(b"two");
        fanout.push_and_broadcast(b"three");

        assert!(fanout.subscribers.is_empty());
        assert_eq!(rx.try_recv().ok(), Some(b"one".to_vec()));
        assert!(rx.try_recv().is_err(), "nothing after the gap");
        assert_eq!(fanout.snapshot(), b"onetwothree", "the snapshot keeps everything");
    }

    #[test]
    fn a_finished_pty_takes_no_new_viewers() {
        let registry = PtyRegistry::default();
        let (tx, rx) = mpsc::channel();
        let id = registry
            .spawn(OWNER, sh("printf done"), 80, 24, move |event| {
                let _ = tx.send(event);
            })
            .expect("spawn");
        let (output, _) = collect(&rx);
        assert!(output.contains("done"));

        assert!(registry.subscribe_remote(id).is_err(), "the viewer would wait forever");
        registry.kill(OWNER, id);
    }
    #[test]
    fn output_is_kept_for_viewers_only_while_remote_access_is_on() {
        let registry = PtyRegistry::default();
        let mut fanout = registry.new_fanout();
        fanout.push_and_broadcast(b"secret");
        assert!(fanout.snapshot().is_empty(), "nothing is kept with remote access off");

        registry.set_remote_capture(true);
        fanout.push_and_broadcast(b"kept");
        assert_eq!(fanout.snapshot(), b"kept");

        registry.set_remote_capture(false);
        fanout.push_and_broadcast(b"more");
        assert!(fanout.snapshot().is_empty(), "turning it off drops what was kept");
    }
}
