use super::*;

#[derive(Serialize)]
pub struct Entry {
    name: String,
    is_dir: bool,
    is_link: bool,
    size: u64,
    mtime: i64,
    mode: String,
    owner: String,
    group: String,
}

#[derive(Serialize)]
pub struct Listing {
    path: String,
    entries: Vec<Entry>,
}

/// The command that lists one folder. When the folder cannot be opened it says why in plain words, because the
/// shell's own "can't cd" does not tell a missing folder from one this account is not allowed into.
fn list_script(path: &str, sudo: bool) -> String {
    let target = if path.is_empty() { "\"$HOME\"".to_string() } else { sq(path) };
    let ask = if sudo { "" } else { " Turn Sudo on in the top bar to look inside." };
    // Separate the canonical path and each GNU find record with NUL.
    format!(
        "T={target}; cd -- \"$T\" 2>/dev/null || {{ if [ -e \"$T\" ] && [ ! -d \"$T\" ]; then echo \"$T is a file, not a folder.\" >&2; elif [ -d \"$T\" ]; then echo \"This account is not allowed to open $T.{ask}\" >&2; else echo \"$T was not found. It may not exist, or it is inside a folder this account cannot open.{ask}\" >&2; fi; exit 1; }}; pwd -P && printf '\\0' && find . -mindepth 1 -maxdepth 1 -printf '%y%Y\\t%s\\t%T@\\t%m\\t%u\\t%g\\t%f\\0'"
    )
}

#[tauri::command]
pub async fn list_dir(
    state: State<'_, AppState>,
    id: String,
    path: String,
    sudo: bool,
) -> Res<Listing> {
    let c = conn(&state, &id)?;
    let out = c.run_ok_ui(&list_script(&path, sudo), sudo).await?;
    let (cwd, rest) = out.split_once('\0').ok_or("Invalid directory listing")?;
    let cwd = cwd.strip_suffix('\n').unwrap_or(cwd);
    let mut entries: Vec<Entry> = rest
        .split('\0')
        .filter(|r| !r.is_empty())
        .filter_map(|r| {
            let f: Vec<&str> = r.splitn(7, '\t').collect();
            if f.len() < 7 {
                return None;
            }
            let ty = f[0].as_bytes();
            let is_link = ty.first() == Some(&b'l');
            let eff = if is_link { ty.get(1) } else { ty.first() };
            Some(Entry {
                name: f[6].to_string(),
                is_dir: eff == Some(&b'd'),
                is_link,
                size: f[1].parse().unwrap_or(0),
                mtime: f[2].parse::<f64>().unwrap_or(0.0) as i64,
                mode: f[3].to_string(),
                owner: f[4].to_string(),
                group: f[5].to_string(),
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(Listing { path: cwd.to_string(), entries })
}

const MAX_EDIT_BYTES: usize = 2 * 1024 * 1024;

#[tauri::command]
pub async fn read_text(
    state: State<'_, AppState>,
    id: String,
    path: String,
    sudo: bool,
) -> Res<String> {
    let c = conn(&state, &id)?;
    let o = c
        .run_ui(
            &format!("head -c {} -- {}", MAX_EDIT_BYTES + 1, sq(&path)),
            sudo,
            None,
        )
        .await?;
    if o.code != Some(0) {
        return Err(o.stderr.trim().to_string());
    }
    if o.stdout.len() > MAX_EDIT_BYTES {
        return Err("File is larger than 2 MB; download it instead".into());
    }
    if o.stdout.contains('\u{FFFD}') || o.stdout.contains('\0') {
        return Err("This looks like a binary file; download it instead".into());
    }
    Ok(o.stdout)
}

#[tauri::command]
pub async fn write_text(
    state: State<'_, AppState>,
    id: String,
    path: String,
    content: String,
    sudo: bool,
) -> Res<()> {
    let c = conn(&state, &id)?;
    // Keep the version being replaced so the edit can be reviewed and undone.
    store::capture(&state, &id, "file", &path, &format!("cat -- {}", sq(&path)), sudo, "before edit").await;
    let o = c
        .run_ui(&crate::ssh::atomic_write_script(&path), sudo, Some(content.into_bytes()))
        .await?;
    if o.code == Some(0) {
        Ok(())
    } else {
        Err(o.stderr.trim().to_string())
    }
}

#[tauri::command]
pub async fn delete_path(
    state: State<'_, AppState>,
    id: String,
    path: String,
    sudo: bool,
) -> Res<()> {
    guard_path(&path)?;
    conn(&state, &id)?
        .run_ok_ui(&format!("rm -rf -- {}", sq(&path)), sudo)
        .await
        .map(|_| ())
}

#[cfg(test)]
mod list_tests {
    use super::list_script;
    use std::process::Command;

    fn run(script: &str, cwd: &std::path::Path) -> (bool, String, String) {
        let o = Command::new("sh").arg("-c").arg(script).current_dir(cwd).output().expect("sh");
        (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    // The listing itself needs GNU find (-printf), which macOS does not ship; the error paths exit before find runs.
    fn has_gnu_find(cwd: &std::path::Path) -> bool {
        run("find . -maxdepth 0 -printf x", cwd).0
    }

    #[cfg_attr(windows, ignore = "needs a POSIX sh")]
    #[test]
    fn a_folder_that_cannot_be_opened_says_why() {
        // Removed on drop, so a failed assertion below does not leave the folder behind.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("f.txt"), "x").unwrap();

        if has_gnu_find(dir) {
            let (ok, out, _) = run(&list_script("sub", false), dir);
            assert!(ok && out.contains("sub"), "{out}");
        } else {
            eprintln!("skipped the listing case: find has no -printf");
        }

        let (ok, _, err) = run(&list_script("nope", false), dir);
        assert!(!ok && err.contains("nope was not found") && err.contains("Turn Sudo on"), "{err}");

        let (ok, _, err) = run(&list_script("nope", true), dir);
        assert!(!ok && err.contains("was not found") && !err.contains("Sudo"), "{err}");

        let (ok, _, err) = run(&list_script("f.txt", false), dir);
        assert!(!ok && err.contains("is a file, not a folder"), "{err}");

        // A path is data: quotes, separators and command substitution must neither run nor change the message.
        let (ok, _, err) = run(&list_script("it's odd; $(touch pwned); `touch pwned2`", false), dir);
        assert!(!ok && err.contains("was not found"), "{err}");
        assert!(!dir.join("pwned").exists() && !dir.join("pwned2").exists(), "the path was run as a command");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_this_account_may_not_open_is_told_apart_from_a_missing_one() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let locked = dir.join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // root opens anything, so the refusal cannot be provoked there (as in the Docker acceptance run).
        let can_open = std::fs::read_dir(&locked).is_ok();
        if can_open {
            eprintln!("skipped: this account can open a mode 000 folder (running as root)");
        } else {
            let (ok, _, err) = run(&list_script("locked", false), dir);
            assert!(!ok && err.contains("not allowed to open") && err.contains("Turn Sudo on"), "{err}");
            let (ok, _, err) = run(&list_script("locked", true), dir);
            assert!(!ok && err.contains("not allowed to open") && !err.contains("Sudo"), "{err}");
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}
