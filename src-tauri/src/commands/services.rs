use super::*;

#[derive(Serialize)]
pub struct Service {
    unit: String,
    active: String,
    sub: String,
    enabled: String,
    description: String,
}

#[tauri::command]
pub async fn services_list(state: State<'_, AppState>, id: String) -> Res<Vec<Service>> {
    let c = conn(&state, &id)?;
    let out = c
        .run_ok(
            "systemctl list-units --type=service --all --no-legend --no-pager --plain; echo '@@@'; systemctl list-unit-files --type=service --no-legend --no-pager",
            false,
        )
        .await?;
    let (units, files) = out.split_once("@@@").unwrap_or((out.as_str(), ""));
    let enabled: HashMap<&str, &str> = files
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?, it.next()?))
        })
        .collect();
    let mut list: Vec<Service> = units
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let unit = it.next()?;
            let load = it.next()?;
            let active = it.next()?;
            let sub = it.next()?;
            if load == "not-found" {
                return None;
            }
            Some(Service {
                unit: unit.to_string(),
                active: active.to_string(),
                sub: sub.to_string(),
                enabled: enabled.get(unit).copied().unwrap_or("").to_string(),
                description: it.collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    list.sort_by(|a, b| a.unit.cmp(&b.unit));
    Ok(list)
}

#[tauri::command]
pub async fn service_action(
    state: State<'_, AppState>,
    id: String,
    unit: String,
    action: String,
) -> Res<()> {
    if !safe_name(&unit)
        || !["start", "stop", "restart", "reload", "enable", "disable"].contains(&action.as_str())
    {
        return Err("Invalid service or action".into());
    }
    conn(&state, &id)?
        .run_ok(&format!("systemctl {action} {}", sq(&unit)), true)
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn service_logs(state: State<'_, AppState>, id: String, unit: String) -> Res<String> {
    if !safe_name(&unit) {
        return Err("Invalid service".into());
    }
    let c = conn(&state, &id)?;
    let cmd = format!("journalctl -u {} -n 300 --no-pager 2>&1", sq(&unit));
    let plain = c.run(&cmd, false, None).await?;
    if plain.stdout.trim().is_empty() || plain.stdout.contains("not seeing messages") {
        let o = c.run(&cmd, true, None).await?;
        if !o.stdout.trim().is_empty() {
            return Ok(o.stdout);
        }
    }
    Ok(plain.stdout)
}
