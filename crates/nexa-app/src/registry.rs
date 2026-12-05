//! Cross-tool registry holding registered [`NexaTool`] plugins.

use std::fmt;
use std::sync::Arc;

use indexmap::IndexMap;

use nexa_platform::errors::NexaError;
use nexa_sdk::{NexaTool, ToolCategory};
use nexa_tool_hssk::HsskTool;

/// Built-in default tool identifier (`"hssk"`).
pub const DEFAULT_TOOL_ID: &str = nexa_tool_hssk::HSSK_TOOL_ID;

/// Thread-safe registry holding registered [`NexaTool`] plugins in deterministic registration order.
#[derive(Clone)]
pub struct ToolRegistry {
    tools: IndexMap<&'static str, Arc<dyn NexaTool>>,
}

impl fmt::Debug for ToolRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolRegistry")
            .field("ids", &self.ids())
            .finish()
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::with_builtin_tools()
    }
}

impl ToolRegistry {
    /// Construct an empty registry (primarily for unit and integration tests).
    pub fn new() -> Self {
        Self {
            tools: IndexMap::new(),
        }
    }

    /// Construct a registry pre-populated with all built-in Nexa tools.
    pub fn with_builtin_tools() -> Self {
        let mut registry = Self::new();
        registry.register(Arc::new(HsskTool::new()));
        registry
    }

    /// Register (or replace) a [`NexaTool`] keyed by `tool.descriptor().id`.
    pub fn register(&mut self, tool: Arc<dyn NexaTool>) {
        let id = tool.descriptor().id;
        self.tools.insert(id, tool);
    }

    /// Look up a tool by identifier, returning `None` if unregistered.
    pub fn get(&self, id: &str) -> Option<Arc<dyn NexaTool>> {
        self.tools.get(id).cloned()
    }

    /// Look up a tool by identifier, returning [`NexaError::UnknownTool`] if absent.
    pub fn resolve(&self, id: &str) -> Result<Arc<dyn NexaTool>, NexaError> {
        self.get(id).ok_or_else(|| NexaError::UnknownTool {
            tool_id: id.to_string(),
            available: self.ids().join(", "),
        })
    }

    /// Return all registered tool identifiers in registration order.
    pub fn ids(&self) -> Vec<&'static str> {
        self.tools.keys().copied().collect()
    }

    /// Return the zero-based registration index of `id`, if registered.
    pub fn registration_index(&self, id: &str) -> Option<usize> {
        self.tools.get_index_of(id)
    }

    /// List all registered tools in registration order.
    pub fn list(&self) -> Vec<Arc<dyn NexaTool>> {
        self.tools.values().cloned().collect()
    }

    /// List all registered tools belonging to `category` in registration order.
    pub fn list_by_category(&self, category: ToolCategory) -> Vec<Arc<dyn NexaTool>> {
        self.tools
            .values()
            .filter(|tool| tool.descriptor().category == category)
            .cloned()
            .collect()
    }

    /// Number of registered tools.
    pub fn len(&self) -> usize {
        self.tools.len()
    }

    /// Whether the registry contains zero tools.
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}
