use super::*;
use crate::ssh::valid_unix_user;

// ------------------------------------------------------------ sudo state
//
// What the top-bar user menu and the terminal's sudo prompt talk to. The sudo password lives only in memory
// (on the connection, and in the request used to sign in again after a dropped link). It is never sent back to
// the page: the page can only ask for it to be typed into a terminal.

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SudoInfo {
    user: String,
    is_root: bool,
    /// a sudo password is held for this connection
    has_password: bool,
    /// the user Files and the Editor act as when sudo is on (none = root)
    run_as: Option<String>,
}

/// Local only: nothing is asked of the server.
#[tauri::command]
pub fn sudo_info(state: State<'_, AppState>, id: String) -> Res<SudoInfo> {
    let c = conn(&state, &id)?;
    Ok(SudoInfo {
        user: state.req_of(&id).map(|r| r.user).unwrap_or_default(),
        is_root: c.is_root,
        has_password: c.has_sudo_password(),
        run_as: c.acting(),
    })
}

/// Ask the server whether sudo works for this account with what is held: ok, password, wrong, denied, missing or error.
#[tauri::command]
pub async fn sudo_check(state: State<'_, AppState>, id: String) -> Res<String> {
    Ok(conn(&state, &id)?.check_sudo(None).await?.to_string())
}

/// Check a password with the server and, when it works, keep it for this connection.
#[tauri::command]
pub async fn sudo_set_password(state: State<'_, AppState>, id: String, password: String) -> Res<()> {
    if password.is_empty() || password.len() > 512 || password.contains(['\n', '\r', '\0']) {
        return Err("That is not a valid password.".into());
    }
    let c = conn(&state, &id)?;
    if c.is_root {
        return Err("You are signed in as root, so there is no sudo password to save.".into());
    }
    match c.check_sudo(Some(&password)).await? {
        "ok" => {}
        "wrong" => return Err("The server did not accept that password.".into()),
        "denied" => return Err("This account is not allowed to use sudo.".into()),
        "missing" => return Err("sudo is not installed on this server.".into()),
        _ => return Err("Could not check the password with the server. Try again.".into()),
    }
    c.set_sudo_password(Some(password.clone()));
    state.remember_sudo(&id, Some(password));
    Ok(())
}

#[tauri::command]
pub fn sudo_forget_password(state: State<'_, AppState>, id: String) -> Res<()> {
    conn(&state, &id)?.set_sudo_password(None);
    state.remember_sudo(&id, None);
    Ok(())
}

/// Type the saved sudo password into a terminal that is showing sudo's prompt.
#[tauri::command]
pub fn shell_sudo_fill(state: State<'_, AppState>, id: String, term: String) -> Res<()> {
    conn(&state, &id)?.fill_sudo(&term)
}

/// Choose the user Files and the Editor act as when sudo is on. `None` goes back to root.
#[tauri::command]
pub async fn run_as_set(state: State<'_, AppState>, id: String, user: Option<String>) -> Res<()> {
    let c = conn(&state, &id)?;
    let user = user.filter(|u| !u.is_empty() && u != "root");
    if let Some(u) = &user {
        if !valid_unix_user(u) {
            return Err("That is not a valid user name.".into());
        }
        let found = c.run_ok(&format!("getent passwd {} | cut -d: -f1", sq(u)), false).await.unwrap_or_default();
        if found.trim() != u {
            return Err(format!("There is no user called {u} on this server."));
        }
    }
    c.set_acting(user.clone());
    state.remember_run_as(&id, user);
    Ok(())
}

#[derive(Serialize, Debug, PartialEq)]
pub struct LoginUser {
    name: String,
    uid: u32,
    home: String,
    shell: String,
    /// can sign in (has a real shell)
    login: bool,
    /// a service account rather than a person
    system: bool,
}

fn parse_login_users(out: &str) -> Vec<LoginUser> {
    let mut v: Vec<LoginUser> = out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            if f.len() < 7 {
                return None;
            }
            let uid: u32 = f[2].parse().ok()?;
            let shell = f[6].trim().to_string();
            let login = !shell.is_empty() && !["nologin", "false", "sync", "halt", "shutdown"].iter().any(|n| shell.ends_with(n));
            Some(LoginUser { name: f[0].to_string(), uid, home: f[5].to_string(), shell, login, system: uid != 0 && uid < 1000 })
        })
        .filter(|u| valid_unix_user(&u.name))
        .collect();
    // root first, then people, then service accounts; alphabetical inside each group
    v.sort_by(|a, b| (a.uid != 0, a.system, !a.login, a.name.as_str()).cmp(&(b.uid != 0, b.system, !b.login, b.name.as_str())));
    v
}

/// The accounts on the server, for "Run as" and "Open a terminal as". No sudo needed.
#[tauri::command]
pub async fn login_users(state: State<'_, AppState>, id: String) -> Res<Vec<LoginUser>> {
    let out = conn(&state, &id)?.run_ok("getent passwd", false).await?;
    Ok(parse_login_users(&out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_sorted_for_a_picker() {
        let out = "daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\nzed:x:1001:1001::/home/zed:/bin/bash\nroot:x:0:0:root:/root:/bin/bash\nalice:x:1000:1000::/home/alice:/bin/zsh\nwww-data:x:33:33:www-data:/var/www:/usr/sbin/nologin\nbad name:x:1002:1002::/home/x:/bin/sh\nsvc:x:998:998::/srv:/bin/false\n";
        let u = parse_login_users(out);
        let names: Vec<&str> = u.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, vec!["root", "alice", "zed", "daemon", "svc", "www-data"]);
        assert!(u[0].login && !u[0].system);
        assert!(u.iter().find(|x| x.name == "www-data").is_some_and(|x| x.system && !x.login));
    }
}
