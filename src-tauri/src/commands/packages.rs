use super::*;
use tauri::{Emitter, Manager};

// The package list lives in catalog.json (embedded below; a copy in the data folder overrides it).
const BUILTIN_CATALOG: &str = include_str!("../../catalog.json");

fn pm_index(pm: &str) -> Option<usize> {
    match pm {
        "apt-get" => Some(0),
        "dnf" | "yum" => Some(1),
        "pacman" => Some(2),
        "apk" => Some(3),
        "zypper" => Some(4),
        _ => None,
    }
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Pkgs {
    apt: String,
    dnf: String,
    pacman: String,
    apk: String,
    zypper: String,
}

impl Pkgs {
    fn get(&self, idx: usize) -> &str {
        [&self.apt, &self.dnf, &self.pacman, &self.apk, &self.zypper][idx]
    }
}

#[derive(Deserialize, Clone)]
struct VariantDef {
    label: String,
    #[serde(default)]
    pkgs: Pkgs,
}

#[derive(Deserialize, Clone)]
struct AppDef {
    id: String,
    label: String,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    cat: String,
    /// Id of the app this is an add-on of (PHP extensions); shown inside that app, not as its own card.
    #[serde(default)]
    parent: String,
    #[serde(default)]
    pkgs: Pkgs,
    /// Installable versions of the same software (PHP 8.1, 8.2, ...), each with its own package.
    #[serde(default)]
    variants: Vec<VariantDef>,
}

#[derive(Deserialize)]
struct CatalogFile {
    #[serde(default)]
    revision: String,
    apps: Vec<AppDef>,
}

/// Package names end up in shell scripts, so a catalog is only accepted when every name is a plain
/// package name. Anything else (a typo, or something hostile in a hand-edited file) rejects the file.
fn catalog_valid(f: &CatalogFile) -> bool {
    let ok = |p: &Pkgs| [&p.apt, &p.dnf, &p.pacman, &p.apk, &p.zypper].iter().all(|n| n.is_empty() || safe_name(n));
    !f.apps.is_empty() && f.apps.iter().all(|a| !a.id.is_empty() && ok(&a.pkgs) && a.variants.iter().all(|v| ok(&v.pkgs)))
}

/// The package list: `catalog.json` in the data folder when it is present and valid, else the built-in one.
fn load_catalog(root: &std::path::Path) -> (CatalogFile, &'static str) {
    if let Ok(text) = std::fs::read_to_string(root.join("catalog.json")) {
        if let Ok(f) = serde_json::from_str::<CatalogFile>(&text) {
            if catalog_valid(&f) {
                return (f, "custom");
            }
        }
    }
    (serde_json::from_str(BUILTIN_CATALOG).expect("built-in catalog.json is valid"), "built-in")
}

#[derive(Serialize)]
pub struct VariantInfo {
    label: String,
    package: String,
    installed: bool,
    version: Option<String>,
    /// offered by the configured repositories
    available: bool,
}

#[derive(Serialize)]
pub struct AppInfo {
    id: String,
    label: String,
    desc: String,
    package: String,
    cat: String,
    parent: String,
    installed: bool,
    /// Version of the installed package, when installed.
    version: Option<String>,
    variants: Vec<VariantInfo>,
}

#[derive(Serialize)]
pub struct Catalog {
    pm: String,
    /// "built-in", or "custom" when a catalog.json in the data folder is in use
    source: String,
    revision: String,
    apps: Vec<AppInfo>,
}

#[tauri::command]
pub async fn apps_catalog(state: State<'_, AppState>, id: String) -> Res<Catalog> {
    let c = conn(&state, &id)?;
    let pm = c
        .run_ok(
            "for p in apt-get dnf yum pacman apk zypper; do command -v $p >/dev/null 2>&1 && { echo $p; break; }; done",
            false,
        )
        .await?
        .trim()
        .to_string();
    let idx = pm_index(&pm).ok_or("No supported package manager found (apt, dnf, yum, pacman, apk, zypper)")?;
    let (file, source) = load_catalog(&state.store.root());

    // Per package manager: is it installed, what version, and is it offered by the repositories.
    let (test, ver, avail) = match idx {
        0 => (
            "dpkg-query -W -f='${Status}' \"$p\" 2>/dev/null | grep -q 'install ok installed'",
            "dpkg-query -W -f='${Version}' \"$p\" 2>/dev/null",
            "apt-cache show \"$p\" >/dev/null 2>&1",
        ),
        1 => (
            "rpm -q \"$p\" >/dev/null 2>&1",
            "rpm -q --qf '%{VERSION}-%{RELEASE}' \"$p\" 2>/dev/null",
            "dnf -q list --available \"$p\" >/dev/null 2>&1 || dnf -q list --installed \"$p\" >/dev/null 2>&1",
        ),
        2 => (
            "pacman -Qq \"$p\" >/dev/null 2>&1",
            "pacman -Q \"$p\" 2>/dev/null | cut -d' ' -f2",
            "pacman -Si \"$p\" >/dev/null 2>&1",
        ),
        3 => (
            "apk info -e \"$p\" >/dev/null 2>&1",
            "apk list -I \"$p\" 2>/dev/null | head -1 | cut -d' ' -f1 | sed \"s/^$p-//\"",
            "apk search -e \"$p\" 2>/dev/null | grep -q .",
        ),
        _ => (
            "rpm -q \"$p\" >/dev/null 2>&1",
            "rpm -q --qf '%{VERSION}-%{RELEASE}' \"$p\" 2>/dev/null",
            "true",
        ),
    };
    let mut names: Vec<&str> = Vec::new();
    let mut variant_names: Vec<&str> = Vec::new();
    for a in &file.apps {
        if !a.pkgs.get(idx).is_empty() {
            names.push(a.pkgs.get(idx));
        }
        for v in &a.variants {
            if !v.pkgs.get(idx).is_empty() {
                names.push(v.pkgs.get(idx));
                variant_names.push(v.pkgs.get(idx));
            }
        }
    }
    names.sort_unstable();
    names.dedup();
    variant_names.sort_unstable();
    variant_names.dedup();
    // The trailing `true`s matter: a for loop exits with its last command's status, so without them a
    // final package that is not installed makes the whole check "fail" and nothing shows as installed.
    let mut script = format!("for p in {}; do if {}; then echo \"I|$p|$({})\"; fi; done; true", names.join(" "), test, ver);
    if !variant_names.is_empty() {
        script += &format!("\nfor p in {}; do if {}; then echo \"A|$p\"; fi; done; true", variant_names.join(" "), avail);
    }
    let out = c.run_ok(&script, false).await.unwrap_or_default();
    let mut installed: std::collections::HashMap<&str, &str> = Default::default();
    let mut available: std::collections::HashSet<&str> = Default::default();
    for l in out.lines() {
        let mut it = l.splitn(3, '|');
        match (it.next(), it.next(), it.next()) {
            (Some("I"), Some(p), v) => {
                installed.insert(p, v.unwrap_or("").trim());
            }
            (Some("A"), Some(p), _) => {
                available.insert(p);
            }
            _ => {}
        }
    }
    let ver_of = |p: &str| installed.get(p).filter(|v| !v.is_empty()).map(|v| v.to_string());

    let apps = file
        .apps
        .iter()
        .filter_map(|a| {
            let variants: Vec<VariantInfo> = a
                .variants
                .iter()
                .filter(|v| !v.pkgs.get(idx).is_empty())
                .map(|v| {
                    let p = v.pkgs.get(idx);
                    VariantInfo {
                        label: v.label.clone(),
                        package: p.into(),
                        installed: installed.contains_key(p),
                        version: ver_of(p),
                        available: installed.contains_key(p) || available.contains(p),
                    }
                })
                .collect();
            let default = a.pkgs.get(idx);
            // Listed when this package manager has a package for it, or for one of its versions.
            if default.is_empty() && variants.is_empty() {
                return None;
            }
            let installed_any = installed.contains_key(default) || variants.iter().any(|v| v.installed);
            let version = ver_of(default).or_else(|| variants.iter().find(|v| v.installed).and_then(|v| v.version.clone()));
            Some(AppInfo {
                id: a.id.clone(),
                label: a.label.clone(),
                desc: a.desc.clone(),
                cat: a.cat.clone(),
                parent: a.parent.clone(),
                package: default.into(),
                installed: installed_any,
                version,
                variants,
            })
        })
        .collect();
    Ok(Catalog { pm, source: source.into(), revision: file.revision, apps })
}

pub(crate) fn apt_install_command(quoted_packages: &str) -> String {
    format!("export DEBIAN_FRONTEND=noninteractive; apt-get update -y && apt-get -o DPkg::Lock::Timeout=60 install -y {quoted_packages}")
}

async fn run_package_job(app: AppHandle, conn: std::sync::Arc<crate::ssh::Conn>, server: crate::store::ConnMeta, job: String, cmd: String, pm: String, packages: Vec<String>, install: bool) {
    let (code, error) = conn.stream_job(&app, &job, &cmd, true).await;
    let action = match (install, code == 0) {
        (true, true) => "Installed packages",
        (true, false) => "Package install failed",
        (false, true) => "Removed packages",
        (false, false) => "Package removal failed",
    };
    let detail = error.as_ref().map_or_else(|| format!("{pm}, exit code {code}"), |error| format!("{pm}: {error}"));
    app.state::<AppState>().store.audit(&crate::store::Audit {
        ts: crate::store::now(), server: server.key, label: server.label, category: "software".into(),
        action: action.into(), target: packages.join(", "), ok: code == 0, detail, ..Default::default()
    });
    let _ = app.emit("agent-activity", ());
    let _ = app.emit("job-done", serde_json::json!({ "job": job, "code": code, "error": error }));
}

#[tauri::command]
pub async fn app_install(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    job: String,
    pm: String,
    packages: Vec<String>,
) -> Res<()> {
    if packages.is_empty() || !packages.iter().all(|p| safe_name(p)) {
        return Err("Invalid package name".into());
    }
    let idx = pm_index(&pm).ok_or("Unsupported package manager")?;
    let pk = packages.iter().map(|p| sq(p)).collect::<Vec<_>>().join(" ");
    let cmd = match idx {
        0 => apt_install_command(&pk),
        1 => format!("{pm} install -y {pk}"),
        2 => format!("pacman -Sy --noconfirm {pk}"),
        3 => format!("apk add {pk}"),
        _ => format!("zypper --non-interactive install {pk}"),
    };
    let c = conn(&state, &id)?;
    let server = crate::store::meta(&state, &id);
    tokio::spawn(run_package_job(app, c, server, job, cmd, pm, packages, true));
    Ok(())
}

#[tauri::command]
pub async fn app_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    job: String,
    pm: String,
    packages: Vec<String>,
) -> Res<()> {
    if packages.is_empty() || !packages.iter().all(|p| safe_name(p)) {
        return Err("Invalid package name".into());
    }
    let idx = pm_index(&pm).ok_or("Unsupported package manager")?;
    let pk = packages.iter().map(|p| sq(p)).collect::<Vec<_>>().join(" ");
    let cmd = match idx {
        0 => format!("export DEBIAN_FRONTEND=noninteractive; apt-get remove -y {pk} && apt-get autoremove -y"),
        1 => format!("{pm} remove -y {pk}"),
        2 => format!("pacman -Rs --noconfirm {pk}"),
        3 => format!("apk del {pk}"),
        _ => format!("zypper --non-interactive remove {pk}"),
    };
    let c = conn(&state, &id)?;
    let server = crate::store::meta(&state, &id);
    tokio::spawn(run_package_job(app, c, server, job, cmd, pm, packages, false));
    Ok(())
}

#[cfg(test)]
mod catalog_tests {
    use super::*;

    #[test]
    fn builtin_catalog_is_valid_and_has_variants() {
        let f: CatalogFile = serde_json::from_str(BUILTIN_CATALOG).unwrap();
        assert!(catalog_valid(&f));
        let php = f.apps.iter().find(|a| a.id == "php").unwrap();
        assert!(php.variants.iter().any(|v| v.pkgs.get(0) == "php8.3-fpm"));
    }

    #[test]
    fn catalog_with_unsafe_package_name_is_rejected() {
        let f: CatalogFile = serde_json::from_str(r#"{"apps":[{"id":"x","label":"X","pkgs":{"apt":"git; rm -rf /"}}]}"#).unwrap();
        assert!(!catalog_valid(&f));
        let g: CatalogFile = serde_json::from_str(r#"{"apps":[{"id":"x","label":"X","variants":[{"label":"v","pkgs":{"dnf":"$(id)"}}]}]}"#).unwrap();
        assert!(!catalog_valid(&g));
    }
}
