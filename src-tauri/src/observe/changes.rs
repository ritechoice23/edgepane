use super::*;

type Fp = BTreeMap<String, BTreeMap<String, String>>;

const FINGERPRINT: &str = r#"
echo '@@sys'
printf 'kernel\t%s\n' "$(uname -r)"
printf 'boot\t%s\n' "$(cat /proc/sys/kernel/random/boot_id 2>/dev/null)"
printf 'hostname\t%s\n' "$(hostname)"
echo '@@pkg'
if command -v dpkg-query >/dev/null 2>&1; then dpkg-query -W -f='${Package}\t${Version}\n' 2>/dev/null
elif command -v rpm >/dev/null 2>&1; then rpm -qa --qf '%{NAME}\t%{VERSION}-%{RELEASE}\n' 2>/dev/null
elif command -v pacman >/dev/null 2>&1; then pacman -Q 2>/dev/null | tr ' ' '\t'
elif command -v apk >/dev/null 2>&1; then apk info -v 2>/dev/null | sed 's/-\([0-9][^-]*-r[0-9]*\)$/\t\1/'
fi
echo '@@user'; getent passwd | awk -F: '{print $1"\t"$3" "$6" "$7}'
echo '@@group'; getent group | awk -F: '{print $1"\t"$4}'
echo '@@port'; ss -H -tulnp 2>/dev/null | awk '{print $1"/"$5"\t"$7}'
echo '@@svc'; systemctl list-unit-files --type=service --state=enabled --no-legend 2>/dev/null | awk '{print $1"\tenabled"}'
echo '@@run'; systemctl list-units --type=service --state=running --no-legend --plain 2>/dev/null | awk '{print $1"\trunning"}'
echo '@@file'
for f in /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/sudoers /etc/sudoers.d/* /etc/hosts /etc/fstab /etc/crontab /etc/cron.d/* /etc/nginx/nginx.conf /etc/nginx/conf.d/* /etc/nginx/sites-enabled/* /etc/apache2/sites-enabled/* /etc/php/*/fpm/php.ini /etc/mysql/my.cnf /root/.ssh/authorized_keys /home/*/.ssh/authorized_keys; do
  [ -f "$f" ] && sha256sum "$f" 2>/dev/null | awk '{print $2"\t"$1}'
done
echo '@@cron'; for u in $(getent passwd | awk -F: '$3==0||$3>=1000{print $1}'); do crontab -l -u "$u" 2>/dev/null | md5sum | awk -v u="$u" '{print u"\t"$1}'; done
echo '@@fw'
if command -v ufw >/dev/null 2>&1; then ufw status 2>/dev/null | tail -n +4 | sed 's/  */ /g;s/ *$//' | awk 'NF{print $0"\tpresent"}'
elif command -v iptables >/dev/null 2>&1; then iptables -S 2>/dev/null | awk '{print $0"\tpresent"}'
fi
true
"#;

pub(super) fn parse_fp(out: &str) -> Fp {
    let mut fp = Fp::new();
    for (sec, lines) in sections(out) {
        let m = fp.entry(sec.to_string()).or_default();
        for l in lines {
            if l.is_empty() {
                continue;
            }
            let (k, v) = l.split_once('\t').unwrap_or((l, ""));
            m.insert(k.to_string(), v.trim().to_string());
        }
    }
    fp
}

pub(super) async fn fingerprint(c: &Conn) -> Res<Fp> {
    let fp = parse_fp(&run_priv(c, FINGERPRINT).await?);
    if fp.get("sys").map_or(true, |s| s.is_empty()) {
        return Err("Could not read the server state".into());
    }
    Ok(fp)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Change {
    pub(super) section: String,
    /// added | removed | changed
    pub(super) change: String,
    pub(super) key: String,
    before: Option<String>,
    after: Option<String>,
}

pub(super) fn diff(a: &Fp, b: &Fp) -> Vec<Change> {
    let empty = BTreeMap::new();
    let mut out = Vec::new();
    for sec in a.keys().chain(b.keys()).collect::<std::collections::BTreeSet<_>>() {
        let (x, y) = (a.get(sec).unwrap_or(&empty), b.get(sec).unwrap_or(&empty));
        // A section the old snapshot did not collect (older version, missing tool) is not a mass change.
        if x.is_empty() != y.is_empty() && (sec == "cron" || sec == "fw" || sec == "port" || sec == "svc" || sec == "run" || sec == "file" || sec == "pkg") && (x.is_empty() || y.is_empty()) && x.len().max(y.len()) > 20 {
            continue;
        }
        for (k, v) in y {
            match x.get(k) {
                None => out.push(Change { section: sec.clone(), change: "added".into(), key: k.clone(), before: None, after: Some(v.clone()) }),
                Some(o) if o != v => out.push(Change { section: sec.clone(), change: "changed".into(), key: k.clone(), before: Some(o.clone()), after: Some(v.clone()) }),
                _ => {}
            }
        }
        for (k, v) in x {
            if !y.contains_key(k) {
                out.push(Change { section: sec.clone(), change: "removed".into(), key: k.clone(), before: Some(v.clone()), after: None });
            }
        }
    }
    out
}

#[derive(Serialize, Deserialize)]
struct FpFile {
    ts: i64,
    data: Fp,
}

pub(super) fn fp_dir(store: &Store, key: &str) -> PathBuf {
    store.dir("state", key)
}

/// (ts, hash) of every stored fingerprint, oldest first. Files are named `<ts>-<hash>.json`.
fn fp_index(store: &Store, key: &str) -> Vec<(i64, String)> {
    let mut v: Vec<(i64, String)> = fs::read_dir(fp_dir(store, key))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let (ts, h) = n.strip_suffix(".json")?.split_once('-')?;
            Some((ts.parse().ok()?, h.to_string()))
        })
        .collect();
    v.sort();
    v
}

fn fp_hash(fp: &Fp) -> String {
    format!("{:016x}", store::fnv(serde_json::to_string(fp).unwrap_or_default().as_bytes()))
}

/// Store the fingerprint unless it equals the newest one on disk.
pub(super) fn save_fp(store: &Store, key: &str, fp: &Fp) {
    let hash = fp_hash(fp);
    if fp_index(store, key).last().is_some_and(|(_, h)| *h == hash) {
        return;
    }
    let ts = now();
    let _ = fs::write(fp_dir(store, key).join(format!("{ts}-{hash}.json")), serde_json::to_string(&FpFile { ts, data: fp.clone() }).unwrap_or_default());
}

fn load_fp(store: &Store, key: &str, ts: i64, hash: &str) -> Option<FpFile> {
    serde_json::from_str(&fs::read_to_string(fp_dir(store, key).join(format!("{ts}-{hash}.json"))).ok()?).ok()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangesOut {
    from: i64,
    to: i64,
    /// no stored state is old enough: the comparison starts at the oldest one we have
    approx: bool,
    has_history: bool,
    truncated: bool,
    changes: Vec<Change>,
}

/// Compare the server now with how it looked at `since` (or with the saved baseline).
#[tauri::command]
pub async fn changes(state: State<'_, AppState>, id: String, since: Option<i64>, baseline: bool) -> Res<ChangesOut> {
    let c = conn(&state, &id)?;
    let key = store::meta(&state, &id).key;
    let cur = fingerprint(&c).await?;
    save_fp(&state.store, &key, &cur);
    let to = now();
    let (reference, approx) = if baseline {
        let f: Option<FpFile> = fs::read_to_string(fp_dir(&state.store, &key).join("baseline.json")).ok().and_then(|s| serde_json::from_str(&s).ok());
        (f, false)
    } else {
        let since = since.unwrap_or(to - 3600);
        let idx = fp_index(&state.store, &key);
        let pick = idx.iter().rev().find(|(t, _)| *t <= since).map(|x| (x, false)).or_else(|| idx.first().map(|x| (x, true)));
        match pick {
            Some(((t, h), approx)) => (load_fp(&state.store, &key, *t, h), approx),
            None => (None, false),
        }
    };
    let Some(r) = reference else {
        return Ok(ChangesOut { from: to, to, approx: false, has_history: false, truncated: false, changes: vec![] });
    };
    let mut changes = diff(&r.data, &cur);
    let truncated = changes.len() > 3000;
    changes.truncate(3000);
    Ok(ChangesOut { from: r.ts, to, approx, has_history: true, truncated, changes })
}

#[tauri::command]
pub async fn baseline_set(state: State<'_, AppState>, id: String) -> Res<i64> {
    let c = conn(&state, &id)?;
    let key = store::meta(&state, &id).key;
    let fp = fingerprint(&c).await?;
    save_fp(&state.store, &key, &fp);
    let ts = now();
    let body = serde_json::to_string(&FpFile { ts, data: fp }).map_err(|e| e.to_string())?;
    fs::write(fp_dir(&state.store, &key).join("baseline.json"), body).map_err(|e| e.to_string())?;
    store::audit_for(&state, &id, "ui", "baseline", "Saved a new baseline", "", true, "", None);
    Ok(ts)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FpInfo {
    count: usize,
    first: Option<i64>,
    last: Option<i64>,
    baseline: Option<i64>,
}

#[tauri::command]
pub async fn fp_info(state: State<'_, AppState>, server: String) -> Res<FpInfo> {
    if !safe_key(&server) {
        return Err("Invalid server".into());
    }
    let idx = fp_index(&state.store, &server);
    let baseline = fs::read_to_string(fp_dir(&state.store, &server).join("baseline.json")).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v["ts"].as_i64());
    Ok(FpInfo { count: idx.len(), first: idx.first().map(|x| x.0), last: idx.last().map(|x| x.0), baseline })
}
