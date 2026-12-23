use utoipa::OpenApi;

use crate::api::read;

#[derive(OpenApi)]
#[openapi(
  paths(
    // misc
    read::get_version,
    read::get_core_info,
    read::list_secrets,
    read::list_onboarding_keys,
    read::list_active_resources,
    // git / registry providers
    read::get_git_provider_account,
    read::list_git_provider_accounts,
    read::list_git_providers_from_config,
    read::get_image_registry_account,
    read::list_image_registry_accounts,
    read::list_image_registries_from_config,
    // server
    read::list_servers,
    read::list_full_servers,
    read::get_server,
    read::get_server_action_state,
    read::get_servers_summary,
    read::get_server_resource_counts,
    read::get_server_state,
    read::get_periphery_information,
    read::get_system_information,
    read::get_system_stats,
    read::list_system_processes,
    read::get_historical_server_stats,
    // build
    read::list_builds,
    read::list_full_builds,
    read::get_build,
    read::get_build_action_state,
    read::get_builds_summary,
    read::get_build_monthly_stats,
    read::list_build_versions,
    read::list_common_build_extra_args,
    // repo
    read::list_repos,
    read::list_full_repos,
    read::get_repo,
    read::get_repo_action_state,
    read::get_repos_summary,
    // builder
    read::list_builders,
    read::list_full_builders,
    read::get_builder,
    read::get_builders_summary,
    // alerter
    read::list_alerters,
    read::list_full_alerters,
    read::get_alerter,
    read::get_alerters_summary,
    // variable
    read::list_variables,
    read::get_variable,
    // container
    read::get_containers_summary,
    read::list_all_containers,
    read::list_containers,
    read::inspect_container,
    read::get_container_log,
    read::search_container_log,
    read::list_compose_projects,
    read::list_networks,
    read::inspect_network,
    read::list_images,
    read::list_all_images,
    read::inspect_image,
    read::list_image_history,
    read::list_volumes,
    read::list_all_volumes,
    read::inspect_volume,
    // terminal
    read::list_terminals,
    // tag
    read::list_tags,
    read::get_tag,
    // update
    read::list_updates,
    read::get_update,
    // alert
    read::list_alerts,
    read::get_alert,
    // disk
    read::list_latest_disk_scans,
    read::list_disk_scan_history,
    // settings
    read::get_monitor_settings,
    read::list_jobs,
    // user
    read::list_api_keys,
    read::list_api_keys_for_service_user,
    read::list_signing_keys,
    read::list_signing_keys_for_service_user,
    read::list_login_records,
    read::list_users,
    read::find_user,
    read::get_username,
    // permissions
    read::list_permissions,
    read::get_permission,
    read::list_user_target_permissions,
    // user group
    read::list_user_groups,
    read::get_user_group,
  ),
)]
pub struct KomodoReadApi;
