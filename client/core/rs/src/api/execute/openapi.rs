use utoipa::OpenApi;

use crate::api::execute;

#[derive(OpenApi)]
#[openapi(
  paths(
    // server
    execute::start_container,
    execute::restart_container,
    execute::pause_container,
    execute::unpause_container,
    execute::stop_container,
    execute::destroy_container,
    execute::start_all_containers,
    execute::restart_all_containers,
    execute::pause_all_containers,
    execute::unpause_all_containers,
    execute::stop_all_containers,
    execute::prune_containers,
    execute::delete_network,
    execute::prune_networks,
    execute::delete_image,
    execute::prune_images,
    execute::delete_volume,
    execute::prune_volumes,
    execute::prune_docker_builders,
    execute::prune_buildx,
    execute::prune_system,
    // disk
    execute::scan_disk,
    execute::clean_disk,
    // alerter
    execute::test_alerter,
    execute::send_alert,
    // maintenance
    execute::backup_core_database,
    execute::rotate_all_server_keys,
    execute::rotate_core_keys,
  ),
)]
pub struct KomodoExecuteApi;
