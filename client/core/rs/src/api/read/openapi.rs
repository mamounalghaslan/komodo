use utoipa::OpenApi;

use crate::api::read;

#[derive(OpenApi)]
#[openapi(
  paths(
    // misc
    read::get_version,
    read::get_core_info,
    // server
    read::list_servers,
    read::list_full_servers,
    read::get_server,
    read::get_server_action_state,
    read::get_servers_summary,
    read::get_server_state,
    read::get_periphery_information,
    read::get_system_information,
    read::get_system_stats,
    read::list_system_processes,
    read::get_historical_server_stats,
    // alerter
    read::list_alerters,
    read::list_full_alerters,
    read::get_alerter,
    read::get_alerters_summary,
    // container
    read::get_containers_summary,
    read::list_all_containers,
    read::list_containers,
    read::inspect_container,
    read::get_container_log,
    read::search_container_log,
    read::list_networks,
    read::inspect_network,
    read::list_images,
    read::list_all_images,
    read::inspect_image,
    read::list_image_history,
    read::list_volumes,
    read::list_all_volumes,
    read::inspect_volume,
    // update
    read::list_updates,
    read::get_update,
    // alert
    read::list_alerts,
    read::get_alert,
    // disk
    read::list_latest_disk_scans,
    read::list_disk_scan_summaries,
    read::list_disk_scan_history,
    // settings
    read::get_monitor_settings,
    read::list_jobs,
    // user
    read::list_login_records,
    read::get_username,
  ),
)]
pub struct KomodoReadApi;
