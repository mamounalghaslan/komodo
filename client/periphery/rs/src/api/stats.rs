use mogh_resolver::Resolve;
use serde::{Deserialize, Serialize};
use tegu_client::entities::stats::SystemProcess;

//

#[derive(Serialize, Deserialize, Debug, Clone, Resolve)]
#[response(Vec<SystemProcess>)]
#[error(anyhow::Error)]
pub struct GetSystemProcesses {}

//
