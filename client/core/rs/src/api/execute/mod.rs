use mogh_resolver::HasResponse;

mod alerter;
mod disk;
mod maintenance;

pub use alerter::*;
pub use disk::*;
pub use maintenance::*;

pub trait KomodoExecuteRequest: HasResponse {}
