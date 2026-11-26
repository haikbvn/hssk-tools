pub mod api;
pub mod auth;
pub mod config;
pub mod errors;
pub mod events;
pub mod excel;
pub mod lock;
pub mod logging;
pub mod maintenance;
pub mod mapping;
pub mod payload;
pub mod pipeline;
pub mod report;
pub mod support_bundle;
pub mod ui_settings;
pub mod updater;

pub use tokio_util::sync::CancellationToken;

/// Crate semver version string embedded at compile time.
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
