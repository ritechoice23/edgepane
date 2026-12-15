
// ---------------------------------------------------------------------------------------------------------------
// Writes the scripts the app sends over SSH so the WSL acceptance runs exercise the generated text.
use super::*;

/// The source above this module: what the guards and inline scripts are checked against.
fn src() -> String {
    const ALL: &str = include_str!("../../src-tauri/src/sitedeploy.rs");
    // the file may have CRLF line ends on disk; the compiler reads them as LF
    ALL.replace("\r\n", "\n")
}

/// The `deploy_save` guards are written inline in the command; they must still be there, character for character.
const GUARD_NEW: &str = "[ ! -e \\\"$ST/spec.json\\\" ] || { echo 'A project with this name already exists. Refresh the list.'; exit 1; }\\n";

/// The script `deploy_env_set` builds inline, taken from the source text itself and filled the way `format!` does.
fn env_set_script(site: &str, env: &[EnvVar], expected: &[EnvVar]) -> String {
    let s = src();
    let s = s.as_str();
    let a = s.find("r#\"set -eu\numask 077\ncd {}").expect("deploy_env_set script moved");
    let body_start = a + 3;
    let end_mark = "echo 'Environment saved.' \"#";
    let b = s[a..].find(end_mark).expect("deploy_env_set script end moved") + a + end_mark.len() - 2;
    let mut t = s[body_start..b].replace("{{", "\u{1}").replace("}}", "\u{2}");
    let st = state_dir(site);
    let args = [sq(&st), sq(&b64(&env_file(expected))), sq(&b64(&env_file(env))), sq(&b64(&env_sh(env)))];
    for v in args {
        let i = t.find("{}").expect("placeholder");
        t.replace_range(i..i + 2, &v);
    }
    assert!(!t.contains("{}"));
    t.replace('\u{1}', "{").replace('\u{2}', "}")
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Job {
    /// deploy_save. `revision` is the sha256 of the spec.json on the server (an edit) or absent (a new site)
    Install { name: String, spec: DeploySpec, env: Option<Vec<EnvVar>>, revision: Option<String> },
    Clone { name: String, repo: String, branch: String, dir: String, owner: String, cred: Option<String>, isolated: bool },
    /// run_mode: `args` is run, follow, rollback <sha>, restart, stage <s>
    Run { name: String, site: String, owner: String, args: String },
    /// the check `run_mode` makes before a first deploy, run as the owner the way `run_mode` does
    TrustGate { name: String, site: String, owner: String },
    /// the file that holds a credential for one clone (the line arrives on stdin, the path is printed)
    CredFile { name: String },
    /// git_token_push: the credential the runner fetches with (the line arrives on stdin)
    PushCred { name: String, site: String, owner: String },
    Trust { name: String, site: String, owner: String },
    EnvSet { name: String, site: String, owner: String, env: Vec<EnvVar>, expected: Vec<EnvVar> },
    Status { name: String },
    Remove { name: String, site: String, remove_account: bool },
}

#[test]
#[ignore = "writes the scripts used by scripts/acceptance/wsl-*.sh"]
fn emit_acceptance_scripts() {
    let input = std::env::var("EP_EMIT_IN").expect("EP_EMIT_IN");
    let out = std::path::PathBuf::from(std::env::var("EP_EMIT_OUT").expect("EP_EMIT_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    let jobs: Vec<Job> = serde_json::from_str(&std::fs::read_to_string(input).unwrap()).unwrap();
    assert!(src().contains(GUARD_NEW), "the new-site guard in deploy_save changed: update this file");
    let put = |name: &str, text: String| std::fs::write(out.join(format!("{name}.sh")), text).unwrap();
    for j in jobs {
        match j {
            Job::Install { name, spec, env, revision } => {
                let spec = check_spec(spec).unwrap_or_else(|e| panic!("{name}: {e}"));
                let guard = match revision {
                    Some(h) => format!("old=$(cat \"$ST/spec.json\") || exit 1\n[ \"$(printf '%s' \"$old\" | sha256sum | cut -d' ' -f1)\" = {} ] || {{ echo 'Settings changed. Reload and compare before saving.'; exit 1; }}\n", sq(&h)),
                    None => "[ ! -e \"$ST/spec.json\" ] || { echo 'A project with this name already exists. Refresh the list.'; exit 1; }\n".to_string(),
                };
                let env = env.map(|e| check_env(e, spec.port).unwrap());
                put(&name, guarded_install(&spec, env.as_deref(), &guard));
            }
            Job::Clone { name, repo, branch, dir, owner, cred, isolated } => {
                put(&name, clone_script(&repo, &branch, &dir, &owner, cred.as_deref(), isolated));
            }
            Job::Run { name, site, owner, args } => {
                let (full, _) = as_user("root", &owner, &format!("{}/run.sh {args}", sq(&state_dir(&site))));
                put(&name, full);
            }
            Job::TrustGate { name, site, owner } => {
                let (full, _) = as_user("root", &owner, &trust_gate_script(&site));
                put(&name, full);
            }
            Job::CredFile { name } => put(&name, cred_file_script().to_string()),
            Job::PushCred { name, site, owner } => put(&name, crate::gitprovider::push_script(&site, &owner).unwrap()),
            Job::Trust { name, site, owner } => {
                let (full, _) = as_user("root", &owner, &format!("touch {}", sq(&format!("{}/trusted", state_dir(&site)))));
                put(&name, full);
            }
            Job::EnvSet { name, site, owner, env, expected } => {
                let env = check_env(env, None).unwrap();
                let script = env_set_script(&site, &env, &expected);
                put(&name, format!("su -s /bin/sh -c 'sh -s' {} <<'EP_ENV_SCRIPT'\n{script}\nEP_ENV_SCRIPT\n", sq(&owner)));
            }
            Job::Status { name } => put(&name, format!("{READ_GIT}{OWNER_PROBLEM_SH}{STATUS_SCRIPT}")),
            Job::Remove { name, site, remove_account } => put(&name, remove_script_with(&site, remove_account).unwrap()),
        }
    }
}
