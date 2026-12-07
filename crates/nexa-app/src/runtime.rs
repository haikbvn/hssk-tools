//! Cross-tool application runtime facade shared by `nexa-cli` and `nexa-gui`.

use std::borrow::Borrow;
use std::sync::Arc;

use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::secrets::{SecretStore, default_secret_store};
use nexa_platform::storage::{SqliteStore, StateStore};
use nexa_sdk::ToolContext;
use nexa_tool_hssk::{HsskConfig, HsskToolRuntime};

use crate::history_service::HistoryService;
use crate::registry::ToolRegistry;
use crate::tool_management::ToolManagementService;

/// Top-level cross-tool application runtime assembling shared platform backends,
/// [`ToolRegistry`], [`ToolManagementService`], [`HistoryService`], and built-in tool runtimes.
#[derive(Clone)]
pub struct AppRuntime {
    context: ToolContext,
    registry: ToolRegistry,
    tool_manager: ToolManagementService,
    history: HistoryService,
    hssk: HsskToolRuntime,
}

impl AppRuntime {
    /// Open the default SQLite WAL store (`settings.db_file()`), default secret backend
    /// ([`default_secret_store()`]), and environment-configured built-in tool runtimes.
    ///
    /// Accepts either `AppSettings` or `&AppSettings`.
    pub fn open(settings: impl Borrow<AppSettings>) -> Result<Self, NexaError> {
        Self::open_with_secrets(settings, default_secret_store())
    }

    /// Open the default SQLite WAL store (`settings.db_file()`) with an explicit
    /// [`SecretStore`] backend and environment-configured built-in tool runtimes.
    ///
    /// Accepts either `AppSettings` or `&AppSettings`.
    pub fn open_with_secrets(
        settings: impl Borrow<AppSettings>,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Self, NexaError> {
        let settings = settings.borrow().clone();
        let db_path = settings.db_file()?;
        let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open(&db_path)?);
        let hssk_config = HsskConfig::from_env(&settings);
        Ok(Self::with_backends(settings, store, secrets, hssk_config))
    }

    /// Assemble an [`AppRuntime`] with explicit state/secret backends and HSSK config
    /// (ideal for integration tests using in-memory SQLite and
    /// [`nexa_platform::secrets::InMemorySecretStore`]).
    pub fn with_backends(
        settings: AppSettings,
        store: Arc<dyn StateStore>,
        secrets: Arc<dyn SecretStore>,
        hssk_config: HsskConfig,
    ) -> Self {
        Self::with_backends_and_registry(
            settings,
            store,
            secrets,
            hssk_config,
            ToolRegistry::with_builtin_tools(),
        )
    }

    /// Assemble an [`AppRuntime`] with explicit backends and a custom [`ToolRegistry`].
    pub fn with_backends_and_registry(
        settings: AppSettings,
        store: Arc<dyn StateStore>,
        secrets: Arc<dyn SecretStore>,
        hssk_config: HsskConfig,
        registry: ToolRegistry,
    ) -> Self {
        let context = ToolContext {
            settings,
            store: store.clone(),
            secrets,
        };
        let tool_manager = ToolManagementService::new(context.clone(), registry.clone());
        let history = HistoryService::new(store);
        let hssk = HsskToolRuntime::new(context.clone(), hssk_config);
        Self {
            context,
            registry,
            tool_manager,
            history,
            hssk,
        }
    }

    pub fn settings(&self) -> &AppSettings {
        &self.context.settings
    }

    pub fn store(&self) -> &Arc<dyn StateStore> {
        &self.context.store
    }

    pub fn secrets(&self) -> &Arc<dyn SecretStore> {
        &self.context.secrets
    }

    pub fn context(&self) -> &ToolContext {
        &self.context
    }

    pub fn registry(&self) -> &ToolRegistry {
        &self.registry
    }

    pub fn tool_manager(&self) -> &ToolManagementService {
        &self.tool_manager
    }

    pub fn history(&self) -> &HistoryService {
        &self.history
    }

    pub fn hssk(&self) -> &HsskToolRuntime {
        &self.hssk
    }
}
