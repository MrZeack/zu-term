use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;
use tauri::State;

use crate::config::AppPaths;
use crate::host::local_hostname;

/// 1-based line (and optional end line or column) parsed from a terminal link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkPosition {
    pub line: u32,
    pub end_line: Option<u32>,
    pub column: Option<u32>,
}

/// What Ctrl+click on a terminal link does.
#[derive(Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// An http(s) URL, opened in the default browser.
    Url(String),
    /// An existing file or folder, opened with its default app.
    Open(PathBuf),
    /// An existing item that could run code if opened (executables, app
    /// bundles, installers, scripts): only shown in the file manager.
    Reveal(PathBuf),
}

/// What Ctrl+click on a terminal link does when built-in editing is enabled.
#[derive(Debug, PartialEq, Eq)]
pub enum TerminalLinkTarget {
    Editor { path: PathBuf, position: Option<LinkPosition> },
    External(LinkTarget),
}

/// Result returned to the desktop UI when Ctrl+clicking a terminal link.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TerminalLinkResult {
    Ignored,
    External,
    #[serde(rename_all = "camelCase")]
    Editor {
        path: String,
        line: Option<u32>,
        end_line: Option<u32>,
        column: Option<u32>,
    },
}

const MAX_LINK_BYTES: usize = 4096;
/// File types that the default application only shows or edits, never runs:
/// documents, media and common source and config files. Anything else
/// (bundles, scripts with a launcher, installers, location files that carry
/// a URL, Finder aliases, files without an extension) is revealed instead.
const OPENABLE_EXTENSIONS: &[&str] = &[
    // Documents
    "pdf", "txt", "md", "markdown", "rtf", "csv", "tsv", "log", "html", "htm", "docx", "xlsx",
    "pptx", "odt", "ods", "odp", "pages", "numbers", "key", "epub", // Images
    "png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "tif", "tiff", "bmp", "svg", "ico", "psd",
    // Media
    "mp3", "m4a", "wav", "aiff", "flac", "ogg", "mp4", "m4v", "mov", "webm", "mkv", "avi",
    // Data and config
    "json", "jsonl", "yaml", "yml", "toml", "xml", "ini", "conf", "cfg", "lock", "env", "sql",
    "diff", "patch", // Source code
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "vue", "css", "scss", "sass", "less", "go",
    "java", "kt", "swift", "c", "h", "cc", "cpp", "hpp", "m", "mm", "cs", "dart", "zig",
];

/// Resolves the text of a link printed in a pane whose folder is `cwd`.
/// Returns `None` for anything that is not an http(s) URL or an existing path.
pub fn resolve_link(
    target: &str,
    cwd: Option<&Path>,
    home: &Path,
    local_host: &str,
) -> Option<LinkTarget> {
    if target.is_empty() || target.len() > MAX_LINK_BYTES || target.chars().any(char::is_control) {
        return None;
    }
    if target.starts_with("https://") || target.starts_with("http://") {
        return (!target.contains(char::is_whitespace)).then(|| LinkTarget::Url(target.into()));
    }
    let (path, _position) = resolve_local_path_and_position(target, cwd, home, local_host)?;
    let path = path.canonicalize().ok()?;
    Some(if runs_code(&path) { LinkTarget::Reveal(path) } else { LinkTarget::Open(path) })
}

/// Resolves a terminal Ctrl+click link, routing editable UTF-8 text files
/// (≤ 1 MiB, without null bytes) into the built-in editor while preserving
/// external handling for URLs, folders, binaries, oversized files, and bundles.
pub fn resolve_terminal_link(
    target: &str,
    cwd: Option<&Path>,
    home: &Path,
    local_host: &str,
) -> Option<TerminalLinkTarget> {
    if target.is_empty() || target.len() > MAX_LINK_BYTES || target.chars().any(char::is_control) {
        return None;
    }
    if target.starts_with("https://") || target.starts_with("http://") {
        return (!target.contains(char::is_whitespace))
            .then(|| TerminalLinkTarget::External(LinkTarget::Url(target.into())));
    }
    let (path, position) = resolve_local_path_and_position(target, cwd, home, local_host)?;
    let path = path.canonicalize().ok()?;
    if crate::files::is_editable_text_file(&path) {
        return Some(TerminalLinkTarget::Editor { path, position });
    }
    let external = if runs_code(&path) { LinkTarget::Reveal(path) } else { LinkTarget::Open(path) };
    Some(TerminalLinkTarget::External(external))
}

fn resolve_local_path_and_position(
    target: &str,
    cwd: Option<&Path>,
    home: &Path,
    local_host: &str,
) -> Option<(PathBuf, Option<LinkPosition>)> {
    match target.strip_prefix("file://") {
        Some(rest) => file_url_path(rest, local_host),
        None => {
            let (path_text, position) = split_position(target);
            Some((resolve_path(path_text, cwd, home)?, position))
        }
    }
}

fn parse_positive_u32(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>().ok().filter(|&n| n > 0)
}

fn parse_hash_position(fragment: &str) -> Option<LinkPosition> {
    let rest = fragment.strip_prefix('L')?;
    if let Some((line_str, col_str)) = rest.split_once('C') {
        let line = parse_positive_u32(line_str)?;
        let column = parse_positive_u32(col_str)?;
        return Some(LinkPosition { line, end_line: None, column: Some(column) });
    }
    if let Some((start_str, end_raw)) = rest.split_once('-') {
        let line = parse_positive_u32(start_str)?;
        let end_str = end_raw.strip_prefix('L').unwrap_or(end_raw);
        let end_line = parse_positive_u32(end_str)?;
        return (end_line >= line).then_some(LinkPosition {
            line,
            end_line: Some(end_line),
            column: None,
        });
    }
    let line = parse_positive_u32(rest)?;
    Some(LinkPosition { line, end_line: None, column: None })
}

/// `src/main.rs:12:3` → `("src/main.rs", Some(LinkPosition { line: 12, column: Some(3) }))`.
fn split_colon_position(target: &str) -> (&str, Option<LinkPosition>) {
    let mut path = target;
    let mut parts = Vec::with_capacity(2);
    for _ in 0..2 {
        match path.rsplit_once(':') {
            Some((rest, number))
                if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) =>
            {
                parts.push(number);
                path = rest;
            }
            _ => break,
        }
    }
    let position = match parts.as_slice() {
        [line] => {
            parse_positive_u32(line).map(|line| LinkPosition { line, end_line: None, column: None })
        }
        [col, line] => parse_positive_u32(line).map(|line| LinkPosition {
            line,
            end_line: None,
            column: parse_positive_u32(col),
        }),
        _ => None,
    };
    (path, position)
}

/// `src/main.rs:12:3` or `src/App.vue#L10-L20` → path and 1-based position.
fn split_position(target: &str) -> (&str, Option<LinkPosition>) {
    if let Some((path, fragment)) = target.rsplit_once('#')
        && let Some(position) = parse_hash_position(fragment)
    {
        return (path, Some(position));
    }
    split_colon_position(target)
}

fn resolve_path(text: &str, cwd: Option<&Path>, home: &Path) -> Option<PathBuf> {
    if let Some(rest) = text.strip_prefix("~/") {
        return Some(home.join(rest));
    }
    let path = Path::new(text);
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    cwd.filter(|cwd| cwd.is_absolute()).map(|cwd| cwd.join(path))
}

fn normalize_host(host: &str) -> String {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    host.strip_suffix(".local").map(str::to_owned).unwrap_or(host)
}

/// `host/path` of a `file://` URL, only for this machine (as with OSC 7).
fn file_url_path(rest: &str, local_host: &str) -> Option<(PathBuf, Option<LinkPosition>)> {
    let slash = rest.find('/')?;
    let host = &rest[..slash];
    if !host.is_empty() && host != "localhost" && normalize_host(host) != normalize_host(local_host)
    {
        return None;
    }
    let (before_hash, fragment) = match rest[slash..].split_once('#') {
        Some((before, frag)) => (before, Some(frag)),
        None => (&rest[slash..], None),
    };
    let raw_path = before_hash.split_once('?').map_or(before_hash, |(path, _)| path);
    let decoded = percent_decode(raw_path)?;
    if let Some(frag) = fragment {
        return Some((PathBuf::from(decoded), parse_hash_position(frag)));
    }
    let (clean_path, colon_position) = split_colon_position(&decoded);
    Some((PathBuf::from(clean_path), colon_position))
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn runs_code(path: &Path) -> bool {
    if path.is_dir() {
        // A folder with an extension is a bundle (`.app`, `.prefPane`...).
        return path.extension().is_some();
    }
    let openable =
        path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| {
            OPENABLE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        });
    !openable || is_executable_file(path)
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(_path: &Path) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn launcher(target: &LinkTarget) -> Command {
    // Absolute path: a PATH entry must not replace the system launcher.
    let mut command = Command::new("/usr/bin/open");
    match target {
        LinkTarget::Url(url) => command.arg(url),
        LinkTarget::Open(path) => command.arg(path),
        LinkTarget::Reveal(path) => command.arg("-R").arg(path),
    };
    command
}

#[cfg(not(target_os = "macos"))]
fn launcher(target: &LinkTarget) -> Command {
    let mut command = Command::new("xdg-open");
    match target {
        LinkTarget::Url(url) => command.arg(url),
        LinkTarget::Open(path) => command.arg(path),
        // No portable "reveal": open the folder that contains it.
        LinkTarget::Reveal(path) => command.arg(path.parent().unwrap_or(path)),
    };
    command
}

/// Hands the link to the system launcher, without a shell.
fn launch(target: &LinkTarget) -> std::io::Result<()> {
    let mut child = launcher(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Reaped in the background so it does not linger as a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Opens a local file with the system's default application.
pub(crate) fn open_path(path: &Path) -> std::io::Result<()> {
    launch(&LinkTarget::Open(path.to_path_buf()))
}

/// Opens a link Ctrl+clicked in a pane. `Ok(false)` means the text is not
/// an http(s) URL or an existing path, e.g. a word that only looked like one.
#[tauri::command]
pub async fn open_link(
    paths: State<'_, AppPaths>,
    target: String,
    cwd: Option<String>,
) -> Result<bool, String> {
    let Some(link) =
        resolve_link(&target, cwd.as_deref().map(Path::new), &paths.home, &local_hostname())
    else {
        return Ok(false);
    };
    launch(&link).map_err(|error| format!("no se pudo abrir el enlace: {error}"))?;
    Ok(true)
}

/// Resolves a link Ctrl+clicked in a terminal pane. Editable UTF-8 text files
/// (≤ 1 MiB) are returned to the UI to open in the built-in CodeMirror editor;
/// everything else is handed to the system launcher as in `open_link`.
#[tauri::command]
pub async fn open_terminal_link(
    paths: State<'_, AppPaths>,
    target: String,
    cwd: Option<String>,
) -> Result<TerminalLinkResult, String> {
    let home = paths.home.clone();
    let resolved = tauri::async_runtime::spawn_blocking(move || {
        resolve_terminal_link(&target, cwd.as_deref().map(Path::new), &home, &local_hostname())
    })
    .await
    .map_err(|error| error.to_string())?;
    match resolved {
        None => Ok(TerminalLinkResult::Ignored),
        Some(TerminalLinkTarget::Editor { path, position }) => Ok(TerminalLinkResult::Editor {
            path: path.to_string_lossy().into_owned(),
            line: position.map(|p| p.line),
            end_line: position.and_then(|p| p.end_line),
            column: position.and_then(|p| p.column),
        }),
        Some(TerminalLinkTarget::External(link)) => {
            launch(&link).map_err(|error| format!("no se pudo abrir el enlace: {error}"))?;
            Ok(TerminalLinkResult::External)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_dir;
    use std::fs;

    const HOST: &str = "mac";

    fn fixture(name: &str) -> PathBuf {
        let directory = test_dir(name);
        fs::create_dir_all(directory.join("src")).expect("dir");
        fs::write(directory.join("src/main.rs"), "fn main() {}").expect("file");
        fs::write(directory.join("my notes.md"), "").expect("file");
        directory.canonicalize().expect("canonical")
    }

    fn open(path: PathBuf) -> Option<LinkTarget> {
        Some(LinkTarget::Open(path))
    }

    #[test]
    fn accepts_only_http_urls_without_spaces_or_control_characters() {
        let home = Path::new("/");
        let url = |text: &str| resolve_link(text, None, home, HOST);
        assert_eq!(
            url("https://example.com/a?b=1"),
            Some(LinkTarget::Url("https://example.com/a?b=1".into()))
        );
        assert_eq!(
            url("http://localhost:3000"),
            Some(LinkTarget::Url("http://localhost:3000".into()))
        );
        assert_eq!(url("javascript:alert(1)"), None);
        assert_eq!(url("ftp://example.com/file"), None);
        assert_eq!(url("https://exa mple.com"), None);
        assert_eq!(url("https://example.com/\u{1b}]"), None);
        assert_eq!(url(&format!("https://example.com/{}", "a".repeat(5000))), None);
    }

    #[test]
    fn resolves_existing_paths_from_the_pane_folder_home_or_absolute() {
        let directory = fixture("links-paths");
        let main = directory.join("src/main.rs");
        let cwd = Some(directory.as_path());
        let resolve = |text: &str| resolve_link(text, cwd, &directory, HOST);

        assert_eq!(resolve("src/main.rs"), open(main.clone()));
        assert_eq!(resolve("./src/main.rs:12:3"), open(main.clone()));
        assert_eq!(resolve("src/../src/main.rs:12"), open(main.clone()));
        assert_eq!(resolve("~/src/main.rs"), open(main.clone()));
        assert_eq!(resolve(main.to_str().expect("utf-8")), open(main.clone()));
        assert_eq!(resolve("src"), open(directory.join("src")));
        assert_eq!(resolve("missing.rs"), None);
        assert_eq!(resolve_link("src/main.rs", None, &directory, HOST), None);
        assert_eq!(resolve_link("src/main.rs", Some(Path::new("src")), &directory, HOST), None);

        fs::remove_dir_all(directory).expect("cleanup");
    }

    #[test]
    fn resolves_file_urls_only_for_this_host() {
        let directory = fixture("links-file-url");
        let notes = directory.join("my notes.md");
        let encoded = format!("{}/my%20notes.md", directory.display());
        let resolve = |text: &str| resolve_link(text, None, &directory, HOST);

        assert_eq!(resolve(&format!("file://{encoded}")), open(notes.clone()));
        assert_eq!(resolve(&format!("file://localhost{encoded}")), open(notes.clone()));
        assert_eq!(resolve(&format!("file://MAC.local{encoded}")), open(notes.clone()));
        assert_eq!(resolve(&format!("file://other{encoded}")), None);

        fs::remove_dir_all(directory).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn only_reveals_items_that_could_run_code_when_opened() {
        use std::os::unix::fs::PermissionsExt;

        let directory = fixture("links-reveal");
        let script = directory.join("deploy");
        fs::write(&script, "#!/bin/sh\n").expect("file");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::create_dir(directory.join("Tool.app")).expect("bundle");
        fs::write(directory.join("run.command"), "").expect("file");
        fs::write(directory.join("setup.pkg"), "").expect("file");
        let resolve = |text: &str| resolve_link(text, Some(&directory), &directory, HOST);

        assert_eq!(resolve("deploy"), Some(LinkTarget::Reveal(script)));
        assert_eq!(resolve("Tool.app"), Some(LinkTarget::Reveal(directory.join("Tool.app"))));
        assert_eq!(resolve("run.command"), Some(LinkTarget::Reveal(directory.join("run.command"))));
        assert_eq!(resolve("setup.pkg"), Some(LinkTarget::Reveal(directory.join("setup.pkg"))));
        assert_eq!(resolve("src/main.rs"), open(directory.join("src/main.rs")));
        assert_eq!(resolve("src"), open(directory.join("src")));

        // Only known document types open; location files, launcher scripts
        // and files without an extension (Finder aliases) are revealed.
        for name in ["report.PDF", "photo.png", "notes.txt", "page.html", "data.csv"] {
            fs::write(directory.join(name), "").expect("file");
            assert_eq!(resolve(name), open(directory.join(name)), "{name}");
        }
        for name in
            ["site.webloc", "a.inetloc", "b.fileloc", "x.url", "tool.py", "t.rb", "Alias", "m.docm"]
        {
            fs::write(directory.join(name), "").expect("file");
            assert_eq!(resolve(name), Some(LinkTarget::Reveal(directory.join(name))), "{name}");
        }

        fs::remove_dir_all(directory).expect("cleanup");
    }

    #[test]
    fn resolves_terminal_text_links_with_positions_to_the_editor() {
        let directory = fixture("links-terminal-editor");
        let main = directory.join("src/main.rs");
        let notes = directory.join("my notes.md");
        let hash_named = directory.join("notes#draft.md");
        fs::write(&hash_named, "# borrador\n").expect("hash file");
        let cwd = Some(directory.as_path());
        let resolve = |text: &str| resolve_terminal_link(text, cwd, &directory, HOST);

        assert_eq!(
            resolve("src/main.rs"),
            Some(TerminalLinkTarget::Editor { path: main.clone(), position: None })
        );
        assert_eq!(
            resolve("src/main.rs:12:3"),
            Some(TerminalLinkTarget::Editor {
                path: main.clone(),
                position: Some(LinkPosition { line: 12, end_line: None, column: Some(3) }),
            })
        );
        assert_eq!(
            resolve("src/main.rs:12"),
            Some(TerminalLinkTarget::Editor {
                path: main.clone(),
                position: Some(LinkPosition { line: 12, end_line: None, column: None }),
            })
        );
        assert_eq!(
            resolve("src/main.rs#L10-L20"),
            Some(TerminalLinkTarget::Editor {
                path: main.clone(),
                position: Some(LinkPosition { line: 10, end_line: Some(20), column: None }),
            })
        );
        assert_eq!(
            resolve("src/main.rs#L10-20"),
            Some(TerminalLinkTarget::Editor {
                path: main.clone(),
                position: Some(LinkPosition { line: 10, end_line: Some(20), column: None }),
            })
        );
        assert_eq!(
            resolve("src/main.rs#L5C2"),
            Some(TerminalLinkTarget::Editor {
                path: main.clone(),
                position: Some(LinkPosition { line: 5, end_line: None, column: Some(2) }),
            })
        );
        assert_eq!(
            resolve("notes#draft.md"),
            Some(TerminalLinkTarget::Editor { path: hash_named, position: None })
        );

        let encoded = format!("{}/my%20notes.md", directory.display());
        assert_eq!(
            resolve(&format!("file://{encoded}#L2-L4")),
            Some(TerminalLinkTarget::Editor {
                path: notes.clone(),
                position: Some(LinkPosition { line: 2, end_line: Some(4), column: None }),
            })
        );
        assert_eq!(
            resolve(&format!("file://{encoded}#malformed")),
            Some(TerminalLinkTarget::Editor { path: notes.clone(), position: None })
        );
        assert_eq!(
            resolve(&format!("file://{encoded}?raw=1#L3C1")),
            Some(TerminalLinkTarget::Editor {
                path: notes.clone(),
                position: Some(LinkPosition { line: 3, end_line: None, column: Some(1) }),
            })
        );
        assert_eq!(
            resolve(&format!("file://{encoded}:7:4")),
            Some(TerminalLinkTarget::Editor {
                path: notes.clone(),
                position: Some(LinkPosition { line: 7, end_line: None, column: Some(4) }),
            })
        );
        assert_eq!(
            resolve_link(&format!("file://{encoded}#L2-L4"), cwd, &directory, HOST),
            open(notes)
        );
        assert_eq!(resolve(&format!("file://other{encoded}")), None);
        assert_eq!(resolve("missing.rs"), None);

        fs::remove_dir_all(directory).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn routes_executable_text_to_editor_and_non_text_or_urls_externally() {
        use std::os::unix::fs::PermissionsExt;

        let directory = fixture("links-terminal-external");
        let script = directory.join("deploy.sh");
        fs::write(&script, "#!/bin/sh\necho ok\n").expect("script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
        let binary = directory.join("image.png");
        fs::write(&binary, [0x89, 0x50, 0x4e, 0x47, 0x00, 0x01]).expect("binary");
        let oversized = directory.join("huge.log");
        fs::write(&oversized, vec![b'x'; crate::files::MAX_FILE_BYTES + 1]).expect("oversized");
        let bundle = directory.join("Tool.app");
        fs::create_dir(&bundle).expect("bundle");
        let cwd = Some(directory.as_path());
        let resolve = |text: &str| resolve_terminal_link(text, cwd, &directory, HOST);

        // Editing a script never executes it; resolve_link still reveals it.
        assert_eq!(
            resolve("deploy.sh"),
            Some(TerminalLinkTarget::Editor { path: script.clone(), position: None })
        );
        assert_eq!(
            resolve_link("deploy.sh", cwd, &directory, HOST),
            Some(LinkTarget::Reveal(script))
        );
        assert_eq!(
            resolve("image.png"),
            Some(TerminalLinkTarget::External(LinkTarget::Open(binary)))
        );
        assert_eq!(
            resolve("huge.log"),
            Some(TerminalLinkTarget::External(LinkTarget::Open(oversized)))
        );
        assert_eq!(
            resolve("src"),
            Some(TerminalLinkTarget::External(LinkTarget::Open(directory.join("src"))))
        );
        assert_eq!(
            resolve("Tool.app"),
            Some(TerminalLinkTarget::External(LinkTarget::Reveal(bundle)))
        );
        assert_eq!(
            resolve("https://example.com/docs"),
            Some(TerminalLinkTarget::External(LinkTarget::Url("https://example.com/docs".into())))
        );

        fs::remove_dir_all(directory).expect("cleanup");
    }

    #[test]
    fn serializes_terminal_link_result_with_camel_case_fields() {
        let payload = serde_json::to_value(TerminalLinkResult::Editor {
            path: "/tmp/a.rs".into(),
            line: Some(10),
            end_line: Some(20),
            column: None,
        })
        .expect("serialize");
        assert_eq!(
            payload,
            serde_json::json!({
                "kind": "editor",
                "path": "/tmp/a.rs",
                "line": 10,
                "endLine": 20,
                "column": null
            })
        );
        assert_eq!(
            serde_json::to_value(TerminalLinkResult::Ignored).expect("serialize"),
            serde_json::json!({ "kind": "ignored" })
        );
        assert_eq!(
            serde_json::to_value(TerminalLinkResult::External).expect("serialize"),
            serde_json::json!({ "kind": "external" })
        );
    }
}
