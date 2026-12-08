#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod admin;
mod commands;
mod manage;
mod security;
mod ssh;

use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            app.manage(commands::AppState::new(dir));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::connect,
            commands::disconnect,
            commands::system_info,
            commands::monitor_snapshot,
            commands::kill_process,
            commands::list_dir,
            commands::read_text,
            commands::write_text,
            commands::make_dir,
            commands::delete_path,
            commands::rename_path,
            commands::upload,
            commands::download,
            commands::services_list,
            commands::service_action,
            commands::service_logs,
            commands::apps_catalog,
            commands::app_install,
            commands::app_remove,
            manage::sites_list,
            manage::site_toggle,
            manage::site_create,
            manage::paths_exist,
            manage::conf_read,
            manage::conf_apply,
            manage::units_apply,
            admin::power_action,
            admin::cron_read,
            admin::cron_write,
            admin::cron_info,
            admin::cron_logs,
            admin::updates_check,
            admin::updates_run,
            admin::repos_list,
            admin::repo_toggle,
            admin::repo_add,
            admin::repo_remove,
            security::fw_status,
            security::fw_add,
            security::fw_remove,
            security::fw_enable,
            security::fw_default,
            security::fail2ban_unban,
            security::users_list,
            security::user_create,
            security::user_update,
            security::user_set_groups,
            security::user_password,
            security::user_set_enabled,
            security::user_nopasswd,
            security::user_delete,
            security::group_create,
            security::group_delete,
            security::group_members,
            security::names_list,
            security::ssh_keys_read,
            security::ssh_keys_write,
            security::login_activity,
            security::path_info,
            security::path_perms,
            commands::shell_open,
            commands::shell_input,
            commands::shell_resize,
            commands::shell_close,
            commands::profiles_list,
            commands::profile_save,
            commands::profile_delete,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Edge Desktop");
}
