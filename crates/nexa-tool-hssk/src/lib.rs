//! Self-contained HSSK (`hososuckhoe.com.vn`) tool plugin for Nexa.
//!
//! Re-exports all batch, tabular, schema, and HSSK service contracts required by
//! `nexa-cli` and `nexa-gui` so frontends never depend directly on `nexa-batch`,
//! `nexa-tabular`, `rusqlite`, `calamine`, `rust_xlsxwriter`, or `reqwest`.

pub mod api;
pub mod auth;
pub mod catalogs;
pub mod config;
pub mod health_checkup;
pub mod patient;
pub mod services;
pub mod tool;
pub mod traits;

// ── Tool registration & configuration ────────────────────────────────────────
pub use config::{
    DEFAULT_BASE_URL, DEFAULT_LOGIN_URL, DEFAULT_TOKEN_EXP_SKEW, HSSK_PROVIDER_ID, HsskConfig,
    HsskUiSettings, RECENT_FILES_LIMIT,
};
pub use tool::{HSSK_PROVIDER_NAME, HSSK_TOOL_ID, HsskTool};

// ── Re-exported HSSK services & runtime ──────────────────────────────────────
pub use services::{
    AutofillSummary, BatchRunRequest, CatalogSyncStatus, DEFAULT_MODULE_ID, FacilityReadiness,
    FacilitySource, HsskAutofillService, HsskBatchService, HsskExportPresetService,
    HsskMappingService, HsskPendingReviewService, HsskSessionService, HsskToolRuntime,
    HsskValidationService, MEDICAL_RECORDS_GET_ALL_PATH, MappingSource, ModuleRegistry,
    PendingCheckAbort, PendingCheckReport, PendingResolution, PendingResolutionReport,
    PendingReviewItem, PortalCheckStatus, ResolvedMapping, RestoredSession, TemplateCatalogOptions,
    TemplateGenerationResult, ValidationReport, check_facility_readiness,
    default_autofilled_output_path, extract_mapping_default_facility_from_config,
    has_resolved_facility_id, resolve_facility_id,
};

// ── Re-exported HSSK auth & API contracts ────────────────────────────────────
pub use api::{HsskApiClient, extract_record_id, find_patient_list};
pub use auth::{
    AuthSession, HSSK_PROFILE_METADATA_KEY, HSSK_TOKEN_SECRET_KEY, HsskAuthClient, ProfileData,
    ProfileOutcome, SigninChallenge, SigninOutcome, clear_profile, hssk_vault, load_profile,
    save_profile,
};

// ── Re-exported clinical module & catalog contracts ──────────────────────────
pub use catalogs::{
    CATALOG_KEY_EXAM_TYPES, ExamTypeOption, builtin_exam_types, filter_exam_types_group3,
    parse_exam_types_json,
};
pub use health_checkup::HealthCheckupModule;
pub use traits::{ClinicalModule, ExportModule, GuideSection, ModuleCapabilities, NavGroup};

// ── Re-exported job contracts (`nexa-batch`) ─────────────────────────────────
pub use nexa_batch::RunLock;
pub use nexa_batch::export_runner::{
    ExportCallbacks, ExportEta, ExportItem, ExportJob, ExportOptions, ExportPage, ExportProgress,
    ExportRunner,
};
pub use nexa_batch::mode::{ExecutionMode, LiveConfirmation};
pub use nexa_batch::operation::{
    BatchMode, BatchOperation, CoercedRow, EarlyOutcome, NoopTransport, PreparedRow, SendOutcome,
};
pub use nexa_batch::report::{ReportContext, ReportSink};
pub use nexa_batch::runner::{
    BatchRunner, Callbacks, ProgressCallback, RowCallback, RowOutcome, RowResult, RunOptions,
    RunOutcome, RunSummary, estimate_batch_seconds, is_failed_status, status_token,
    token_expiry_warning_from_exp,
};

// ── Re-exported schema & mapping contracts (`nexa-tabular`) ──────────────────
pub use nexa_platform::storage::FAILED_ROWS_FILENAME;
pub use nexa_tabular::excel::coerce::{RowResult as CoercedRowResult, coerce_row};
pub use nexa_tabular::excel::export_writer::ExportFormat;
pub use nexa_tabular::excel::failed_rows::ERROR_COLUMN_HEADER;
pub use nexa_tabular::excel::reader::{
    CellValue, OFFICIAL_FACILITY_COLUMN_HEADER, RawRow, make_dedup_key, read_rows,
};
pub use nexa_tabular::excel::template::{TemplateMode, TemplateOptions, make_template};
pub use nexa_tabular::mapping::{
    ColumnSpec, ColumnType, ComputedBmi, ComputedSpec, DefaultsSpec, IdentifierSpec, MappingConfig,
    MultiMatchPolicy, SearchSpec, filter_delete_mapping, filter_update_mapping, load_mapping,
    load_mapping_for_schema, merge_overlay_yaml, parse_mapping_for_schema, parse_mapping_str,
    save_record_defaults, save_record_defaults_for_schema, seed_default_mapping, validate_mapping,
};
pub use nexa_tabular::schema::{
    ExampleVal, ExampleValKind, ExportSource, FieldDefault, FieldGroup, FieldKind, FieldMeta,
    FieldSection, RecordSchema, find_field, is_valid_target,
};
