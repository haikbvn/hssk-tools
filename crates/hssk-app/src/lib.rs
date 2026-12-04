//! Application facade and services shared by `hssk-cli` and `hssk-gui`.
//!
//! Frontends depend only on `hssk-app` and `hssk-platform` (never on `hssk-modules`,
//! `hssk-jobs`, or `hssk-schema` directly).

pub mod autofill_service;
pub mod batch_service;
pub mod export_preset_service;
pub mod history_service;
pub mod mapping_service;
pub mod registry;
pub mod session;
pub mod validation_service;

// ── Re-exported application services ─────────────────────────────────────────
pub use autofill_service::{
    AutofillService, AutofillSummary, MEDICAL_RECORDS_GET_ALL_PATH, default_autofilled_output_path,
};
pub use batch_service::{
    BatchRunRequest, BatchService, CatalogSyncStatus, TemplateCatalogOptions,
    TemplateGenerationResult,
};
pub use export_preset_service::ExportPresetService;
pub use history_service::{HistoryService, RunArtifacts, RunHistoryEntry};
pub use mapping_service::{MappingProfileService, MappingSource, ResolvedMapping};
pub use registry::{DEFAULT_MODULE_ID, ModuleRegistry};
pub use session::{
    FacilityReadiness, FacilitySource, RestoredSession, SessionService, check_facility_readiness,
    extract_mapping_default_facility_from_config, has_resolved_facility_id, resolve_facility_id,
};
pub use validation_service::{ValidationReport, ValidationService};

// ── Re-exported auth contracts (`hssk-platform`) ─────────────────────────────
pub use hssk_platform::auth::SigninOutcome;

// ── Re-exported job contracts (`hssk-jobs`) ──────────────────────────────────
pub use hssk_jobs::export_runner::{
    ExportCallbacks, ExportEta, ExportItem, ExportJob, ExportOptions, ExportPage, ExportProgress,
    ExportRunner,
};
pub use hssk_jobs::lock::RunLock;
pub use hssk_jobs::mode::{ExecutionMode, LiveConfirmation};
pub use hssk_jobs::operation::{
    BatchMode, BatchOperation, CoercedRow, EarlyOutcome, PreparedRow, SendOutcome,
};
pub use hssk_jobs::report::{ReportContext, ReportSink};
pub use hssk_jobs::runner::{
    BatchRunner, Callbacks, ProgressCallback, RowCallback, RowOutcome, RowResult, RunOptions,
    RunOutcome, RunSummary, estimate_batch_seconds, is_failed_status, status_token,
    token_expiry_warning_from_exp,
};

// ── Re-exported module contracts (`hssk-modules`) ────────────────────────────
pub use hssk_modules::catalogs::{
    CATALOG_KEY_EXAM_TYPES, ExamTypeOption, builtin_exam_types, filter_exam_types_group3,
    parse_exam_types_json,
};
pub use hssk_modules::health_checkup::HealthCheckupModule;
pub use hssk_modules::medical_history::MedicalHistoryModule;
pub use hssk_modules::traits::{
    ClinicalModule, ExportModule, GuideSection, ModuleCapabilities, NavGroup,
};

// ── Re-exported schema & mapping contracts (`hssk-schema`) ───────────────────
pub use hssk_schema::excel::coerce::{RowResult as CoercedRowResult, coerce_row};
pub use hssk_schema::excel::export_writer::ExportFormat;
pub use hssk_schema::excel::failed_rows::{ERROR_COLUMN_HEADER, FAILED_ROWS_FILENAME};
pub use hssk_schema::excel::reader::{
    CellValue, OFFICIAL_FACILITY_COLUMN_HEADER, RawRow, make_dedup_key, read_rows,
};
pub use hssk_schema::excel::template::{TemplateMode, TemplateOptions, make_template};
pub use hssk_schema::mapping::{
    ColumnSpec, ColumnType, ComputedBmi, ComputedSpec, DefaultsSpec, IdentifierSpec, MappingConfig,
    MultiMatchPolicy, SearchSpec, filter_delete_mapping, filter_update_mapping, load_mapping,
    load_mapping_for_schema, merge_overlay_yaml, parse_mapping_for_schema, parse_mapping_str,
    save_record_defaults, save_record_defaults_for_schema, seed_default_mapping, validate_mapping,
};
pub use hssk_schema::schema::{
    ExampleVal, ExampleValKind, ExportSource, FieldDefault, FieldGroup, FieldKind, FieldMeta,
    FieldSection, RecordSchema, find_field, is_valid_target,
};
