//! Cross-tool application runtime facade shared by `nexa-cli` and `nexa-gui`.
//!
//! Owns [`ToolRegistry`], [`ToolManagementService`], [`HistoryService`], and [`AppRuntime`]
//! without taking runtime dependencies on tabular/Excel, batch, HTTP, CLI, or GUI crates.

pub mod history_service;
pub mod registry;
pub mod runtime;
pub mod tool_management;

pub use history_service::{HistoryService, RunArtifacts, RunHistoryEntry};
pub use registry::{DEFAULT_TOOL_ID, ToolRegistry};
pub use runtime::AppRuntime;
pub use tool_management::{
    ManagedToolSnapshot, MoveDirection, ToolManagementService, ToolResetScope, ToolResetSummary,
};
