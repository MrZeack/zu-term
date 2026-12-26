use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use tauri::State;

use crate::config::AppPaths;

pub const HANDOFF_FILE_NAME: &str = ".handoff.md";
pub const MAX_CWDS: usize = 64;
const MAX_PATH_BYTES: usize = 4096;
const MAX_ANCESTOR_STEPS: usize = 6;
pub const MAX_DIR_ENTRIES: usize = 1000;
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
pub const CONFLICT_ERROR_PREFIX: &str = "CONFLICT:";
const BINARY_SNIFF_BYTES: usize = 8192;
const TEMP_FILE_ATTEMPTS: usize = 4;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HandoffLocation {
    pub cwd: String,
    pub handoff_path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirEntryItem {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub size: u64,
    pub hidden: bool,
    pub is_symlink: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<DirEntryItem>,
    pub truncated: bool,
    pub handoff_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub modified_ms: Option<u64>,
    pub binary: bool,
    pub truncated: bool,
    pub content: String,
}

fn validate_absolute_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() || raw.len() > MAX_PATH_BYTES || raw.chars().any(char::is_control) {
        return Err("ruta inválida".into());
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err("la ruta debe ser absoluta".into());
    }
    Ok(path.to_path_buf())
}

/// Finds `.handoff.md` in `cwd` or walks up enclosing project folders until a
/// `.git` boundary, `home`, or `MAX_ANCESTOR_STEPS` is reached.
pub fn find_handoff_for_cwd(cwd: &Path, home: &Path) -> Option<PathBuf> {
    if !cwd.is_absolute() || !cwd.is_dir() {
        return None;
    }
    let mut current = cwd.to_path_buf();
    for _ in 0..=MAX_ANCESTOR_STEPS {
        let candidate = current.join(HANDOFF_FILE_NAME);
        if candidate.is_file() {
            return Some(candidate);
        }
        // Stop walking up once we hit a git root or the user's home directory.
        if current.join(".git").exists() || current == home {
            break;
        }
        let Some(parent) = current.parent() else {
            break;
        };
        if parent == current {
            break;
        }
        current = parent.to_path_buf();
    }
    None
}

pub fn detect_handoffs(cwds: &[String], home: &Path) -> Vec<HandoffLocation> {
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for raw in cwds.iter().take(MAX_CWDS) {
        if raw.is_empty() || raw.len() > MAX_PATH_BYTES || !seen.insert(raw.as_str()) {
            continue;
        }
        let path = Path::new(raw);
        if let Some(handoff) = find_handoff_for_cwd(path, home) {
            found.push(HandoffLocation {
                cwd: raw.clone(),
                handoff_path: handoff.to_string_lossy().into_owned(),
            });
        }
    }
    found
}

// DEFERRED(D-2)
pub fn list_directory(
    raw_path: &str,
    show_hidden: bool,
    home: &Path,
) -> Result<DirectoryListing, String> {
    let requested = validate_absolute_path(raw_path)?;
    let canonical =
        requested.canonicalize().map_err(|e| format!("no se pudo abrir la carpeta: {e}"))?;
    if !canonical.is_dir() {
        return Err("la ruta no es una carpeta".into());
    }

    let read_dir =
        fs::read_dir(&canonical).map_err(|e| format!("no se pudo leer la carpeta: {e}"))?;
    let mut entries = Vec::new();
    let mut truncated = false;

    for item in read_dir {
        let Ok(entry) = item else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        let hidden = name.starts_with('.');
        if hidden && !show_hidden {
            continue;
        }
        let entry_path = entry.path();
        let Ok(sym_meta) = fs::symlink_metadata(&entry_path) else {
            continue;
        };
        let is_symlink = sym_meta.file_type().is_symlink();
        let (kind, size) = if is_symlink {
            match fs::metadata(&entry_path) {
                Ok(target) if target.is_dir() => ("dir", 0),
                Ok(target) if target.is_file() => ("file", target.len()),
                _ => ("symlink", 0),
            }
        } else if sym_meta.is_dir() {
            ("dir", 0)
        } else if sym_meta.is_file() {
            ("file", sym_meta.len())
        } else {
            continue;
        };

        entries.push(DirEntryItem {
            name,
            path: entry_path.to_string_lossy().into_owned(),
            kind: kind.to_string(),
            size,
            hidden,
            is_symlink,
        });
    }

    entries.sort_by(|a, b| {
        let a_is_dir = a.kind == "dir";
        let b_is_dir = b.kind == "dir";
        b_is_dir
            .cmp(&a_is_dir)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    if entries.len() > MAX_DIR_ENTRIES {
        entries.truncate(MAX_DIR_ENTRIES);
        truncated = true;
    }

    let parent = canonical
        .parent()
        .filter(|p| *p != canonical.as_path())
        .map(|p| p.to_string_lossy().into_owned());
    let handoff_path =
        find_handoff_for_cwd(&canonical, home).map(|p| p.to_string_lossy().into_owned());

    Ok(DirectoryListing {
        path: canonical.to_string_lossy().into_owned(),
        parent,
        entries,
        truncated,
        handoff_path,
    })
}

fn looks_binary(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(BINARY_SNIFF_BYTES)];
    sample.contains(&0)
}

/// Returns `true` only for regular UTF-8 text files within `MAX_FILE_BYTES`
/// that contain no null bytes, matching what the built-in editor can load and save.
pub(crate) fn is_editable_text_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES as u64 {
        return false;
    }
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut bytes = Vec::new();
    if file.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes).is_err() {
        return false;
    }
    bytes.len() <= MAX_FILE_BYTES && !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok()
}

/// Decodes UTF-8 bytes safely, trimming up to 3 trailing bytes if truncation
/// landed mid-character. Returns `None` if the stream is genuinely non-UTF-8.
fn decode_utf8_possibly_truncated(bytes: &[u8], truncated: bool) -> Option<String> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_owned());
    }
    if truncated {
        let mut end = bytes.len();
        for _ in 0..3 {
            if end == 0 {
                break;
            }
            end -= 1;
            if let Ok(text) = std::str::from_utf8(&bytes[..end]) {
                return Some(text.to_owned());
            }
        }
    }
    None
}

fn file_modified_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

pub fn read_file_preview(raw_path: &str) -> Result<FileContent, String> {
    let requested = validate_absolute_path(raw_path)?;
    let canonical =
        requested.canonicalize().map_err(|e| format!("no se pudo abrir el archivo: {e}"))?;
    let meta =
        fs::metadata(&canonical).map_err(|e| format!("no se pudo inspeccionar el archivo: {e}"))?;
    // Reject directories, FIFOs, sockets, and device nodes so reading can never block.
    if !meta.is_file() {
        return Err("la ruta no es un archivo regular".into());
    }

    let file = File::open(&canonical).map_err(|e| format!("no se pudo leer el archivo: {e}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("error al leer el archivo: {e}"))?;

    let truncated = bytes.len() > MAX_FILE_BYTES;
    if truncated {
        bytes.truncate(MAX_FILE_BYTES);
    }

    let name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| canonical.to_string_lossy().into_owned());
    let modified_ms = file_modified_ms(&meta);

    if looks_binary(&bytes) {
        return Ok(FileContent {
            path: canonical.to_string_lossy().into_owned(),
            name,
            size: meta.len(),
            modified_ms,
            binary: true,
            truncated: false,
            content: String::new(),
        });
    }

    match decode_utf8_possibly_truncated(&bytes, truncated) {
        Some(content) => Ok(FileContent {
            path: canonical.to_string_lossy().into_owned(),
            name,
            size: meta.len(),
            modified_ms,
            binary: false,
            truncated,
            content,
        }),
        None => Ok(FileContent {
            path: canonical.to_string_lossy().into_owned(),
            name,
            size: meta.len(),
            modified_ms,
            binary: true,
            truncated: false,
            content: String::new(),
        }),
    }
}

/// Creates a new temp file next to the edited one, with a random name and
/// `create_new` (O_EXCL), so a planted file or symlink is never opened.
fn create_temp_file(parent: &Path, file_name: &str) -> Result<(PathBuf, File), String> {
    for _ in 0..TEMP_FILE_ATTEMPTS {
        let mut raw = [0_u8; 8];
        getrandom::fill(&mut raw).map_err(|e| format!("rng error: {e}"))?;
        let suffix: String = raw.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = parent.join(format!(".{file_name}.zu-tmp.{suffix}"));
        match File::options().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("no se pudo crear el archivo temporal: {err}")),
        }
    }
    Err("no se pudo crear el archivo temporal".into())
}

pub fn write_file_content(
    raw_path: &str,
    content: &str,
    expected_modified_ms: Option<u64>,
    expected_size: Option<u64>,
) -> Result<FileContent, String> {
    let requested = validate_absolute_path(raw_path)?;
    if content.len() > MAX_FILE_BYTES {
        return Err("el archivo supera el límite de 1 MB para guardar".into());
    }
    if content.as_bytes().contains(&0) {
        return Err("el contenido contiene bytes nulos (archivo binario)".into());
    }

    let canonical =
        requested.canonicalize().map_err(|e| format!("no se pudo ubicar el archivo: {e}"))?;
    let meta =
        fs::metadata(&canonical).map_err(|e| format!("no se pudo inspeccionar el archivo: {e}"))?;
    if !meta.is_file() {
        return Err("la ruta no es un archivo regular".into());
    }

    let current_modified_ms = file_modified_ms(&meta);
    let mtime_changed =
        expected_modified_ms.is_some_and(|expected| current_modified_ms != Some(expected));
    let size_changed = expected_size.is_some_and(|expected| meta.len() != expected);
    if mtime_changed || size_changed {
        return Err(format!(
            "{CONFLICT_ERROR_PREFIX}El archivo cambió en disco mientras lo editabas."
        ));
    }

    let Some(parent) = canonical.parent() else {
        return Err("carpeta padre inválida".into());
    };
    let file_name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let (temp_path, mut temp) = create_temp_file(parent, &file_name)?;
    let written = temp
        .write_all(content.as_bytes())
        // Set on the open handle: the path is never followed again.
        .and_then(|()| temp.set_permissions(meta.permissions()))
        .and_then(|()| temp.sync_all());
    drop(temp);
    if let Err(err) = written {
        let _ = fs::remove_file(&temp_path);
        return Err(format!("no se pudo escribir el archivo temporal: {err}"));
    }
    if let Err(err) = fs::rename(&temp_path, &canonical) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!("no se pudo guardar el archivo: {err}"));
    }

    read_file_preview(&canonical.to_string_lossy())
}

#[tauri::command]
pub async fn fs_detect_handoffs(
    paths: State<'_, AppPaths>,
    cwds: Vec<String>,
) -> Result<Vec<HandoffLocation>, String> {
    let home = paths.home.clone();
    tauri::async_runtime::spawn_blocking(move || detect_handoffs(&cwds, &home))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn fs_list_dir(
    paths: State<'_, AppPaths>,
    path: String,
    show_hidden: bool,
) -> Result<DirectoryListing, String> {
    let home = paths.home.clone();
    tauri::async_runtime::spawn_blocking(move || list_directory(&path, show_hidden, &home))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_read_file(path: String) -> Result<FileContent, String> {
    tauri::async_runtime::spawn_blocking(move || read_file_preview(&path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_write_file(
    path: String,
    content: String,
    expected_modified_ms: Option<u64>,
    expected_size: Option<u64>,
) -> Result<FileContent, String> {
    tauri::async_runtime::spawn_blocking(move || {
        write_file_content(&path, &content, expected_modified_ms, expected_size)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_dir;

    #[test]
    fn detects_handoff_in_current_folder_and_enclosing_git_root() {
        let root = test_dir("handoff-detect");
        let repo = root.join("repo");
        let nested = repo.join("apps/web/src");
        let outside = root.join("other");
        fs::create_dir_all(repo.join(".git")).expect("git");
        fs::create_dir_all(&nested).expect("nested");
        fs::create_dir_all(&outside).expect("outside");
        let handoff = repo.join(HANDOFF_FILE_NAME);
        fs::write(&handoff, "# Handoff · repo\n").expect("handoff");

        assert_eq!(find_handoff_for_cwd(&repo, &root), Some(handoff.clone()));
        assert_eq!(find_handoff_for_cwd(&nested, &root), Some(handoff.clone()));
        assert_eq!(find_handoff_for_cwd(&outside, &root), None);

        let detected = detect_handoffs(
            &[
                nested.to_string_lossy().into_owned(),
                outside.to_string_lossy().into_owned(),
                nested.to_string_lossy().into_owned(),
            ],
            &root,
        );
        assert_eq!(detected.len(), 1);
        assert_eq!(detected[0].handoff_path, handoff.to_string_lossy());

        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn lists_directories_sorted_folders_first_and_filters_hidden() {
        let dir = test_dir("list-dir");
        fs::create_dir_all(dir.join("zebra")).expect("zebra");
        fs::create_dir_all(dir.join("Alpha")).expect("alpha");
        fs::create_dir_all(dir.join(".hidden-dir")).expect("hidden dir");
        fs::write(dir.join("b.txt"), "hello").expect("b");
        fs::write(dir.join("a.md"), "# hi").expect("a");
        fs::write(dir.join(".handoff.md"), "# handoff").expect("handoff");

        let visible = list_directory(dir.to_str().unwrap(), false, &dir).expect("visible");
        let visible_names: Vec<&str> = visible.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(visible_names, vec!["Alpha", "zebra", "a.md", "b.txt"]);
        assert!(visible.handoff_path.as_deref().is_some_and(|p| p.ends_with(".handoff.md")));

        let all = list_directory(dir.to_str().unwrap(), true, &dir).expect("all");
        let all_names: Vec<&str> = all.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            all_names,
            vec![".hidden-dir", "Alpha", "zebra", ".handoff.md", "a.md", "b.txt"]
        );

        assert!(list_directory("relative/path", false, &dir).is_err());
        assert!(list_directory(dir.join("a.md").to_str().unwrap(), false, &dir).is_err());

        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn reads_utf8_files_detects_binary_and_caps_large_files() {
        let dir = test_dir("read-file");
        fs::create_dir_all(&dir).expect("dir");

        let md = dir.join("README.md");
        fs::write(&md, "# Hola ñ\n").expect("md");
        let loaded = read_file_preview(md.to_str().unwrap()).expect("read md");
        assert!(!loaded.binary);
        assert!(!loaded.truncated);
        assert_eq!(loaded.name, "README.md");
        assert_eq!(loaded.content, "# Hola ñ\n");

        let bin = dir.join("image.bin");
        fs::write(&bin, [0x89, 0x50, 0x4e, 0x47, 0x00, 0x01, 0x02]).expect("bin");
        let loaded_bin = read_file_preview(bin.to_str().unwrap()).expect("read bin");
        assert!(loaded_bin.binary);
        assert!(loaded_bin.content.is_empty());

        // Oversized UTF-8 file with multibyte char straddling the 1 MiB boundary.
        let big = dir.join("big.txt");
        let mut payload = vec![b'a'; MAX_FILE_BYTES - 1];
        payload.extend_from_slice("ñññ".as_bytes());
        fs::write(&big, &payload).expect("big");
        let loaded_big = read_file_preview(big.to_str().unwrap()).expect("read big");
        assert!(!loaded_big.binary);
        assert!(loaded_big.truncated);
        assert_eq!(loaded_big.content.len(), MAX_FILE_BYTES - 1);

        assert!(read_file_preview(dir.to_str().unwrap()).is_err());

        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn save_never_writes_through_a_planted_temp_symlink() {
        let dir = test_dir("write-symlink");
        let outside = test_dir("write-symlink-target");
        fs::create_dir_all(&dir).expect("dir");
        fs::create_dir_all(&outside).expect("outside");
        let target = outside.join("zshrc");
        fs::write(&target, "original\n").expect("target");
        let file = dir.join("notes.md");
        fs::write(&file, "antes\n").expect("seed");
        let planted = dir.join(format!(".notes.md.zu-tmp.{}", std::process::id()));
        std::os::unix::fs::symlink(&target, &planted).expect("symlink");

        write_file_content(file.to_str().unwrap(), "después\n", None, None).expect("write ok");

        assert_eq!(fs::read_to_string(&target).unwrap(), "original\n", "wrote through the link");
        assert_eq!(fs::read_to_string(&file).unwrap(), "después\n");
        assert!(!fs::symlink_metadata(&file).unwrap().file_type().is_symlink());
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn writes_utf8_files_atomically_preserving_permissions_and_rejects_unsafe_inputs() {
        let dir = test_dir("write-file");
        fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("notes.md");
        fs::write(&file, "antes\n").expect("seed");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("chmod");
        }

        let loaded = read_file_preview(file.to_str().unwrap()).expect("read ok");
        let updated = write_file_content(
            file.to_str().unwrap(),
            "# Después\nLínea 2\n",
            loaded.modified_ms,
            Some(loaded.size),
        )
        .expect("write ok");
        assert_eq!(updated.content, "# Después\nLínea 2\n");
        assert_eq!(updated.size, "# Después\nLínea 2\n".len() as u64);
        assert!(!updated.binary);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&file).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        assert!(write_file_content("relative.txt", "x", None, None).is_err());
        assert!(write_file_content(dir.to_str().unwrap(), "x", None, None).is_err());
        assert!(
            write_file_content(dir.join("missing.txt").to_str().unwrap(), "x", None, None).is_err()
        );
        assert!(write_file_content(file.to_str().unwrap(), "bad\0byte", None, None).is_err());
        let too_big = "a".repeat(MAX_FILE_BYTES + 1);
        assert!(write_file_content(file.to_str().unwrap(), &too_big, None, None).is_err());

        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn detects_external_changes_before_overwriting_and_allows_force_save() {
        let dir = test_dir("write-file-conflict");
        fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("notes.md");
        fs::write(&file, "v1\n").expect("seed");

        let loaded = read_file_preview(file.to_str().unwrap()).expect("read ok");
        // External writer modifies size (and content).
        fs::write(&file, "modificado por agente\n").expect("external write");

        let conflict = write_file_content(
            file.to_str().unwrap(),
            "mi borrador\n",
            loaded.modified_ms,
            Some(loaded.size),
        )
        .expect_err("size conflict");
        assert!(conflict.starts_with(CONFLICT_ERROR_PREFIX), "{conflict}");
        assert_eq!(fs::read_to_string(&file).expect("read"), "modificado por agente\n");

        // Same size, stale mtime must also conflict.
        let current = read_file_preview(file.to_str().unwrap()).expect("read current");
        let stale_mtime = current.modified_ms.map(|m| m.saturating_sub(5000));
        let mtime_conflict = write_file_content(
            file.to_str().unwrap(),
            "otro borrador\n",
            stale_mtime,
            Some(current.size),
        )
        .expect_err("mtime conflict");
        assert!(mtime_conflict.starts_with(CONFLICT_ERROR_PREFIX), "{mtime_conflict}");
        assert_eq!(fs::read_to_string(&file).expect("read"), "modificado por agente\n");

        // Force save omits expectations and succeeds.
        let forced = write_file_content(file.to_str().unwrap(), "forzado\n", None, None)
            .expect("force write");
        assert_eq!(forced.content, "forzado\n");

        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn identifies_editable_utf8_text_files_within_size_limit() {
        let dir = test_dir("editable-text-file");
        fs::create_dir_all(&dir).expect("dir");

        let empty = dir.join("empty.txt");
        fs::write(&empty, "").expect("empty");
        assert!(is_editable_text_file(&empty));

        let script = dir.join("deploy.sh");
        fs::write(&script, "#!/bin/sh\necho hola\n").expect("script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        assert!(is_editable_text_file(&script));

        let binary = dir.join("app.bin");
        fs::write(&binary, [0x7f, 0x45, 0x4c, 0x46, 0x00]).expect("binary");
        assert!(!is_editable_text_file(&binary));

        let late_null = dir.join("late-null.txt");
        let mut with_late_null = vec![b'a'; BINARY_SNIFF_BYTES + 16];
        with_late_null.push(0);
        fs::write(&late_null, &with_late_null).expect("late null");
        assert!(!is_editable_text_file(&late_null));

        let invalid_utf8 = dir.join("latin1.txt");
        fs::write(&invalid_utf8, [0xff, 0xfe, 0xfd]).expect("invalid utf8");
        assert!(!is_editable_text_file(&invalid_utf8));

        let oversized = dir.join("big.txt");
        fs::write(&oversized, vec![b'a'; MAX_FILE_BYTES + 1]).expect("oversized");
        assert!(!is_editable_text_file(&oversized));

        assert!(!is_editable_text_file(&dir));
        assert!(!is_editable_text_file(&dir.join("missing.txt")));

        fs::remove_dir_all(dir).expect("cleanup");
    }
}
