use utoipa::OpenApi;

use crate::api::execute;

#[derive(OpenApi)]
#[openapi(
  paths(
    // disk
    execute::scan_disk,
    execute::clean_disk,
    // alerter
    execute::test_alerter,
    // maintenance
    execute::backup_core_database,
    execute::rotate_all_server_keys,
    execute::rotate_core_keys,
  ),
)]
pub struct KomodoExecuteApi;
