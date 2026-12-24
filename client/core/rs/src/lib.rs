//! # Tegu
//!
//! The types Tegu Core, the agent and the UI share:
//! - Definitions for the application [api] and [entities].
//! - The configuration of [Core][entities::config::core] and [the agent][entities::config::periphery].

pub mod api;
pub mod busy;
pub mod deserializers;
pub mod entities;
pub mod parsers;
pub mod ws;
