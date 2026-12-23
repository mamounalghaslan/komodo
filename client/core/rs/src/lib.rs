//! # Komodo
//!
//! The types Komodo Core, the agent (Periphery) and the UI share:
//! - Definitions for the application [api] and [entities].
//! - The configuration of [Core][entities::config::core] and [Periphery][entities::config::periphery].

pub mod api;
pub mod busy;
pub mod deserializers;
pub mod entities;
pub mod parsers;
pub mod ws;

#[cfg(feature = "utoipa")]
pub mod openapi;
