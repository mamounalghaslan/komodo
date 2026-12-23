#[cfg(feature = "utoipa")]
pub mod openapi;

mod alert;
mod alerter;
mod onboarding_key;
mod resource;
mod server;
mod settings;
mod user;

pub use alert::*;
pub use alerter::*;
pub use onboarding_key::*;
pub use resource::*;
pub use server::*;
pub use settings::*;
pub use user::*;

pub trait KomodoWriteRequest: mogh_resolver::HasResponse {}
