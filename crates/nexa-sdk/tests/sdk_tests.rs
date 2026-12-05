//! Integration tests verifying `nexa-sdk` contracts, serde representations, and defaults.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::json;

use nexa_platform::config::AppSettings;
use nexa_platform::events::Language;
use nexa_platform::secrets::InMemorySecretStore;
use nexa_platform::storage::SqliteStore;
use nexa_sdk::{
    AuthRequirement, GuideSection, NexaTool, ToolAuthStatus, ToolCapabilities, ToolCategory,
    ToolContext, ToolDescriptor, ToolIcon, WorkflowDescriptor,
};

struct OfflineUtilityTool;

impl NexaTool for OfflineUtilityTool {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            id: "excel-clean",
            cli_command: "excel-clean",
            category: ToolCategory::LocalUtilities,
            icon: ToolIcon::WandSparkles,
            auth: AuthRequirement::None,
            capabilities: ToolCapabilities {
                runs_offline: true,
                uses_network: false,
                supports_batch_jobs: true,
                records_run_history: true,
                has_cli: true,
                has_gui: true,
            },
        }
    }

    fn display_name(&self, lang: Language) -> &'static str {
        match lang {
            Language::Vi => "Làm sạch Excel",
            Language::En => "Excel Cleaner",
        }
    }

    fn description(&self, lang: Language) -> &'static str {
        match lang {
            Language::Vi => "Chuẩn hoá bảng tính ngoại tuyến",
            Language::En => "Offline spreadsheet normalizer",
        }
    }
}

struct PortalTool;

impl NexaTool for PortalTool {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            id: "mock-portal",
            cli_command: "mock-portal",
            category: ToolCategory::PortalIntegrations,
            icon: ToolIcon::Globe,
            auth: AuthRequirement::Provider {
                provider_id: "mock-portal",
                provider_name: "Mock Portal",
                supports_offline_work: true,
            },
            capabilities: ToolCapabilities {
                runs_offline: true,
                uses_network: true,
                supports_batch_jobs: true,
                records_run_history: true,
                has_cli: true,
                has_gui: true,
            },
        }
    }

    fn display_name(&self, _lang: Language) -> &'static str {
        "Mock Portal"
    }

    fn description(&self, _lang: Language) -> &'static str {
        "Mock external portal integration"
    }

    fn user_guide(&self, _lang: Language) -> &'static [GuideSection] {
        const GUIDE: &[GuideSection] = &[GuideSection {
            heading: "Overview",
            body: "Sample guide",
        }];
        GUIDE
    }

    fn workflows(&self, _lang: Language) -> Vec<WorkflowDescriptor> {
        vec![WorkflowDescriptor {
            id: "sync".to_string(),
            display_name: "Sync".to_string(),
            description: "Sync records".to_string(),
            icon: ToolIcon::Download,
        }]
    }
}

fn test_context() -> ToolContext {
    let base = PathBuf::from("/tmp/nexa-sdk-test");
    let settings = AppSettings {
        data_dir_override: Some(base.join("data")),
        config_dir_override: Some(base.join("config")),
        secrets_dir_override: Some(base.join("secrets")),
        ..AppSettings::default()
    };
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let secrets = Arc::new(InMemorySecretStore::new());
    ToolContext {
        settings,
        store,
        secrets,
    }
}

#[test]
fn tool_auth_status_and_category_serde_contracts() {
    let not_req = ToolAuthStatus::NotRequired;
    assert_eq!(
        serde_json::to_value(&not_req).unwrap(),
        json!({"state": "not_required"})
    );

    let signed_out = ToolAuthStatus::SignedOut;
    assert_eq!(
        serde_json::to_value(&signed_out).unwrap(),
        json!({"state": "signed_out"})
    );

    let authed = ToolAuthStatus::Authenticated {
        identity: Some("user***1".to_string()),
        organization: Some("CSYT 27084".to_string()),
        expires_in_secs: Some(3600),
    };
    let authed_json = serde_json::to_value(&authed).unwrap();
    assert_eq!(
        authed_json,
        json!({
            "state": "authenticated",
            "identity": "user***1",
            "organization": "CSYT 27084",
            "expires_in_secs": 3600,
        })
    );
    let roundtrip: ToolAuthStatus = serde_json::from_value(authed_json).unwrap();
    assert_eq!(roundtrip, authed);

    let expired = ToolAuthStatus::Expired {
        identity: Some("user***1".to_string()),
    };
    assert_eq!(
        serde_json::to_value(&expired).unwrap(),
        json!({"state": "expired", "identity": "user***1"})
    );

    assert_eq!(
        serde_json::to_value(ToolCategory::PortalIntegrations).unwrap(),
        json!("portal_integrations")
    );
    assert_eq!(
        serde_json::to_value(ToolCategory::LocalUtilities).unwrap(),
        json!("local_utilities")
    );
    assert_eq!(
        serde_json::to_value(ToolCategory::DataAndReports).unwrap(),
        json!("data_and_reports")
    );
}

#[test]
fn default_tool_methods_and_context_invariants() {
    let ctx = test_context();
    let cloned = ctx.clone();
    assert_eq!(
        cloned.settings.db_file().unwrap(),
        ctx.settings.db_file().unwrap()
    );

    let offline = OfflineUtilityTool;
    assert_eq!(offline.descriptor().id, "excel-clean");
    assert_eq!(offline.descriptor().cli_command, "excel-clean");
    assert_eq!(offline.auth_status(&ctx), ToolAuthStatus::NotRequired);
    assert!(offline.user_guide(Language::En).is_empty());
    assert!(offline.workflows(Language::En).is_empty());
    assert!(offline.workflow_guide("any", Language::Vi).is_empty());
    assert!(offline.clear_session(&ctx).is_ok());

    let portal = PortalTool;
    assert_eq!(
        portal.descriptor().category,
        ToolCategory::PortalIntegrations
    );
    assert_eq!(portal.auth_status(&ctx), ToolAuthStatus::SignedOut);
    assert_eq!(portal.user_guide(Language::En).len(), 1);
    assert_eq!(portal.workflows(Language::En).len(), 1);
    assert!(portal.clear_session(&ctx).is_ok());
}
