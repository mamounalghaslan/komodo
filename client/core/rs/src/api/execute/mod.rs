use mogh_resolver::HasResponse;

#[cfg(feature = "utoipa")]
pub mod openapi;

mod alerter;
mod disk;
mod maintenance;
mod server;

pub use alerter::*;
pub use disk::*;
pub use maintenance::*;
pub use server::*;

pub trait KomodoExecuteRequest: HasResponse {}
