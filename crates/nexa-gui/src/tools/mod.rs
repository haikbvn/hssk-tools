//! Object-safe GUI tool plugin contract and registry for `nexa-gui`.

pub mod hssk;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{AnyElement, App, ExternalPaths, Window};
use nexa_platform::events::Language;
use nexa_platform::ui_settings::UiSettings;
use nexa_sdk::{ToolCategory, ToolIcon};
use serde_json::Value;

use crate::shared::components::ErrorBannerKind;
use crate::shell::root::AppServices;

/// Top-level workspace navigation destination in `nexa-gui`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NavTarget {
    Tool {
        tool_id: String,
        workflow_id: Option<String>,
    },
    ToolManager,
    History,
    Settings,
    Guide,
}

impl NavTarget {
    /// Construct a [`NavTarget::Tool`] target.
    pub fn tool(tool_id: impl Into<String>, workflow_id: Option<String>) -> Self {
        Self::Tool {
            tool_id: tool_id.into(),
            workflow_id,
        }
    }

    /// Return the owning `tool_id` when this target belongs to a registered tool.
    pub fn tool_id(&self) -> Option<&str> {
        match self {
            Self::Tool { tool_id, .. } => Some(tool_id.as_str()),
            _ => None,
        }
    }

    /// Return the optional `workflow_id` when this target belongs to a registered tool.
    pub fn workflow_id(&self) -> Option<&str> {
        match self {
            Self::Tool { workflow_id, .. } => workflow_id.as_deref(),
            _ => None,
        }
    }
}

/// Sidebar / tab-picker navigation entry advertised by a [`GuiToolPlugin`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolNavEntry {
    pub target: NavTarget,
    pub category: ToolCategory,
    pub label: String,
    pub icon: ToolIcon,
    pub disabled: bool,
}

/// Optional left/right status-bar elements contributed by the active [`GuiToolInstance`].
#[derive(Default)]
pub struct ToolStatusSlot {
    pub left_items: Vec<AnyElement>,
    pub right_items: Vec<AnyElement>,
}

/// Tool-agnostic keyboard/menu commands routed from the shell to the active [`GuiToolInstance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCommand {
    OpenFile,
    Validate,
    StartAction,
    StopAction,
    CopySelection,
}

/// Request from the cross-tool History view to load a run artifact (such as `failed_rows.xlsx`)
/// into its owning [`GuiToolInstance`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryArtifactRequest {
    pub tool_id: String,
    pub workflow_id: String,
    pub kind: String,
    pub path: PathBuf,
}

/// Semantic events emitted from a [`GuiToolInstance`] back to the workspace shell.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum ToolShellEvent {
    RunCompleted,
    OpenGuide {
        tool_id: String,
        workflow_id: Option<String>,
    },
    DiscardAndNavigate(NavTarget),
    ShellNotice {
        kind: ErrorBannerKind,
        message: String,
    },
    /// Lightweight status-bar / header / busy-indicator repaint; triggers zero Keychain or SQLite calls.
    ChromeChanged,
    /// Auth status, profile, catalog/KV count, or tool reset changed; triggers background snapshot reload.
    MetadataChanged,
}

/// Callback sink allowing an object-safe [`GuiToolInstance`] to notify the workspace shell.
pub type ShellEventSink = Rc<dyn Fn(ToolShellEvent, &mut Window, &mut App)>;

/// Mounted, object-safe GUI tool instance owned lazily by `WorkspaceShellView`.
///
/// All methods take `&App` or `(&mut Window, &mut App)` so `Box<dyn GuiToolInstance>` stays
/// object-safe while delegating internally to tool-owned GPUI `Entity<T>` views and controllers.
#[allow(dead_code)]
pub trait GuiToolInstance {
    fn tool_id(&self) -> &'static str;
    fn active_target(&self, cx: &App) -> NavTarget;
    fn activate_target(&mut self, target: &NavTarget, window: &mut Window, cx: &mut App);
    fn render_content(&mut self, window: &mut Window, cx: &mut App) -> AnyElement;

    fn render_banners(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<AnyElement> {
        Vec::new()
    }

    fn render_status_bar_items(&mut self, _window: &mut Window, _cx: &mut App) -> ToolStatusSlot {
        ToolStatusSlot::default()
    }

    fn handle_command(&mut self, _cmd: ToolCommand, _window: &mut Window, _cx: &mut App) -> bool {
        false
    }

    fn handle_dropped_paths(
        &mut self,
        _paths: &ExternalPaths,
        _window: &mut Window,
        _cx: &mut App,
    ) -> bool {
        false
    }

    fn guard_unsaved_leave(
        &mut self,
        _next_target: &NavTarget,
        _window: &mut Window,
        _cx: &mut App,
    ) -> bool {
        false
    }

    fn can_switch_away(&self, _target: &NavTarget, _cx: &App) -> bool {
        true
    }

    fn is_busy(&self, _cx: &App) -> bool {
        false
    }

    fn stop_all(&mut self, _cx: &mut App) {}

    fn persist_state(&self, _cx: &App) {}

    fn apply_preferences_snapshot(
        &mut self,
        _ui: &UiSettings,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn set_language(&mut self, _lang: Language, _window: &mut Window, _cx: &mut App) {}

    fn snapshot_json(&self, _cx: &App) -> Value {
        Value::Null
    }

    fn can_open_history_artifact(&self, _req: &HistoryArtifactRequest) -> bool {
        false
    }

    fn open_history_artifact(
        &mut self,
        _req: &HistoryArtifactRequest,
        _window: &mut Window,
        _cx: &mut App,
    ) -> bool {
        false
    }

    fn supports_auth_dialog(&self) -> bool {
        false
    }

    fn open_auth_dialog(&mut self, _window: &mut Window, _cx: &mut App) -> bool {
        false
    }

    fn on_session_cleared(&mut self, _window: &mut Window, _cx: &mut App) {}

    fn on_tool_reset(&mut self, _ui: &UiSettings, _window: &mut Window, _cx: &mut App) {}
}

/// Plugin descriptor and factory for a GUI tool hosted inside `nexa-gui`.
pub trait GuiToolPlugin: Send + Sync {
    fn tool_id(&self) -> &'static str;
    fn nav_entries(&self, lang: Language) -> Vec<ToolNavEntry>;
    fn mount(
        &self,
        services: &AppServices,
        emit: ShellEventSink,
        window: &mut Window,
        cx: &mut App,
    ) -> Box<dyn GuiToolInstance>;
}

/// Registry holding all GUI tool plugins in deterministic registration order.
#[derive(Clone, Default)]
pub struct GuiToolRegistry {
    plugins: Vec<Arc<dyn GuiToolPlugin>>,
}

#[allow(dead_code)]
impl GuiToolRegistry {
    pub fn new() -> Self {
        Self {
            plugins: Vec::new(),
        }
    }

    /// Assemble a [`GuiToolRegistry`] pre-populated with all built-in GUI tool plugins.
    pub fn with_builtin_tools() -> Self {
        let mut registry = Self::new();
        registry.register(Arc::new(crate::tools::hssk::HsskGuiToolPlugin::new()));
        registry
    }

    /// Register (or replace in-place) a [`GuiToolPlugin`] keyed by its [`GuiToolPlugin::tool_id`].
    pub fn register(&mut self, plugin: Arc<dyn GuiToolPlugin>) {
        let id = plugin.tool_id();
        if let Some(slot) = self.plugins.iter_mut().find(|p| p.tool_id() == id) {
            *slot = plugin;
        } else {
            self.plugins.push(plugin);
        }
    }

    /// Look up a registered plugin by `tool_id`.
    pub fn get(&self, tool_id: &str) -> Option<Arc<dyn GuiToolPlugin>> {
        self.plugins
            .iter()
            .find(|p| p.tool_id() == tool_id)
            .cloned()
    }

    /// List all registered plugins in registration order.
    pub fn list(&self) -> &[Arc<dyn GuiToolPlugin>] {
        &self.plugins
    }

    /// Return all registered `tool_id`s in registration order.
    pub fn tool_ids(&self) -> Vec<&'static str> {
        self.plugins.iter().map(|p| p.tool_id()).collect()
    }

    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    /// Collect all [`ToolNavEntry`] items across registered plugins in registration order.
    pub fn nav_entries(&self, lang: Language) -> Vec<ToolNavEntry> {
        self.plugins
            .iter()
            .flat_map(|plugin| plugin.nav_entries(lang))
            .collect()
    }

    /// Collect [`ToolNavEntry`] items for an ordered list of enabled `tool_id`s.
    pub fn nav_entries_for_tools(
        &self,
        ordered_tool_ids: &[&str],
        lang: Language,
    ) -> Vec<ToolNavEntry> {
        ordered_tool_ids
            .iter()
            .filter_map(|id| self.get(id))
            .flat_map(|plugin| plugin.nav_entries(lang))
            .collect()
    }

    /// Find the [`ToolNavEntry`] matching `target`, if registered.
    pub fn find_nav_entry(&self, target: &NavTarget, lang: Language) -> Option<ToolNavEntry> {
        self.nav_entries(lang)
            .into_iter()
            .find(|entry| &entry.target == target)
    }

    /// Return the default initial [`NavTarget`] (first registered tool entry, if any).
    pub fn default_target(&self, lang: Language) -> Option<NavTarget> {
        self.nav_entries(lang).into_iter().next().map(|e| e.target)
    }

    /// Resolve a persisted `(last_tool_id, last_workflow_id)` against currently registered
    /// nav entries, falling back to the first tool entry or [`NavTarget::ToolManager`].
    pub fn resolve_target(
        &self,
        tool_id: Option<&str>,
        workflow_id: Option<&str>,
        lang: Language,
    ) -> NavTarget {
        let entries = self.nav_entries(lang);
        if let Some(tid) = tool_id {
            if let Some(wid) = workflow_id
                && let Some(exact) = entries.iter().find(|entry| {
                    matches!(
                        &entry.target,
                        NavTarget::Tool {
                            tool_id: t,
                            workflow_id: Some(w),
                        } if t == tid && w == wid
                    )
                })
            {
                return exact.target.clone();
            }
            if let Some(by_tool) = entries
                .iter()
                .find(|entry| entry.target.tool_id() == Some(tid))
            {
                return by_tool.target.clone();
            }
        }
        entries
            .into_iter()
            .next()
            .map(|entry| entry.target)
            .unwrap_or(NavTarget::ToolManager)
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use gpui_kit::assets::IconName;
    use nexa_app::ManagedToolSnapshot;
    use nexa_platform::events::Language;
    use nexa_sdk::{
        AuthRequirement, ToolAuthStatus, ToolCapabilities, ToolCategory, ToolDescriptor, ToolIcon,
    };

    use super::*;
    use crate::shared::components::nav_rail::build_workspace_nav_sections;

    struct MockLocalPdfPlugin;

    impl GuiToolPlugin for MockLocalPdfPlugin {
        fn tool_id(&self) -> &'static str {
            "pdf-merge"
        }

        fn nav_entries(&self, lang: Language) -> Vec<ToolNavEntry> {
            vec![ToolNavEntry {
                target: NavTarget::tool("pdf-merge", None),
                category: ToolCategory::LocalUtilities,
                label: match lang {
                    Language::Vi => "Ghép PDF".to_string(),
                    Language::En => "PDF Merger".to_string(),
                },
                icon: ToolIcon::FileText,
                disabled: false,
            }]
        }

        fn mount(
            &self,
            _services: &AppServices,
            _emit: ShellEventSink,
            _window: &mut Window,
            _cx: &mut App,
        ) -> Box<dyn GuiToolInstance> {
            unreachable!("mock mount is not called in unit tests")
        }
    }

    struct MockDataAuditPlugin;

    impl GuiToolPlugin for MockDataAuditPlugin {
        fn tool_id(&self) -> &'static str {
            "excel-audit"
        }

        fn nav_entries(&self, _lang: Language) -> Vec<ToolNavEntry> {
            vec![
                ToolNavEntry {
                    target: NavTarget::tool("excel-audit", Some("summary".into())),
                    category: ToolCategory::DataAndReports,
                    label: "Audit Summary".to_string(),
                    icon: ToolIcon::Table,
                    disabled: false,
                },
                ToolNavEntry {
                    target: NavTarget::tool("excel-audit", Some("export".into())),
                    category: ToolCategory::DataAndReports,
                    label: "Audit Export".to_string(),
                    icon: ToolIcon::Download,
                    disabled: false,
                },
            ]
        }

        fn mount(
            &self,
            _services: &AppServices,
            _emit: ShellEventSink,
            _window: &mut Window,
            _cx: &mut App,
        ) -> Box<dyn GuiToolInstance> {
            unreachable!("mock mount is not called in unit tests")
        }
    }

    #[test]
    fn gui_tool_registry_groups_mock_non_hssk_plugins_and_routes_nav_targets() {
        let mut registry = GuiToolRegistry::new();
        assert!(registry.is_empty());
        assert_eq!(
            registry.resolve_target(None, None, Language::En),
            NavTarget::ToolManager
        );

        registry.register(Arc::new(MockLocalPdfPlugin));
        registry.register(Arc::new(MockDataAuditPlugin));

        assert_eq!(registry.len(), 2);
        assert_eq!(registry.tool_ids(), vec!["pdf-merge", "excel-audit"]);
        assert!(registry.get("pdf-merge").is_some());
        assert!(registry.get("missing").is_none());

        // Exact (tool_id, workflow_id) resolution and tool-level fallback.
        let export_target = NavTarget::tool("excel-audit", Some("export".into()));
        assert_eq!(
            registry.resolve_target(Some("excel-audit"), Some("export"), Language::En),
            export_target
        );
        assert_eq!(
            registry.resolve_target(Some("excel-audit"), Some("unknown-wf"), Language::En),
            NavTarget::tool("excel-audit", Some("summary".into()))
        );
        assert_eq!(
            registry.resolve_target(Some("missing"), None, Language::En),
            NavTarget::tool("pdf-merge", None)
        );
        assert_eq!(
            registry.default_target(Language::Vi),
            Some(NavTarget::tool("pdf-merge", None))
        );

        let found = registry
            .find_nav_entry(&export_target, Language::En)
            .expect("entry should be found");
        assert_eq!(found.label, "Audit Export");
        assert_eq!(found.icon, ToolIcon::Download);

        // NavRail grouping hides empty PortalIntegrations and renders LocalUtilities + DataAndReports + Tools.
        let mock_snap = |id: &'static str, category: ToolCategory, icon: ToolIcon, reg: usize| {
            ManagedToolSnapshot {
                descriptor: ToolDescriptor {
                    id,
                    cli_command: id,
                    category,
                    icon,
                    auth: AuthRequirement::None,
                    capabilities: ToolCapabilities {
                        runs_offline: true,
                        uses_network: false,
                        supports_batch_jobs: false,
                        records_run_history: false,
                        has_cli: true,
                        has_gui: true,
                    },
                },
                display_name: id.to_string(),
                description: String::new(),
                enabled: true,
                pinned: false,
                sort_order: None,
                registration_index: reg,
                auth_status: ToolAuthStatus::NotRequired,
                workflows: Vec::new(),
                cached_catalog_count: 0,
                kv_entry_count: 0,
                config_dir: PathBuf::new(),
                output_dir: PathBuf::new(),
            }
        };
        let snapshots = vec![
            mock_snap(
                "pdf-merge",
                ToolCategory::LocalUtilities,
                ToolIcon::FileText,
                0,
            ),
            mock_snap(
                "excel-audit",
                ToolCategory::DataAndReports,
                ToolIcon::Table,
                1,
            ),
        ];
        let entries = registry.nav_entries(Language::En);
        let sections = build_workspace_nav_sections(
            &snapshots,
            &entries,
            Language::En,
            &export_target,
            false,
            Rc::new(|_, _, _| {}),
        );
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[0].title.as_ref(), "Local Utilities");
        assert_eq!(sections[0].items.len(), 1);
        assert_eq!(sections[0].items[0].icon, IconName::FileText);
        assert!(!sections[0].items[0].active);

        assert_eq!(sections[1].title.as_ref(), "Data & Reports");
        assert_eq!(sections[1].items.len(), 2);
        assert_eq!(sections[1].items[0].icon, IconName::Table);
        assert!(!sections[1].items[0].active);
        assert_eq!(sections[1].items[1].icon, IconName::Download);
        assert!(sections[1].items[1].active);

        assert_eq!(sections[2].title.as_ref(), "Tools");
        assert_eq!(sections[2].items.len(), 3);
    }
}
