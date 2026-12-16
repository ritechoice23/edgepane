use super::*;
use std::path::Path;

const CONFLICT: &str = "Destination already exists";
const TRASH: &str = ".edgepane-trash";
const STAGE: &str = "stage=$(mktemp -d -- \"$(dirname -- \"$dst\")/.edgepane-stage.XXXXXXXX\") || exit 1; trap 'rm -rf -- \"$stage\"' EXIT";

fn absolute(path: &str) -> Res<()> {
    if !path.starts_with('/') || path.split('/').any(|part| part == "." || part == ".." || part.contains('\0')) {
        return Err("Choose an absolute server path".into());
    }
    Ok(())
}

fn leaf(path: &str) -> Res<&str> {
    absolute(path)?;
    path.rsplit('/').next().filter(|name| !name.is_empty()).ok_or("Choose a file or folder".into())
}

fn collision(replace: bool) -> &'static str {
    if replace {
        "if [ -d \"$dst\" ] && [ ! -L \"$dst\" ]; then echo 'Replacing an existing folder is unsupported. Choose Keep both.' >&2; exit 1; fi"
    } else {
        "if [ -e \"$dst\" ] || [ -L \"$dst\" ]; then echo 'Destination already exists' >&2; exit 1; fi"
    }
}

fn publish(source: &str, replace: bool) -> String {
    if replace {
        format!("mv -fT -- {source} \"$dst\"")
    } else {
        format!("mv -nT -- {source} \"$dst\" && {{ if [ -e {source} ] || [ -L {source} ]; then echo '{CONFLICT}' >&2; exit 1; fi; }}")
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FileAction {
    Create { path: String, directory: bool, replace: bool },
    Copy { from: String, to: String, replace: bool },
    Move { from: String, to: String, replace: bool },
    Trash { path: String },
    Restore { from: String, to: String },
    Archive { paths: Vec<String>, to: String, replace: bool },
    Extract { from: String, to: String },
}

impl FileAction {
    fn script(&self) -> Res<String> {
        Ok(match self {
            Self::Create { path, directory, replace } => {
                leaf(path)?;
                let dst = sq(path);
                if *directory {
                    format!("dst={dst}; {}; mkdir -- \"$dst\"", collision(false))
                } else if *replace {
                    guard_path(path)?;
                    stage_file(path, 0, true, ":")
                } else {
                    format!("dst={dst}; {}; (set -C; : > \"$dst\")", collision(false))
                }
            }
            Self::Copy { from, to, replace } | Self::Move { from, to, replace } => {
                leaf(from)?;
                leaf(to)?;
                let moving = matches!(self, Self::Move { .. });
                if moving { guard_path(from)?; }
                if *replace { guard_path(to)?; }
                if from == to || to.strip_prefix(from).is_some_and(|p| p.starts_with('/')) {
                    return Err("Choose a different destination outside the source folder".into());
                }
                let guard = collision(*replace);
                let same = "if [ ! -L \"$src\" ] && [ ! -L \"$dst\" ] && [ \"$src\" -ef \"$dst\" ]; then echo 'Source and destination refer to the same item' >&2; exit 1; fi";
                let command = if moving {
                    publish("\"$src\"", *replace)
                } else {
                    format!("{STAGE}; cp -aT -- \"$src\" \"$stage/item\" && {}", publish("\"$stage/item\"", *replace))
                };
                format!("src={}; dst={}; {same}; {guard}; {command}", sq(from), sq(to))
            }
            Self::Trash { path } => {
                guard_path(path)?;
                let name = sq(leaf(path)?);
                let parent = sq(path.rsplit_once('/').unwrap().0);
                format!("p={}; trash={parent}/{TRASH}; if [ ! -e \"$trash\" ] && [ ! -L \"$trash\" ]; then mkdir -m 700 -- \"$trash\" || exit 1; fi; \
                    [ ! -L \"$trash\" ] && [ -d \"$trash\" ] && [ -O \"$trash\" ] && [ \"$(stat -c %a -- \"$trash\")\" = 700 ] || {{ echo 'Trash folder ownership or permissions are unsafe' >&2; exit 1; }}; \
                    slot=$(mktemp -d -- \"$trash/item.XXXXXXXX\") || exit 1; mv -T -- \"$p\" \"$slot\"/{name} || {{ rmdir -- \"$slot\"; exit 1; }}", sq(path))
            }
            Self::Restore { from, to } => {
                let name = leaf(from)?;
                leaf(to)?;
                guard_path(to)?;
                let (slot, _) = from.rsplit_once('/').unwrap();
                let (trash, token) = slot.rsplit_once('/').ok_or("Invalid trash entry")?;
                let (parent, _) = trash.rsplit_once('/').ok_or("Invalid trash entry")?;
                if !token.starts_with("item.") || !trash.ends_with(&format!("/{TRASH}")) || !to.starts_with(&format!("{parent}/")) || name.is_empty() {
                    return Err("Invalid trash entry".into());
                }
                format!("src={}; dst={}; {}; {} && rmdir -- {}", sq(from), sq(to), collision(false), publish("\"$src\"", false), sq(slot))
            }
            Self::Archive { paths, to, replace } => {
                let (parent, _) = to.rsplit_once('/').ok_or("Choose a destination")?;
                leaf(to)?;
                if *replace { guard_path(to)?; }
                if paths.is_empty() || paths.len() > 500 { return Err("Select between 1 and 500 items".into()); }
                let names = paths.iter().map(|p| {
                    let name = leaf(p)?;
                    if p == to || p.rsplit_once('/').unwrap().0 != parent {
                        return Err("Archive items must share the destination folder".into());
                    }
                    Ok(sq(name))
                }).collect::<Res<Vec<_>>>()?.join(" ");
                format!("dst={}; {}; {STAGE}; tar --exclude='.edgepane-trash' --exclude='.edgepane-stage.*' -czf \"$stage/item\" -C {} -- {names} && {}", sq(to), collision(*replace), sq(if parent.is_empty() { "/" } else { parent }), publish("\"$stage/item\"", *replace))
            }
            Self::Extract { from, to } => {
                leaf(from)?;
                leaf(to)?;
                format!("src={}; [ -f \"$src\" ] || {{ echo 'Choose a regular archive file' >&2; exit 1; }}; command -v python3 >/dev/null 2>&1 || {{ echo 'Python 3 is required on the server to extract archives' >&2; exit 1; }}; dst={}; {}; {STAGE}; mkdir -- \"$stage/item\" && python3 -I -c {} \"$src\" \"$stage/item\" && {}",
                    sq(from), sq(to), collision(false), sq(include_str!("extract_archive.py")), publish("\"$stage/item\"", false))
            }
        })
    }
}

#[tauri::command]
pub async fn file_action(state: State<'_, AppState>, id: String, action: FileAction, sudo: bool) -> Res<()> {
    conn(&state, &id)?.run_ok_ui(&action.script()?, sudo).await.map(|_| ())
}

#[tauri::command]
pub async fn file_search(state: State<'_, AppState>, id: String, path: String, query: String, hidden: bool, sudo: bool) -> Res<Vec<String>> {
    absolute(&path)?;
    if query.is_empty() || query.len() > 256 || query.contains('\0') { return Ok(vec![]); }
    let mut pattern = "*".to_string();
    for ch in query.chars() {
        if matches!(ch, '*' | '?' | '[' | ']' | '\\') { pattern.push('\\'); }
        pattern.push(ch);
    }
    pattern.push('*');
    let prune = if hidden { "\\( -name '.edgepane-trash' -o -name '.edgepane-stage.*' \\) -prune -o" } else { "-name '.*' -prune -o" };
    // Bound execution time on large trees and bound the number of results sent to the UI.
    let script = format!("timeout 8 find {} -xdev -mindepth 1 {prune} -iname {} -print0 | head -z -n 201", sq(&path), sq(&pattern));
    let output = conn(&state, &id)?.run_ok_ui(&script, sudo).await?;
    Ok(output.split_terminator('\0').map(str::to_owned).collect())
}

#[tauri::command]
pub async fn file_inspect(state: State<'_, AppState>, id: String, path: String, preview: bool, sudo: bool) -> Res<String> {
    const MAX_PREVIEW_BYTES: usize = 8 * 1024 * 1024;
    leaf(&path)?;
    let path = sq(&path);
    let command = if preview {
        format!("[ -f {path} ] || {{ echo 'Preview requires a regular file' >&2; exit 1; }}; head -c {} -- {path} | base64 -w0", MAX_PREVIEW_BYTES + 1)
    } else {
        format!("readlink -- {path}")
    };
    let output = conn(&state, &id)?.run_ok_ui(&command, sudo).await?;
    if preview {
        let padding = output.len() - output.trim_end_matches('=').len();
        let decoded_bytes = (output.len() / 4 * 3).saturating_sub(padding);
        if decoded_bytes > MAX_PREVIEW_BYTES { return Err("Preview is limited to 8 MiB".into()); }
    }
    Ok(output)
}

#[derive(Serialize)]
pub struct LocalEntry {
    name: String,
    is_dir: bool,
    transferable: bool,
    size: u64,
}

#[derive(Serialize)]
pub struct LocalListing {
    path: String,
    parent: Option<String>,
    entries: Vec<LocalEntry>,
}

#[tauri::command]
pub async fn local_files(path: String) -> Res<LocalListing> {
    let input = Path::new(&path);
    let path = tokio::fs::canonicalize(input).await.map_err(|e| e.to_string())?;
    // Retain the user-facing spelling on Windows, where canonicalize can add a device prefix.
    let path = if input.is_absolute() { input.to_path_buf() } else { path };
    let mut stream = tokio::fs::read_dir(&path).await.map_err(|e| e.to_string())?;
    let mut entries = vec![];
    while let Some(entry) = stream.next_entry().await.map_err(|e| e.to_string())? {
        let Some(name) = entry.file_name().into_string().ok() else { continue; };
        let Ok(meta) = entry.metadata().await else { continue; };
        entries.push(LocalEntry { name, is_dir: meta.is_dir(), transferable: meta.is_dir() || meta.is_file(), size: meta.len() });
    }
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(LocalListing {
        parent: path.parent().map(|p| p.to_string_lossy().into_owned()),
        path: path.to_string_lossy().into_owned(),
        entries,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferRequest {
    pub job: String,
    pub local: String,
    pub remote: String,
    pub upload: bool,
    pub directory: bool,
    pub replace: bool,
    pub size: u64,
}

#[tauri::command]
pub async fn file_transfer(
    state: State<'_, AppState>, app: AppHandle, id: String, request: TransferRequest, sudo: bool,
) -> Res<()> {
    use tauri::Emitter;
    leaf(&request.remote)?;
    if !Path::new(&request.local).is_absolute() { return Err("Choose an absolute local path".into()); }
    if request.upload && request.replace { guard_path(&request.remote)?; }
    let connection = conn(&state, &id)?;
    let (cancel, receiver) = tokio::sync::watch::channel(false);
    {
        let mut jobs = state.transfers.lock().unwrap();
        if jobs.contains_key(&request.job) { return Err("Transfer already running".into()); }
        jobs.insert(request.job.clone(), cancel);
    }
    let progress = |bytes, total| {
        let _ = app.emit("file-transfer-progress", serde_json::json!({ "job": request.job, "bytes": bytes, "total": total }));
    };
    let result = if request.directory {
        if request.upload {
            let script = format!("dst={}; {}; mkdir -- \"$dst\"", sq(&request.remote), collision(false));
            connection.run_ok_ui(&script, sudo).await.map(|_| ())
        } else {
            tokio::fs::create_dir(&request.local).await.map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists { CONFLICT.into() } else { e.to_string() }
            })
        }
    } else {
        connection.transfer_file(&request, sudo, receiver, progress).await
    };
    state.transfers.lock().unwrap().remove(&request.job);
    result
}

#[tauri::command]
pub fn cancel_file_transfer(state: State<'_, AppState>, job: String) {
    if let Some(cancel) = state.transfers.lock().unwrap().get(&job) {
        let _ = cancel.send(true);
    }
}

pub(crate) fn upload_check(remote: &str, replace: bool) -> String {
    format!("dst={}; {}", sq(remote), collision(replace))
}

pub(crate) fn upload_script(remote: &str, bytes: u64, replace: bool) -> String {
    stage_file(remote, bytes, replace, "cat")
}

fn stage_file(remote: &str, bytes: u64, replace: bool, writer: &str) -> String {
    // EOF can also mean the link dropped. Publish only after all bytes reach the staging file.
    let permissions = if replace {
        "if [ -f \"$dst\" ] && [ ! -L \"$dst\" ]; then chmod --reference=\"$dst\" -- \"$stage/item\" || exit 1; chown --reference=\"$dst\" -- \"$stage/item\" || exit 1; fi;"
    } else { "" };
    format!("dst={}; {STAGE}; {writer} > \"$stage/item\" && [ \"$(wc -c < \"$stage/item\")\" -eq {bytes} ] || exit 1; {}; {permissions} {}",
        sq(remote), collision(replace), publish("\"$stage/item\"", replace))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_paths_and_moving_a_folder_into_itself() {
        for path in ["../file", "/tmp/../etc/passwd", "/tmp/.", "/tmp/", "/tmp/hi\0"] {
            assert!(leaf(path).is_err(), "{path:?}");
        }
        assert!(FileAction::Move { from: "/tmp/project".into(), to: "/tmp/project/sub".into(), replace: false }.script().is_err());
        assert!(FileAction::Trash { path: "/etc/ssh".into() }.script().is_err());
        assert!(FileAction::Restore { from: "/tmp/project/other/item.x/file".into(), to: "/tmp/project/file".into() }.script().is_err());
    }

    #[cfg_attr(windows, ignore = "requires Ubuntu on WSL")]
    #[cfg_attr(target_os = "macos", ignore = "runs a script generated for Linux servers (GNU mv, chmod, stat); the Linux jobs run it")]
    #[test]
    fn linux_commands_preserve_existing_files_and_restore_trash() {
        let mut unique = [0u8; 8];
        getrandom::fill(&mut unique).unwrap();
        let root = format!("/tmp/edgepane-files-{:016x}", u64::from_ne_bytes(unique));
        let target = format!("{root}/a file's.txt");
        let copy = format!("{root}/copy.txt");
        let archive = format!("{root}/package.tar.gz");
        let extracted = format!("{root}/unpacked");
        let create = FileAction::Create { path: target.clone(), directory: false, replace: false }.script().unwrap();
        let copy_file = FileAction::Copy { from: target.clone(), to: copy.clone(), replace: false }.script().unwrap();
        let trash = FileAction::Trash { path: target.clone() }.script().unwrap();
        let make_archive = FileAction::Archive { paths: vec![copy.clone()], to: archive.clone(), replace: false }.script().unwrap();
        let extract = FileAction::Extract { from: archive, to: extracted.clone() }.script().unwrap();
        let failed_upload = upload_script(&target, 9, true);
        let success_upload = upload_script(&target, 3, true);
        let restore = FileAction::Restore { from: format!("{root}/{TRASH}/item.restore/a file's.txt"), to: target.clone() }.script().unwrap();
        let script = format!(
            "set -eu; mkdir -- {root}; trap 'rm -rf -- {root}' EXIT; printf old > {target}; \
             if ( {create} ); then exit 11; fi; [ \"$(cat -- {target})\" = old ]; \
             if printf bad | ( {failed_upload} ); then exit 12; fi; [ \"$(cat -- {target})\" = old ]; \
             printf new | ( {success_upload} ); [ \"$(cat -- {target})\" = new ]; \
             ( {copy_file} ); ( {trash} ); [ ! -e {target} ]; \
             find {root}/{TRASH} -mindepth 1 -maxdepth 1 -type d -exec mv -T -- '{{}}' {root}/{TRASH}/item.restore \\;; \
             ( {restore} ); [ \"$(cat -- {target})\" = new ]; \
             ( {make_archive} ); ( {extract} ); [ \"$(cat -- {extracted}/copy.txt)\" = new ]",
            target = sq(&target),
        );
        #[cfg(windows)]
        let output = std::process::Command::new("wsl.exe").args(["-e", "sh", "-c", &script]).output().unwrap();
        #[cfg(not(windows))]
        let output = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
        assert!(output.status.success(), "{:?}: {}", output.status, String::from_utf8_lossy(&output.stderr));
    }
}
