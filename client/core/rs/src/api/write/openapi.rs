use utoipa::OpenApi;

use crate::api::write;

#[derive(OpenApi)]
#[openapi(
  paths(
    // onboarding key
    write::create_onboarding_key,
    // resource
    write::update_resource_meta,
    // server
    write::create_server,
    write::copy_server,
    write::delete_server,
    write::update_server,
    write::rename_server,
    write::update_server_public_key,
    write::rotate_server_keys,
    // alerter
    write::create_alerter,
    write::copy_alerter,
    write::delete_alerter,
    write::update_alerter,
    write::rename_alerter,
    // alert
    write::close_alert,
    // settings
    write::update_disk_limits,
    write::update_job,
    // user
    write::push_recently_viewed,
    write::set_last_seen_update,
    write::end_user_sessions,
  ),
)]
pub struct KomodoWriteApi;
