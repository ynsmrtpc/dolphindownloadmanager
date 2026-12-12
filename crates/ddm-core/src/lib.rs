//! Core domain models, SQLite persistence, and download engine modules for Dolphin Download Manager.

pub mod engine;
pub mod error;
pub mod grabber;
pub mod io;
pub mod media;
pub mod models;
pub mod post_action;
pub mod protocols;
pub mod queue;
pub mod storage;
pub mod throttle;

pub use error::{DdmError, DdmResult};
pub use models::*;
pub use storage::Database;
