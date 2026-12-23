#[cfg(feature = "utoipa")]
pub mod openapi;

mod alert;
mod alerter;
mod api_key;
mod onboarding_key;
mod permissions;
mod resource;
mod server;
mod settings;
mod signing_key;
mod tags;
mod terminal;
mod user;
mod user_group;
mod variable;

pub use alert::*;
pub use alerter::*;
pub use api_key::*;
pub use onboarding_key::*;
pub use permissions::*;
pub use resource::*;
pub use server::*;
pub use settings::*;
pub use signing_key::*;
pub use tags::*;
pub use terminal::*;
pub use user::*;
pub use user_group::*;
pub use variable::*;

pub trait KomodoWriteRequest: mogh_resolver::HasResponse {}
