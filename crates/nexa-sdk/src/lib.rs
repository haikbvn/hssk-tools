//! Tool plugin SDK shared across `nexa-app`, `nexa-cli`, `nexa-gui`, and tool crates.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::events::Language;
use nexa_platform::secrets::SecretStore;
use nexa_platform::storage::StateStore;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ToolAuthStatus {
    NotRequired,
    SignedOut,
    Authenticated {
        identity: Option<String>,
        organization: Option<String>,
        expires_in_secs: Option<i64>,
    },
    Expired {
        identity: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCategory {
    PortalIntegrations,
    LocalUtilities,
    DataAndReports,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolIcon {
    Stethoscope,
    FileSpreadsheet,
    FileText,
    FileCheck,
    FolderOpen,
    WandSparkles,
    Download,
    Globe,
    SlidersHorizontal,
    Terminal,
    Table,
    ShieldCheck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthRequirement {
    None,
    Provider {
        provider_id: &'static str,
        provider_name: &'static str,
        supports_offline_work: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolCapabilities {
    pub runs_offline: bool,
    pub uses_network: bool,
    pub supports_batch_jobs: bool,
    pub records_run_history: bool,
    pub has_cli: bool,
    pub has_gui: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuideSection {
    pub heading: &'static str,
    pub body: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowDescriptor {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub icon: ToolIcon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolDescriptor {
    pub id: &'static str,
    pub cli_command: &'static str,
    pub category: ToolCategory,
    pub icon: ToolIcon,
    pub auth: AuthRequirement,
    pub capabilities: ToolCapabilities,
}

#[derive(Clone)]
pub struct ToolContext {
    pub settings: AppSettings,
    pub store: Arc<dyn StateStore>,
    pub secrets: Arc<dyn SecretStore>,
}

pub trait NexaTool: Send + Sync {
    fn descriptor(&self) -> ToolDescriptor;
    fn display_name(&self, lang: Language) -> &'static str;
    fn description(&self, lang: Language) -> &'static str;
    fn user_guide(&self, _lang: Language) -> &'static [GuideSection] {
        &[]
    }
    fn workflows(&self, _lang: Language) -> Vec<WorkflowDescriptor> {
        Vec::new()
    }
    fn workflow_guide(&self, _workflow_id: &str, _lang: Language) -> &'static [GuideSection] {
        &[]
    }

    fn auth_status(&self, _ctx: &ToolContext) -> ToolAuthStatus {
        match self.descriptor().auth {
            AuthRequirement::None => ToolAuthStatus::NotRequired,
            AuthRequirement::Provider { .. } => ToolAuthStatus::SignedOut,
        }
    }

    fn clear_session(&self, _ctx: &ToolContext) -> Result<(), NexaError> {
        Ok(())
    }
}
