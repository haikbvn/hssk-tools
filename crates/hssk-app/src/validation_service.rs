//! Offline mapping and Excel workbook validation service.

use std::path::Path;

use hssk_jobs::operation::BatchMode;
use hssk_modules::traits::ClinicalModule;
use hssk_platform::errors::HsskError;
use hssk_platform::events::Msg;
use hssk_schema::excel::coerce::{RowResult as CoercedRow, coerce_row};
use hssk_schema::excel::reader;
use hssk_schema::mapping::{MappingConfig, validate_mapping};

use crate::mapping_service::MappingProfileService;

/// Summary of an offline workbook validation & cell coercion pass.
#[derive(Debug, Clone)]
pub struct ValidationReport {
    pub module_id: String,
    pub total_rows: usize,
    pub valid_rows: usize,
    pub invalid_rows: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub rows_with_warnings: usize,
    pub header_warnings: Vec<Msg>,
    pub rows: Vec<CoercedRow>,
}

impl ValidationReport {
    /// Returns `true` when zero rows failed validation or coercion.
    pub fn is_ok(&self) -> bool {
        self.invalid_rows == 0
    }

    /// Iterator over rows that contain at least one coercion/validation error.
    pub fn error_rows(&self) -> impl Iterator<Item = &CoercedRow> {
        self.rows.iter().filter(|r| !r.ok())
    }

    /// Iterator over rows that contain at least one soft warning.
    pub fn warning_rows(&self) -> impl Iterator<Item = &CoercedRow> {
        self.rows.iter().filter(|r| !r.warnings.is_empty())
    }
}

/// Offline mapping + Excel cell validation & coercion service.
#[derive(Debug, Default, Clone, Copy)]
pub struct ValidationService;

impl ValidationService {
    /// Validate `mapping` against `module.schema()`, read `input_path`, and coerce every row.
    pub fn validate_workbook(
        module: &dyn ClinicalModule,
        input_path: &Path,
        mapping: &MappingConfig,
    ) -> Result<ValidationReport, HsskError> {
        validate_mapping(mapping, module.schema())?;

        let mut header_warnings = Vec::new();
        let raw_rows = reader::read_rows(
            input_path,
            mapping,
            Some(|msg: Msg| header_warnings.push(msg)),
        )?;

        let mut valid_rows = 0usize;
        let mut invalid_rows = 0usize;
        let mut error_count = 0usize;
        let mut warning_count = 0usize;
        let mut rows_with_warnings = 0usize;
        let mut rows = Vec::with_capacity(raw_rows.len());

        for raw in &raw_rows {
            let coerced = coerce_row(raw, mapping, module.schema());
            if coerced.ok() {
                valid_rows += 1;
            } else {
                invalid_rows += 1;
                error_count += coerced.errors.len();
            }
            if !coerced.warnings.is_empty() {
                rows_with_warnings += 1;
                warning_count += coerced.warnings.len();
            }
            rows.push(coerced);
        }

        Ok(ValidationReport {
            module_id: module.id().to_string(),
            total_rows: raw_rows.len(),
            valid_rows,
            invalid_rows,
            error_count,
            warning_count,
            rows_with_warnings,
            header_warnings,
            rows,
        })
    }

    /// Resolve active mapping for `(module, mode, explicit_mapping)` and validate `input_path`.
    pub fn validate_with_profile(
        profile_service: &MappingProfileService,
        module: &dyn ClinicalModule,
        mode: BatchMode,
        input_path: &Path,
        explicit_mapping: Option<&Path>,
    ) -> Result<ValidationReport, HsskError> {
        let mapping = profile_service.load_for_mode(module, mode, explicit_mapping)?;
        Self::validate_workbook(module, input_path, &mapping)
    }
}
