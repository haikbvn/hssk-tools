//! Registry of available [`ClinicalModule`] plugins.

use std::sync::Arc;

use indexmap::IndexMap;

use hssk_modules::health_checkup::HealthCheckupModule;
use hssk_modules::medical_history::MedicalHistoryModule;
use hssk_modules::traits::ClinicalModule;
use hssk_platform::errors::MappingResolveError;

/// Built-in default module identifier (`"medical-history"`).
pub const DEFAULT_MODULE_ID: &str = "medical-history";

/// Thread-safe registry holding registered [`ClinicalModule`] implementations.
#[derive(Clone)]
pub struct ModuleRegistry {
    modules: IndexMap<&'static str, Arc<dyn ClinicalModule>>,
}

impl Default for ModuleRegistry {
    fn default() -> Self {
        Self::with_builtin_modules()
    }
}

impl ModuleRegistry {
    /// Construct an empty registry (primarily for unit tests).
    pub fn new() -> Self {
        Self {
            modules: IndexMap::new(),
        }
    }

    /// Construct a registry pre-populated with all built-in clinical modules.
    pub fn with_builtin_modules() -> Self {
        let mut registry = Self::new();
        registry.register(Arc::new(MedicalHistoryModule));
        registry.register(Arc::new(HealthCheckupModule));
        registry
    }

    /// Register (or replace) a [`ClinicalModule`] keyed by `module.id()`.
    pub fn register(&mut self, module: Arc<dyn ClinicalModule>) {
        self.modules.insert(module.id(), module);
    }

    /// Look up a module by identifier, returning `None` if unregistered.
    pub fn get(&self, id: &str) -> Option<Arc<dyn ClinicalModule>> {
        self.modules.get(id).cloned()
    }

    /// Look up a module by identifier, returning [`MappingResolveError::UnknownModule`] if absent.
    pub fn resolve(&self, id: &str) -> Result<Arc<dyn ClinicalModule>, MappingResolveError> {
        self.get(id)
            .ok_or_else(|| MappingResolveError::UnknownModule {
                module_id: id.to_string(),
            })
    }

    /// List all registered modules in registration order.
    pub fn list(&self) -> Vec<Arc<dyn ClinicalModule>> {
        self.modules.values().cloned().collect()
    }

    /// Return the default built-in module (`"medical-history"`).
    pub fn default_module(&self) -> Arc<dyn ClinicalModule> {
        self.get(DEFAULT_MODULE_ID)
            .unwrap_or_else(|| Arc::new(MedicalHistoryModule))
    }

    /// Number of registered modules.
    pub fn len(&self) -> usize {
        self.modules.len()
    }

    /// Whether the registry contains zero modules.
    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }
}
