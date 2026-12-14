#[cfg(test)]
extern crate self as l4a_core;

pub mod config;
pub mod db;
mod download_gate;
pub mod engine;
pub mod error;
mod external_url;
mod file_changes;
pub mod filter;
pub mod game;
pub mod grouping;
pub mod lifecycle;
pub mod mirror;
pub mod ops;
pub mod reconcile;
pub mod scanner;
pub mod steam;
pub mod tasks;
pub mod watcher;
pub mod workshop;

pub use config::{load_config, save_config, AppPaths};
pub use engine::{EventSink, L4aEngine, NullEventSink};
pub use error::CoreError;
pub use external_url::validate_external_url;
