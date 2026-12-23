use mogh_resolver::HasResponse;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

#[cfg(feature = "utoipa")]
pub mod openapi;

mod alerter;
mod build;
mod deployment;
mod disk;
mod maintenance;
mod repo;
mod server;
mod stack;
mod swarm;

pub use alerter::*;
pub use build::*;
pub use deployment::*;
pub use disk::*;
pub use maintenance::*;
pub use repo::*;
pub use server::*;
pub use stack::*;
pub use swarm::*;

use crate::entities::{_Serror, update::Update};

pub trait KomodoExecuteRequest: HasResponse {}

#[typeshare]
pub type BatchExecutionResponse = Vec<BatchExecutionResponseItem>;

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(tag = "status", content = "data")]
pub enum BatchExecutionResponseItem {
  Ok(Update),
  Err(BatchExecutionResponseItemErr),
}

impl From<Result<Box<Update>, BatchExecutionResponseItemErr>>
  for BatchExecutionResponseItem
{
  fn from(
    value: Result<Box<Update>, BatchExecutionResponseItemErr>,
  ) -> Self {
    match value {
      Ok(update) => Self::Ok(*update),
      Err(e) => Self::Err(e),
    }
  }
}

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct BatchExecutionResponseItemErr {
  pub name: String,
  pub error: _Serror,
}
