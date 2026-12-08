//! Cross-tool application runtime facade shared by `nexa-cli` and `nexa-gui`.

use std::any::{Any, TypeId};
use std::borrow::Borrow;
use std::collections::HashMap;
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
    tool_runtimes: HashMap<TypeId, Arc<dyn Any + Send + Sync>>,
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
        let mut tool_runtimes: HashMap<TypeId, Arc<dyn Any + Send + Sync>> = HashMap::new();
        tool_runtimes.insert(
            TypeId::of::<HsskToolRuntime>(),
            Arc::new(HsskToolRuntime::new(context.clone(), hssk_config)),
        );
        Self {
            context,
            registry,
            tool_manager,
            history,
            tool_runtimes,
        }
    }

    /// Register (or replace) a typed tool runtime handle in [`AppRuntime`].
    pub fn register_tool_runtime<R: Any + Send + Sync>(&mut self, runtime: R) {
        self.tool_runtimes
            .insert(TypeId::of::<R>(), Arc::new(runtime));
    }

    /// Look up a registered tool runtime handle by concrete type.
    pub fn tool_runtime<R: Any + Send + Sync>(&self) -> Option<&R> {
        self.tool_runtimes
            .get(&TypeId::of::<R>())
            .and_then(|arc| arc.downcast_ref::<R>())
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
        self.tool_runtime::<HsskToolRuntime>()
            .expect("built-in HsskToolRuntime is registered")
    }
}

#[cfg(test)]
mod tests {
    use nexa_platform::secrets::InMemorySecretStore;
    use nexa_platform::storage::SqliteStore;
    use tempfile::TempDir;

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct CustomToolRuntime {
        label: String,
        limit: usize,
    }

    #[test]
    fn register_and_retrieve_custom_tool_runtime_alongside_hssk() {
        let tmp = TempDir::new().expect("tempdir");
        let settings = AppSettings::with_dirs(tmp.path().join("data"), tmp.path().join("config"));
        let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open_in_memory().expect("sqlite"));
        let secrets: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
        let hssk_config = HsskConfig::from_env(&settings);

        let mut runtime = AppRuntime::with_backends(settings, store, secrets, hssk_config);

        assert!(runtime.tool_runtime::<CustomToolRuntime>().is_none());

        runtime.register_tool_runtime(CustomToolRuntime {
            label: "pdf-merge".to_string(),
            limit: 42,
        });

        let custom = runtime
            .tool_runtime::<CustomToolRuntime>()
            .expect("custom runtime should be registered");
        assert_eq!(custom.label, "pdf-merge");
        assert_eq!(custom.limit, 42);

        // Built-in HSSK runtime remains accessible via both typed lookup and convenience getter.
        let hssk_typed = runtime
            .tool_runtime::<HsskToolRuntime>()
            .expect("hssk runtime should be registered");
        assert_eq!(
            runtime.hssk().config().base_url,
            hssk_typed.config().base_url
        );

        // Cloning preserves registered runtimes.
        let cloned = runtime.clone();
        assert_eq!(
            cloned.tool_runtime::<CustomToolRuntime>(),
            Some(&CustomToolRuntime {
                label: "pdf-merge".to_string(),
                limit: 42,
            })
        );
    }
}
