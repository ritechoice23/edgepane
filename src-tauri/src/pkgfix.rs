//! Recovery for failed package-manager jobs and for broken repositories.
//!
//! When an install or upgrade job fails, the UI sends its log to `job_diagnose`, which recognises the
//! well-known package-manager failures (a repository that renamed itself, a held lock, an interrupted
//! dpkg, a repository that went away, ...) and returns the fixes that apply. `repos_check` does the same for
//! the Repositories screen by refreshing the package lists and reading what the package manager says.
//! `job_fix` / `job_fix_many` run the chosen fixes as one streaming job. The detection reads the package
//! manager's own messages, so it is not tied to any particular repository or software.
//!
//! Fix ids map to fixed scripts; nothing from the log is ever placed in a shell command.

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::commands::{conn, AppState, Res};
use crate::ssh::Conn;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Fix {
    pub id: String,
    pub title: String,
    pub detail: String,
    /// Repository address for `disable-repo`; the other fixes need none.
    pub target: Option<String>,
    /// The repositories this is about (an address, or a section name on dnf), so the list can mark them.
    pub repos: Vec<String>,
}

const NO_APT_LOCK: &str = r#"locks='/var/lib/dpkg/lock-frontend /var/lib/dpkg/lock /var/lib/apt/lists/lock /var/cache/apt/archives/lock'
busy() { fuser $locks >/dev/null 2>&1 || pgrep -x 'apt|apt-get|dpkg|aptitude|unattended-upgr' >/dev/null 2>&1; }
if ! busy; then echo 'No other package process is running.'; exit 0; fi
echo 'Another package process is running (often automatic security updates). Waiting up to 5 minutes for it to finish...'
n=0
while busy && [ $n -lt 60 ]; do sleep 5; n=$((n+1)); done
if busy; then echo 'It is still running. Try again in a few minutes.' >&2; exit 1; fi
echo 'The package system is free.'"#;

/// The script behind a fix id, or `None` for an id that is not a plain script (or not known at all).
fn fix_script(id: &str) -> Option<&'static str> {
    Some(match id {
        "apt-accept-release-change" => "export DEBIAN_FRONTEND=noninteractive; apt-get update --allow-releaseinfo-change",
        "apt-wait-for-lock" => NO_APT_LOCK,
        "dpkg-configure" => "export DEBIAN_FRONTEND=noninteractive; dpkg --configure -a --force-confold",
        "apt-fix-broken" => "export DEBIAN_FRONTEND=noninteractive; apt-get install -f -y -o Dpkg::Options::=--force-confold",
        "apt-reset-lists" => "export DEBIAN_FRONTEND=noninteractive; rm -rf /var/lib/apt/lists/* && apt-get clean && apt-get update",
        "dnf-clean" => "PM=$(command -v dnf || command -v yum); $PM clean all && $PM makecache",
        _ => return None,
    })
}

fn host(uri: &str) -> &str {
    uri.split("://").nth(1).unwrap_or(uri).split('/').next().unwrap_or(uri)
}

/// `Repository 'URL SUITE InRelease' changed its 'Label' value from 'A' to 'B'` -> (url, field, from, to).
fn release_change(line: &str) -> Option<(String, String, String, String)> {
    let rest = line.split_once("Repository '")?.1;
    let (repo, rest) = rest.split_once("' changed its '")?;
    let (field, rest) = rest.split_once("' value from '")?;
    let (from, rest) = rest.split_once("' to '")?;
    let to = rest.trim_end().trim_end_matches('\'');
    let url = repo.split_whitespace().next()?;
    Some((url.into(), field.into(), from.into(), to.into()))
}

/// `The repository 'URL SUITE Release' ...` -> URL, when the line says apt cannot use that repository.
fn unusable_repo(line: &str) -> Option<&str> {
    const WHY: [&str; 4] = ["does not have a Release file", "no longer has a Release file", "is not signed", "is no longer signed"];
    if !WHY.iter().any(|w| line.contains(w)) {
        return None;
    }
    line.split_once("The repository '")?.1.split_whitespace().next().filter(|u| u.contains("://"))
}

/// The fixes that apply to a failed job's log, most likely cause first.
pub fn diagnose(log: &str) -> Vec<Fix> {
    // Only the tail matters, and the log can be long.
    let log = if log.len() > 200_000 { &log[log.ceil_char_boundary(log.len() - 200_000)..] } else { log };
    let mut out: Vec<Fix> = Vec::new();
    let mut push = |id: &str, title: &str, detail: String, target: Option<String>, repos: Vec<String>| {
        if !out.iter().any(|f| f.id == id && f.target == target) {
            out.push(Fix { id: id.into(), title: title.into(), detail, target, repos });
        }
    };

    if log.contains("Could not get lock /var/") || log.contains("Unable to acquire the dpkg") || log.contains("Waiting for cache lock") {
        let who = log.split_once("held by process ").map(|(_, r)| r.lines().next().unwrap_or("").trim().trim_end_matches('.').to_string()).filter(|s| !s.is_empty());
        let by = who.map(|w| format!(" It is held by process {w}.")).unwrap_or_default();
        push(
            "apt-wait-for-lock",
            "Wait for the other package process to finish",
            format!("Another package process (usually automatic security updates) is using the package system.{by} EdgePane waits up to 5 minutes for it to finish, then tries again."),
            None,
            vec![],
        );
    }
    if log.contains("dpkg was interrupted") || log.contains("dpkg --configure -a") {
        push(
            "dpkg-configure",
            "Finish the interrupted package setup",
            "An earlier install or upgrade was cut off part-way. This runs dpkg --configure -a to complete it.".into(),
            None,
            vec![],
        );
    }
    if log.contains("--fix-broken install") || log.contains("apt-get -f install") || log.contains("Unmet dependencies") {
        push(
            "apt-fix-broken",
            "Repair broken package dependencies",
            "Some installed packages are missing dependencies. This runs apt-get install -f to repair them.".into(),
            None,
            vec![],
        );
    }

    let changes: Vec<_> = log.lines().filter_map(release_change).collect();
    if !changes.is_empty() {
        let mut seen: Vec<String> = Vec::new();
        let mut repos: Vec<String> = Vec::new();
        let mut lines: Vec<String> = Vec::new();
        for (u, f, from, to) in &changes {
            if seen.contains(&format!("{u} {f}")) {
                continue;
            }
            seen.push(format!("{u} {f}"));
            if !repos.contains(u) {
                repos.push(u.clone());
            }
            lines.push(format!("{} changed its {f} from \"{from}\" to \"{to}\"", host(u)));
        }
        push(
            "apt-accept-release-change",
            "Accept the repository's changed details",
            format!("{}. apt stops until you confirm a change like this. It is a one-time confirmation and the repository stays enabled.", lines.join("; ")),
            None,
            repos,
        );
    }

    if log.contains("Hash Sum mismatch") || log.contains("File has unexpected size") {
        push(
            "apt-reset-lists",
            "Clear the downloaded package lists and fetch them again",
            "The package lists on the server are damaged or out of step with the mirror. This deletes the cached lists and downloads fresh ones.".into(),
            None,
            vec![],
        );
    }

    let missing_key = log.contains("NO_PUBKEY") || log.contains("public key is not available");
    for url in log.lines().filter_map(unusable_repo) {
        let why = if missing_key { "its signing key is not installed or it is not signed" } else { "it has no usable Release file (it may have been moved or shut down)" };
        push(
            "disable-repo",
            &format!("Turn off the {} repository", host(url)),
            format!("apt cannot use {url}: {why}. Turning it off lets installs and updates continue. Nothing is deleted, and you can turn it back on under Updates, Repositories."),
            Some(url.to_string()),
            vec![url.to_string()],
        );
    }

    if log.contains("Failed to download metadata for repo") || log.contains("Cannot download repomd.xml") || log.contains("Failed to synchronize cache for repo") {
        let repo = log.split_once("repo '").and_then(|(_, r)| r.split_once('\'')).map(|(r, _)| r.to_string());
        let label = repo.as_deref().map(|r| format!(" ({r})")).unwrap_or_default();
        push(
            "dnf-clean",
            "Clear the cached repository data",
            format!("The repository data{label} could not be downloaded or is out of date. This clears the cache and downloads it again."),
            None,
            repo.into_iter().collect(),
        );
    }
    out
}

#[tauri::command]
pub fn job_diagnose(text: String) -> Vec<Fix> {
    diagnose(&text)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoCheck {
    /// The package manager refreshed every repository without complaint.
    pub ok: bool,
    pub fixes: Vec<Fix>,
    /// What the package manager printed (the end of it), for when it complained about something not recognised.
    pub output: String,
    /// Unix seconds.
    pub checked_at: u64,
}

/// Refresh the package lists and report what is wrong with the repositories, and what would fix it.
/// This is the same refresh "Check now" does, so it changes nothing beyond the downloaded lists.
#[tauri::command]
pub async fn repos_check(state: State<'_, AppState>, id: String) -> Res<RepoCheck> {
    let c = conn(&state, &id)?;
    let pm = crate::admin::detect_pm(&c).await?;
    let cmd = match pm.as_str() {
        "apt-get" => "export DEBIAN_FRONTEND=noninteractive; apt-get update 2>&1",
        "dnf" | "yum" => "$(command -v dnf || command -v yum) makecache 2>&1",
        _ => return Ok(RepoCheck { ok: true, fixes: vec![], output: String::new(), checked_at: now() }),
    };
    let o = c.run(cmd, true, None).await?;
    let log = format!("{}{}", o.stdout, o.stderr);
    // A password prompt or a missing sudo right is not a repository problem.
    if o.code != Some(0) && log.trim().is_empty() {
        return Err(crate::admin::fail_text(&o));
    }
    let fixes = diagnose(&log);
    let tail: String = {
        let t = log.trim();
        let skip = t.len().saturating_sub(4000);
        t[t.ceil_char_boundary(skip)..].to_string()
    };
    Ok(RepoCheck { ok: o.code == Some(0) && fixes.is_empty(), fixes, output: tail, checked_at: now() })
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[derive(Deserialize, Clone)]
pub struct FixRef {
    pub id: String,
    pub target: Option<String>,
}

/// A fix that can be run: a known script, or turning off a repository whose address looks like one.
fn check_ref(f: &FixRef) -> Res<()> {
    if f.id == "disable-repo" {
        return match &f.target {
            Some(t) if t.contains("://") && !t.contains(char::is_whitespace) => Ok(()),
            _ => Err("Missing repository address".into()),
        };
    }
    fix_script(&f.id).map(|_| ()).ok_or_else(|| "Unknown fix".into())
}

/// Run one fix, streaming its output without ending the job. Returns (exit code, error).
async fn run_fix(app: &AppHandle, c: &Conn, job: &str, f: &FixRef) -> (i64, Option<String>) {
    if f.id == "disable-repo" {
        let uri = f.target.clone().unwrap_or_default();
        let say = |data: String| {
            let _ = app.emit("job-output", json!({ "job": job, "stream": "out", "data": data }));
        };
        say(format!("$ turn off repository {uri}\n"));
        return match crate::admin::disable_repos_for(c, &uri).await {
            Ok(files) => {
                say(format!("Turned off in {}.\n", files.join(", ")));
                (0, None)
            }
            Err(e) => (1, Some(e)),
        };
    }
    match fix_script(&f.id) {
        Some(script) => c.stream_job(app, job, script, true).await,
        None => (1, Some("Unknown fix".into())),
    }
}

/// Run one of the fixes `job_diagnose` offered, streaming it like any other job.
#[tauri::command]
pub async fn job_fix(app: AppHandle, state: State<'_, AppState>, id: String, job: String, fix: String, target: Option<String>) -> Res<()> {
    job_fix_many(app, state, id, job, vec![FixRef { id: fix, target }]).await
}

/// Run several fixes in order as one job with one log. It stops at the first one that fails.
#[tauri::command]
pub async fn job_fix_many(app: AppHandle, state: State<'_, AppState>, id: String, job: String, fixes: Vec<FixRef>) -> Res<()> {
    if fixes.is_empty() {
        return Err("Nothing to fix".into());
    }
    fixes.iter().try_for_each(check_ref)?;
    let c = conn(&state, &id)?;
    tokio::spawn(async move {
        let (mut code, mut error) = (0, None);
        let many = fixes.len() > 1;
        for (n, f) in fixes.iter().enumerate() {
            if many {
                let _ = app.emit("job-output", json!({ "job": job, "stream": "out", "data": format!("\n== Fix {} of {} ==\n", n + 1, fixes.len()) }));
            }
            (code, error) = run_fix(&app, &c, &job, f).await;
            if code != 0 {
                break;
            }
        }
        let _ = app.emit("job-done", json!({ "job": job, "code": code, "error": error }));
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PPA_LOG: &str = "Hit:1 http://security.ubuntu.com/ubuntu noble-security InRelease\nGet:8 https://ppa.launchpadcontent.net/ondrej/php/ubuntu noble InRelease [24.3 kB]\nReading package lists...\nE: Repository 'https://ppa.launchpadcontent.net/ondrej/php/ubuntu noble InRelease' changed its 'Label' value from 'PPA for PHP' to 'PPA for PHP (deprecated)'\n";

    fn ids(log: &str) -> Vec<String> {
        diagnose(log).into_iter().map(|f| f.id).collect()
    }

    #[test]
    fn repository_renamed_itself() {
        let f = diagnose(PPA_LOG);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].id, "apt-accept-release-change");
        assert_eq!(f[0].repos, ["https://ppa.launchpadcontent.net/ondrej/php/ubuntu"]);
        assert!(f[0].detail.contains("ppa.launchpadcontent.net changed its Label from \"PPA for PHP\" to \"PPA for PHP (deprecated)\""), "{}", f[0].detail);
        // another repository is just as recognisable, and two of them are one fix
        let two = format!("{PPA_LOG}E: Repository 'https://dl.example.com/apt stable InRelease' changed its 'Suite' value from 'stable' to 'oldstable'\n");
        let f = diagnose(&two);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].repos.len(), 2);
        assert!(f[0].detail.contains("dl.example.com changed its Suite"));
    }

    #[test]
    fn locks_interrupted_dpkg_and_broken_dependencies() {
        let lock = "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 2231 (unattended-upgr)\nE: Unable to acquire the dpkg frontend lock (/var/lib/dpkg/lock-frontend), is another process using it?";
        let f = diagnose(lock);
        assert_eq!(f[0].id, "apt-wait-for-lock");
        assert!(f[0].detail.contains("2231 (unattended-upgr)"));
        assert_eq!(ids("E: dpkg was interrupted, you must manually run 'dpkg --configure -a' to correct the problem."), ["dpkg-configure"]);
        assert_eq!(ids("E: Unmet dependencies. Try 'apt --fix-broken install' with no packages (or specify a solution)."), ["apt-fix-broken"]);
        assert_eq!(ids("E: Failed to fetch http://x/y  Hash Sum mismatch"), ["apt-reset-lists"]);
    }

    #[test]
    fn repository_that_went_away_can_be_turned_off() {
        let log = "Err:4 https://old.example.com/apt focal Release\n  404  Not Found [IP: 1.2.3.4 443]\nE: The repository 'https://old.example.com/apt focal Release' does not have a Release file.\nE: The repository 'https://old.example.com/apt focal Release' does not have a Release file.\nW: GPG error: https://k.example.com/apt stable InRelease: The following signatures couldn't be verified because the public key is not available: NO_PUBKEY ABCDEF\nE: The repository 'https://k.example.com/apt stable InRelease' is not signed.\n";
        let f = diagnose(log);
        assert_eq!(f.len(), 2, "the repeated line is one fix");
        assert!(f.iter().all(|x| x.id == "disable-repo"));
        assert_eq!(f[0].target.as_deref(), Some("https://old.example.com/apt"));
        assert_eq!(f[0].repos, ["https://old.example.com/apt"]);
        assert_eq!(f[1].target.as_deref(), Some("https://k.example.com/apt"));
        assert!(f[1].detail.contains("signing key"));
    }

    #[test]
    fn dnf_metadata_and_clean_runs() {
        let f = diagnose("Error: Failed to download metadata for repo 'epel': Cannot download repomd.xml");
        assert_eq!(f[0].id, "dnf-clean");
        assert!(f[0].detail.contains("(epel)"));
        assert_eq!(f[0].repos, ["epel"]);
        assert!(diagnose("Reading package lists... Done\nE: Unable to locate package nope").is_empty());
        assert!(diagnose("").is_empty());
    }

    #[test]
    fn every_fix_the_diagnosis_can_return_has_a_script_or_a_handler() {
        let all = [PPA_LOG, "Could not get lock /var/x", "dpkg was interrupted", "Unmet dependencies", "Hash Sum mismatch", "Cannot download repomd.xml"];
        for log in all {
            for f in diagnose(log) {
                assert!(fix_script(&f.id).is_some(), "{}", f.id);
            }
        }
        assert!(fix_script("disable-repo").is_none() && fix_script("rm -rf /").is_none());
    }

    #[test]
    fn only_known_fixes_can_be_run() {
        let r = |id: &str, t: Option<&str>| check_ref(&FixRef { id: id.into(), target: t.map(Into::into) });
        assert!(r("apt-accept-release-change", None).is_ok());
        assert!(r("disable-repo", Some("https://a.example.com/apt")).is_ok());
        assert!(r("disable-repo", None).is_err());
        assert!(r("disable-repo", Some("https://a.example.com/apt; reboot")).is_err());
        assert!(r("disable-repo", Some("not a url")).is_err());
        assert!(r("rm -rf /", None).is_err());
    }

    #[test]
    fn same_repo_address_ignores_case_and_trailing_slash() {
        assert!(crate::admin::same_repo_uri("https://PPA.example.com/x/", "https://ppa.example.com/x"));
        assert!(crate::admin::same_repo_uri("https://a.example.com/x https://b.example.com/y", "https://b.example.com/y/"));
        assert!(!crate::admin::same_repo_uri("https://a.example.com/x", "https://a.example.com/xy"));
        assert!(!crate::admin::same_repo_uri("https://a.example.com/x", ""));
    }
}
