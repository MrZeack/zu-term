# Threat model: Zu Term

<!-- threat-model-format: 1 -->

## System

Zu Term is a desktop terminal (Tauri 2: Rust backend in `apps/desktop/src-tauri`, Vue 3 + xterm.js UI in
`apps/desktop/src`) for macOS and Linux, used by one local user to run shells and coding agents. It runs as that
user, with no listening ports. Optional features reach out: a remote client to a relay (`remote.rs`, the relay
server is not in this repository), Telegram notices, a command classifier model and agent quota readers.
Tests, `scripts/` (local operation and installation) and `.github/` (CI) do not ship in the app.

## Principals

- P1 Terminal output: any program, remote host (ssh) or file printed in a split. Controls: every byte that reaches
  xterm, including OSC sequences (7, 8, 9, 99, 1337) and the window title. Trusted for: display only.
- P2 Content of opened folders: repositories, `.handoff.md`, file names and contents, `.git` metadata of any folder
  a split visits. Controls: what `files`, `git` and `links` read. Trusted for: nothing.
- P3 Relay server and the network between the desktop and it. Controls: every frame the remote client receives,
  timing, drops. Trusted for: routing only; it must not read or write terminals.
- P4 A phone the user has not approved. Controls: its public key, nonces and frames sent through the relay.
  Trusted for: nothing (it appears as pending).
- P5 A phone the user approved by fingerprint. Controls: encrypted input to the PTYs it subscribes to. Trusted for:
  typing into and reading every split of the computer while the remote is connected.
- P6 Coding agents and the commands they run inside a split. Controls: commands, arguments, environment, hooks they
  trigger. Trusted for: what the user's shell allows; Zu Term only observes, logs and warns.
- P7 External services: Telegram Bot API, the classifier endpoint, agent CLIs read for quota. Controls: their
  responses. Trusted for: their own answers, nothing on the machine.
- P8 The local user, through the UI (webview) and the config files under `~/.config/zu-term`. Trusted for everything.

## Assets

- A1 Code execution as the user, outside what the user typed or approved.
- A2 Terminal content and input of every split (secrets typed or printed, agent sessions).
- A3 Credentials stored by Zu Term: remote identity key (`remote-identity.key`), device token (`remote.json`),
  Telegram bot token (`telegram.json`), classifier token (`command-classifier.json`).
- A4 The command log (`logs/commands.jsonl`): must never hold unredacted secrets.
- A5 The user's agent configuration (`~/.claude/settings.json`, Antigravity hooks) that Zu Term edits on request.
- A6 Integrity of what the user sees: which split, folder, agent and alert is shown.

<!-- DEFERRED(D-8) -->

## Wanted

- W1 Terminal output (P1) or folder content (P2) that makes Zu Term run code, open an executable, write a file or
  change configuration without a user action that names it. Where: S1, S2, S3. Why: A1. (assumed)
- W2 The relay (P3) or an unapproved phone (P4) reading or writing a PTY, or downgrading the E2E protocol.
  Where: S4. Why: A2. (assumed)
- W3 A stored credential (A3) leaving its file: returned to the webview, logged, sent to another host or written
  with permissions wider than 0600. Where: S4, S5, S6. (assumed)
- W4 A secret reaching `commands.jsonl` or the classifier unredacted, or the blocked `security -i` shell
  surviving. Where: S5. Why: A4. (assumed)
- W5 A forged agent turn or OSC sequence that sends data to Telegram or the relay beyond the fixed fields.
  Where: S1, S6. (assumed)
- W6 Unbounded memory or CPU from P1, P2 or P3 input that freezes the app. Where: S1, S2, S4. (assumed)

## Not wanted

## Validation

- V1 A finding names the principal (P1-P7), the exact input it controls, and the path in source from where that
  input enters to the sink.
- V2 Local processes running as the same user are not an attacker: they can already read `~/.config/zu-term` and
  the PTYs. A finding that needs one must show a boundary beyond that (assumed).
- V3 Unit tests: `make test` (Rust `cargo test`, frontend `node --test`, shell specs). A parser or rule finding
  shows the input string that passes the check.

## Surfaces

### S1 Terminal output and OSC handling

- paths: `apps/desktop/src/features/terminal/**`, `apps/desktop/src/features/links/**`, `apps/desktop/src/features/paste/**`, `apps/desktop/src/features/layout/layout.store.ts`
- reached by: P1
- input: bytes written to the PTY by any program; OSC 7 cwd, OSC 8 links, OSC 9/99 notifications, OSC 1337 private
  `ZuTermCommand=`/`ZuTermAgent=`/`ZuTermTurn=` payloads, window title; pasted text.
- invariants:
  - I1 OSC 7 is accepted only for this machine's hostname. Enforced: `apps/desktop/src/features/terminal/osc.ts` `parseOsc7`.
  - I2 OSC 1337 agent and command payloads accept only known providers and a restricted label alphabet; an agent
    restored from them is relaunched only with a validated explicit session ID. Enforced: `osc.ts`
    `parseZuTermAgent`, `parseZuTermCommand`; `apps/desktop/src/features/workspace/agent.ts` `buildAgentResumeCommand`.
  - I3 A link opens only on Ctrl+click by the user. Enforced: `apps/desktop/src/features/links/terminal-links.ts`.
  - I4 Pasted text cannot end bracketed paste; multi-line paste asks for confirmation. Enforced:
    `apps/desktop/src/features/paste/paste-guard.ts` `sanitizePaste`.
  - I5 No terminal or file text is rendered as HTML (no `v-html`). Enforced: `apps/desktop/src/features/files/markdown.ts`, `MarkdownView.vue`.
- sinks: `open_link`/`open_terminal_link`, PTY write on resume, notifications, remote attention pushes.

### S2 Links, files and the editor

- paths: `apps/desktop/src-tauri/src/links.rs`, `apps/desktop/src-tauri/src/files.rs`, `apps/desktop/src/features/files/**`
- reached by: P1 (link text), P2 (file names and contents), P8
- input: URLs and paths from terminal links; folder listings; file contents shown and edited.
- invariants:
  - I6 Links open only `http(s)` URLs or existing paths, without a shell. Only folders and files with an allowlisted
    document, media or source extension and no executable bit are opened; anything else (bundles, scripts with a
    launcher, location files, aliases, no extension) is revealed in the file manager. Enforced: `links.rs`
    `resolve_link`, `runs_code`, `OPENABLE_EXTENSIONS`, `launch`.
  - I7 File reads are bounded (listing ≤ 1000 entries, preview ≤ 1 MiB, binary detection); the editor opens only
    regular UTF-8 text files ≤ 1 MiB and saving detects concurrent changes. Enforced: `files.rs`
    `list_directory`, `read_file_preview`, `is_editable_text_file`, `write_file_content`.
- sinks: `/usr/bin/open` or `xdg-open`, file writes.

### S3 Git and folder metadata

- paths: `apps/desktop/src-tauri/src/git.rs`, `apps/desktop/src-tauri/src/run_processes.rs`
- reached by: P2
- input: `.git` directories and config of any folder a split visits; `.run` PID files.
- invariants:
  - I8 Every git command runs through `safe_git` with `core.fsmonitor=false`, no optional locks, no external diff or
    textconv, no filter drivers from the repository config, no lazy fetch (`GIT_NO_LAZY_FETCH`), and bounded output and
    time. Enforced: `git.rs` `safe_git`, `untrusted_filter_drivers`, `run_command_capped`.
- sinks: `git` child processes.

### S4 Remote client (relay)

- paths: `apps/desktop/src-tauri/src/remote.rs`, `apps/desktop/src-tauri/src/pty/registry.rs`, `apps/desktop/src/features/remote/**`
- reached by: P3, P4, P5
- input: WebSocket frames from the relay (`RelayInbound`): subscribe requests with client keys and nonces, encrypted
  input frames, pings, viewer counts, close codes.
- invariants:
  - I9 Only phones whose key the user approved get a stream; others only become pending (bounded list). Enforced:
    `remote.rs` `RemoteConfig::authorizes`, `note_pending`, `handle_relay_frame`.
  - I10 Every stream derives fresh keys per direction (ECDH + HKDF with both nonces); frames open only with their
    direction, PTY and the next counter; there is no plaintext mode. Enforced: `derive_stream_keys`, `open_frame`,
    `InputStream::open`.
  - I11 Active streams are capped and deduplicated per client and PTY. Enforced: `prepare_stream_slot`, `MAX_ACTIVE_STREAMS`.
  - I12 The relay URL must be `https`/`wss`, or `http`/`ws` only to loopback, without userinfo, query or fragment.
    Enforced: `normalize_server_url`.
  - I13 The identity key and config are written 0600. Enforced: `RemoteKeyPair::load_or_create`, `write_remote_config`.
- sinks: PTY write, snapshot of PTY output, metadata published to the relay.

### S5 Command log, rules and classifier

- paths: `apps/desktop/src-tauri/src/command_log/**`, `apps/desktop/src-tauri/src/pty/shell_integration.rs`, `shell/**`
- reached by: P6, P7 (classifier responses)
- input: commands written to the spool by the shell hooks, process trees scanned from the PTYs, classifier answers.
- invariants:
  - I14 Secrets are redacted before a command is stored, assessed or sent to the classifier. Enforced:
    `command_log/redact.rs`; `command_log/mod.rs`.
  - I15 The classifier can only raise a risk, never lower it; its token never returns to the UI. Enforced:
    `command_log/classifier.rs`, `control.rs` `ClassifierControl::status` (redacted `Debug`).
  - I16 `security -i`/`-p` is terminated only after pid, start time and argv still match, and cannot be allowlisted.
    Enforced: `command_log/tracker.rs` `take_blocked`, `command_log/rules.rs` `forbidden_argv`, `allowlist.rs` `validate`.
  - I17 Spool records are size-capped and parsed strictly. Enforced: `command_log/spool.rs` `parse`, `take`.
- sinks: `commands.jsonl`, HTTP to the classifier, `kill(SIGTERM)`.

### S6 Telegram notices and agent hooks

- paths: `apps/desktop/src-tauri/src/telegram/**`, `apps/desktop/src/features/telegram/**`, `apps/desktop/src-tauri/src/agent_usage.rs`
- reached by: P6 (turn records), P7 (Telegram, agent CLIs), P8
- input: turn records in the private spool, Telegram API answers, `~/.claude/settings.json` and agent hook files.
- invariants:
  - I18 A notice carries only the fixed text (agent, workspace, pane name or folder), as plain text, rate-limited per
    pane and overall. Enforced: `telegram/notice.rs` `turn_text`, `Throttle`.
  - I19 The bot token is stored 0600, never returned to the UI and never present in an error. Enforced:
    `telegram/mod.rs` `TelegramStatus`, `telegram/api.rs` `Api::hide`.
  - I20 Installing or removing a hook keeps the user's other settings and hooks and removes only Zu Term's own.
    Enforced: `telegram/claude_hook.rs` `without_ours`, `telegram/antigravity_hook.rs`, `agent_usage.rs` `install_claude_hook`.
- sinks: HTTPS to `api.telegram.org`, writes to agent settings files.

## Global invariants

- G1 The webview gets only the commands it calls; each Tauri command is declared in `build.rs` and granted in
  `capabilities/default.json`, and the CSP allows no external origin. Enforced: `apps/desktop/src-tauri/build.rs`
  `COMMANDS`, `capabilities/default.json`, `tauri.conf.json` `csp`.
- G2 Each PTY and workspace lock belongs to the window that created it, by its Tauri label, never by a client value.
  Enforced: `pty/commands.rs`, `pty/registry.rs`, `workspace_lock.rs`.
- G3 Private files under `~/.config/zu-term` are created 0600 (directories 0700) and replaced atomically. Enforced:
  `apps/desktop/src-tauri/src/config.rs` `write_private_file`, `ensure_private_dir`.
