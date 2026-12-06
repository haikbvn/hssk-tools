//! `NexaTool` plugin registration for HSSK (`hososuckhoe.com.vn`).

use nexa_platform::errors::{AuthError, NexaError};
use nexa_platform::events::Language;
use nexa_platform::secrets::{TokenData, decode_exp, mask};
use nexa_sdk::{
    AuthRequirement, GuideSection, NexaTool, ToolAuthStatus, ToolCapabilities, ToolCategory,
    ToolContext, ToolDescriptor, ToolIcon, WorkflowDescriptor,
};

use crate::auth::{HSSK_PROFILE_METADATA_KEY, HSSK_TOKEN_SECRET_KEY, ProfileData, hssk_vault};
use crate::config::{DEFAULT_MODULE_ID, DEFAULT_TOKEN_EXP_SKEW, HSSK_PROVIDER_ID};
use crate::health_checkup::HealthCheckupModule;
use crate::services::registry::ModuleRegistry;
use crate::traits::ClinicalModule;

/// Canonical Nexa tool identifier for the HSSK portal integration.
pub const HSSK_TOOL_ID: &str = HSSK_PROVIDER_ID;

/// Human-readable portal provider label displayed in auth status & Manage Tools views.
pub const HSSK_PROVIDER_NAME: &str = "HSSK (hososuckhoe.com.vn)";

const GUIDE_VI: &[GuideSection] = &[
    GuideSection {
        heading: "Tổng quan công cụ HSSK",
        body: "Đồng bộ hàng loạt kết quả khám sức khỏe từ file Excel lên cổng hososuckhoe.com.vn bằng tài khoản cơ sở y tế được cấp quyền.",
    },
    GuideSection {
        heading: "Chế độ ngoại tuyến & đăng nhập",
        body: "Tạo file mẫu, kiểm tra dữ liệu (Validate) và tự điền Mã hồ sơ từ nexa.db đều chạy hoàn toàn ngoại tuyến. Chỉ thao tác đẩy dữ liệu trực tiếp hoặc tra cứu trực tuyến mới cần đăng nhập tài khoản HSSK (OTP SMS).",
    },
    GuideSection {
        heading: "Nguyên tắc an toàn",
        body: "Chế độ chạy thử (Dry-run) luôn bật mặc định. Ghi nhận sổ cái chống trùng (write-ahead ledger) và giới hạn tốc độ tuần tự giúp bảo vệ cổng dịch vụ và ngăn tạo trùng hồ sơ.",
    },
];

const GUIDE_EN: &[GuideSection] = &[
    GuideSection {
        heading: "HSSK Tool Overview",
        body: "Bulk-sync health checkup workbooks from Excel to hososuckhoe.com.vn using your authorized clinic staff account.",
    },
    GuideSection {
        heading: "Offline Workflows & Sign-In",
        body: "Template generation, workbook validation, and offline Record ID autofill from nexa.db work without signing in. Sign in with HSSK SMS OTP only when running live uploads, deletes, or online lookups.",
    },
    GuideSection {
        heading: "Safety Safeguards",
        body: "Dry-run is enabled by default. Strict sequential throttling and the SQLite write-ahead ledger protect the portal and prevent duplicate records.",
    },
];

/// Built-in [`NexaTool`] implementation for `hososuckhoe.com.vn`.
#[derive(Debug, Clone, Copy)]
pub struct HsskTool {
    token_exp_skew_secs: i64,
}

impl Default for HsskTool {
    fn default() -> Self {
        Self::new()
    }
}

impl HsskTool {
    /// Create an [`HsskTool`] instance using [`DEFAULT_TOKEN_EXP_SKEW`].
    pub fn new() -> Self {
        Self {
            token_exp_skew_secs: DEFAULT_TOKEN_EXP_SKEW,
        }
    }

    /// Override the JWT expiry skew margin (seconds) used by [`NexaTool::auth_status`].
    pub fn with_token_exp_skew(mut self, skew_secs: i64) -> Self {
        self.token_exp_skew_secs = skew_secs;
        self
    }
}

impl NexaTool for HsskTool {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            id: HSSK_TOOL_ID,
            cli_command: "hssk",
            category: ToolCategory::PortalIntegrations,
            icon: ToolIcon::Stethoscope,
            auth: AuthRequirement::Provider {
                provider_id: HSSK_TOOL_ID,
                provider_name: HSSK_PROVIDER_NAME,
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

    fn display_name(&self, lang: Language) -> &'static str {
        match lang {
            Language::Vi => "Hồ sơ sức khỏe (HSSK)",
            Language::En => "Health Records (HSSK)",
        }
    }

    fn description(&self, lang: Language) -> &'static str {
        match lang {
            Language::Vi => {
                "Đồng bộ hàng loạt kết quả khám sức khỏe từ Excel lên hososuckhoe.com.vn."
            }
            Language::En => "Bulk-sync health checkup records from Excel to hososuckhoe.com.vn.",
        }
    }

    fn user_guide(&self, lang: Language) -> &'static [GuideSection] {
        match lang {
            Language::Vi => GUIDE_VI,
            Language::En => GUIDE_EN,
        }
    }

    fn workflows(&self, lang: Language) -> Vec<WorkflowDescriptor> {
        ModuleRegistry::with_builtin_modules()
            .list()
            .into_iter()
            .map(|module| WorkflowDescriptor {
                id: module.id().to_string(),
                display_name: module.display_name(lang).to_string(),
                description: module.description(lang).to_string(),
                icon: ToolIcon::Stethoscope,
            })
            .collect()
    }

    fn workflow_guide(&self, workflow_id: &str, lang: Language) -> &'static [GuideSection] {
        match workflow_id {
            DEFAULT_MODULE_ID => HealthCheckupModule.user_guide(lang),
            _ => &[],
        }
    }

    /// Zero-network inspection of persisted HSSK token and cached facility profile.
    fn auth_status(&self, ctx: &ToolContext) -> ToolAuthStatus {
        let vault = hssk_vault(&ctx.settings, ctx.secrets.clone());
        let Some(mut token_data) = vault.load_json_secret::<TokenData>(HSSK_TOKEN_SECRET_KEY)
        else {
            return ToolAuthStatus::SignedOut;
        };
        if token_data.token.trim().is_empty() {
            return ToolAuthStatus::SignedOut;
        }
        if token_data.exp.is_none() {
            token_data.exp = decode_exp(&token_data.token);
        }

        let profile = vault.load_metadata::<ProfileData>(HSSK_PROFILE_METADATA_KEY);
        let identity = profile
            .as_ref()
            .map(|p| p.username.trim())
            .filter(|u| !u.is_empty())
            .map(mask);
        let organization = profile.as_ref().and_then(|p| {
            let name = p.display_name.trim();
            let fid = p
                .healthfacilities_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match (name.is_empty(), fid) {
                (false, Some(id)) => Some(format!("{name} ({id})")),
                (false, None) => Some(name.to_string()),
                (true, Some(id)) => Some(id.to_string()),
                (true, None) => None,
            }
        });

        if token_data.is_valid(self.token_exp_skew_secs) {
            ToolAuthStatus::Authenticated {
                identity,
                organization,
                expires_in_secs: token_data.seconds_remaining(),
            }
        } else {
            ToolAuthStatus::Expired { identity }
        }
    }

    fn clear_session(&self, ctx: &ToolContext) -> Result<(), NexaError> {
        let vault = hssk_vault(&ctx.settings, ctx.secrets.clone());
        let secret_res = vault.clear_secret(HSSK_TOKEN_SECRET_KEY);
        let meta_res = vault.clear_metadata(HSSK_PROFILE_METADATA_KEY);
        match (secret_res, meta_res) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(e1), Err(e2)) => Err(NexaError::from(AuthError::PersistenceFailed {
                detail: format!("secret: {e1}; metadata: {e2}"),
            })),
            (Err(e), Ok(())) | (Ok(()), Err(e)) => Err(e.into()),
        }
    }
}
