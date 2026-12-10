#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod admin;
mod certs;
mod agent;
mod connectors;
mod backups;
mod deploy;
mod docker;
mod fleet;
mod kube;
mod pm2;
mod commands;
mod db;
mod dbqueries;
mod dbrepl;
mod dbsql;
mod manage;
mod observe;
mod importers;
mod reconnect;
mod security;
mod ssh;
mod sshconfig;
mod store;
mod tunnels;
mod vault;
mod xlsx;

use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            let home = app.path().home_dir().unwrap_or_else(|_| dir.clone());
            let state = commands::AppState::new(dir, home);
            let store = state.store.clone();
            app.manage(state);
            agent::init(app.handle());
            // Trim old audit / history files off the startup path.
            std::thread::spawn(move || store.prune());
            // Lock the vault after the idle time set in Preferences.
            let (vault, store) = { let st = app.state::<commands::AppState>(); (st.vault.clone(), st.store.clone()) };
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(20));
                vault.lock_if_idle(store.prefs().vault_lock_mins);
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::connect,
            commands::connect_saved,
            commands::profile_meta,
            vault::vault_status,
            vault::vault_create,
            vault::vault_unlock,
            vault::vault_recover,
            vault::vault_lock,
            vault::vault_change_password,
            vault::vault_forget_device,
            vault::vault_put,
            vault::vault_delete,
            vault::vault_saved,
            vault::vault_reveal,
            commands::disconnect,
            commands::open_release_page,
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
            manage::conf_live,
            manage::conf_apply,
            manage::conf_write,
            manage::units_apply,
            certs::certs_scan,
            certs::certs_renew,
            certs::certs_delete,
            certs::certs_autorenew,
            certs::https_preflight,
            certs::site_https,
            admin::power_action,
            admin::time_info,
            admin::time_zones,
            admin::time_set_zone,
            admin::time_set_ntp,
            admin::time_set_clock,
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
            commands::trust_jump_host,
            importers::import_discover,
            importers::import_scan,
            importers::import_commit,
            docker::docker_status,
            docker::docker_containers,
            docker::docker_stats,
            docker::docker_action,
            docker::docker_logs,
            docker::docker_exec_cmd,
            docker::docker_inspect,
            docker::docker_images,
            docker::docker_pull,
            docker::docker_image_remove,
            docker::docker_storage,
            docker::docker_cleanup_preview,
            docker::docker_cleanup,
            docker::docker_compose,
            docker::docker_compose_files,
            docker::docker_build,
            docker::docker_registries,
            docker::docker_login,
            docker::docker_logout,
            docker::docker_swarm,
            docker::docker_service_action,
            docker::docker_service_logs,
            pm2::pm2_status,
            pm2::pm2_list,
            pm2::pm2_action,
            pm2::pm2_scale,
            pm2::pm2_flush,
            pm2::pm2_logs,
            pm2::pm2_save,
            pm2::pm2_resurrect,
            pm2::pm2_startup,
            pm2::pm2_project,
            pm2::pm2_start,
            pm2::pm2_redeploy,
            pm2::pm2_install,
            kube::kube_status,
            kube::kube_namespaces,
            kube::kube_list,
            kube::kube_top,
            kube::kube_action,
            kube::kube_containers,
            kube::kube_logs,
            kube::kube_describe,
            kube::kube_exec_cmd,
            fleet::fleet_tags_get,
            fleet::fleet_tags_set,
            fleet::fleet_apply,
            backups::backup_jobs,
            backups::backup_discover,
            backups::backup_save,
            backups::backup_delete,
            backups::backup_run,
            backups::backup_list,
            backups::backup_remove,
            backups::backup_restore,
            backups::backup_download,
            sshconfig::ssh_config_scan,
            sshconfig::ssh_config_import,
            tunnels::tunnels_list,
            tunnels::tunnel_save,
            tunnels::tunnel_delete,
            tunnels::tunnel_state,
            tunnels::tunnel_start,
            tunnels::tunnel_stop,
            store::data_dir_get,
            store::data_dir_set,
            store::data_dir_probe,
            store::prefs_get,
            store::prefs_set,
            store::audit_append,
            store::audit_query,
            store::audit_export,
            store::snap_list,
            store::snap_read,
            store::snap_restore,
            observe::alerts_active,
            observe::alert_snooze,
            observe::alert_rules_get,
            observe::alert_rules_set,
            observe::overview,
            observe::history_query,
            observe::logs_query,
            observe::find_paths,
            observe::changes,
            observe::baseline_set,
            observe::fp_info,
            observe::login_review,
            agent::agent_get,
            agent::agent_set,
            agent::agent_rotate_token,
            agent::agent_pending,
            agent::agent_decide,
            connectors::agents_detect,
            connectors::agents_configure,
            connectors::agents_remove,
            db::db_detect,
            db::db_connect,
            db::db_disconnect,
            db::db_forget_saved,
            db::db_remove_access,
            db::db_set_readonly,
            db::db_databases,
            db::db_tree,
            db::db_describe,
            db::db_object_source,
            db::db_rows,
            db::db_count,
            db::db_query,
            db::db_cancel,
            db::db_build,
            db::db_row_update,
            db::db_row_insert,
            db::db_row_delete,
            db::db_users,
            db::db_grants,
            db::db_processes,
            db::db_kill,
            db::db_variables,
            dbrepl::db_replication,
            dbrepl::db_replication_op,
            dbrepl::db_replication_log,
            db::db_export_table,
            db::db_write_file,
            db::db_write_xlsx,
            dbqueries::db_queries_list,
            dbqueries::db_query_save,
            dbqueries::db_query_delete,
            db::db_csv_head,
            db::db_import_csv,
            db::db_backup,
            db::db_restore,
        ])
        .run(tauri::generate_context!())
        .expect("error while running EdgePane");
}
