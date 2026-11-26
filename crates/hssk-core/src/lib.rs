pub mod auth;
pub mod config;
pub mod errors;
pub mod events;
pub mod excel;
pub mod lock;
pub mod logging;
pub mod mapping;
pub mod payload;
pub mod ui_settings;

/// Crate semver version string embedded at compile time.
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
