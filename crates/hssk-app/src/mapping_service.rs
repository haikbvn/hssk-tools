//! Per-module mapping profile resolution, seeding, defaults editing, and overlay filtering.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use hssk_jobs::operation::BatchMode;
use hssk_modules::traits::ClinicalModule;
use hssk_platform::config::Settings;
use hssk_platform::errors::{HsskError, MappingResolveError};
use hssk_schema::excel::template::TemplateMode;
use hssk_schema::mapping::{
    DefaultsSpec, MappingConfig, filter_delete_mapping, filter_update_mapping,
    parse_mapping_for_schema, save_record_defaults_for_schema, seed_default_mapping,
};

use crate::registry::DEFAULT_MODULE_ID;
use crate::session::extract_mapping_default_facility_from_config;

const BASE_MAPPING_FILENAME: &str = "mapping.yaml";
const BASE_EXAMPLE_FILENAME: &str = "mapping.example.yaml";
const UPDATE_OVERLAY_FILENAME: &str = "mapping.update.yaml";
const UPDATE_EXAMPLE_FILENAME: &str = "mapping.update.example.yaml";

/// Provenance of a resolved mapping or overlay YAML document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingSource {
    Explicit(PathBuf),
    ModuleConfig(PathBuf),
    WorkspaceConfig(PathBuf),
    ModuleDefault,
}

/// Resolved [`MappingConfig`] together with provenance metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedMapping {
    pub config: MappingConfig,
    pub source: MappingSource,
    pub overlay_source: Option<MappingSource>,
}

/// Resolves per-module mapping profiles (`module_config_dir` -> workspace `config/` -> module default).
#[derive(Debug, Clone)]
pub struct MappingProfileService {
    settings: Settings,
    workspace_config_dir: Option<PathBuf>,
}

impl MappingProfileService {
    /// Construct a service using the default workspace `config/` fallback directory.
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            workspace_config_dir: Some(PathBuf::from("config")),
        }
    }

    /// Override (or disable with `None`) the workspace `config/` fallback directory.
    pub fn with_workspace_config_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.workspace_config_dir = dir;
        self
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Active per-module `mapping.yaml` path under `settings.module_config_dir(module_id)`.
    pub fn active_mapping_path(&self, module_id: &str) -> Result<PathBuf, MappingResolveError> {
        self.settings
            .module_config_dir(module_id)
            .map(|dir| dir.join(BASE_MAPPING_FILENAME))
            .map_err(|err| map_config_dir_err(module_id, err))
    }

    /// Active per-module `mapping.update.yaml` path under `settings.module_config_dir(module_id)`.
    pub fn active_update_overlay_path(
        &self,
        module_id: &str,
    ) -> Result<PathBuf, MappingResolveError> {
        self.settings
            .module_config_dir(module_id)
            .map(|dir| dir.join(UPDATE_OVERLAY_FILENAME))
            .map_err(|err| map_config_dir_err(module_id, err))
    }

    /// Ensure `<module_config_dir>/mapping.yaml` exists by seeding `module.default_mapping_yaml()`.
    pub fn ensure_active_mapping_file(
        &self,
        module: &dyn ClinicalModule,
    ) -> Result<PathBuf, MappingResolveError> {
        let path = self.active_mapping_path(module.id())?;
        seed_default_mapping(&path, module.default_mapping_yaml())
            .map_err(|err| map_io_or_invalid(module.id(), err))?;
        Ok(path)
    }

    /// Ensure `<module_config_dir>/mapping.update.yaml` exists by seeding
    /// `module.default_update_overlay_yaml()`.
    pub fn ensure_active_update_overlay_file(
        &self,
        module: &dyn ClinicalModule,
    ) -> Result<PathBuf, MappingResolveError> {
        let path = self.active_update_overlay_path(module.id())?;
        seed_default_mapping(&path, module.default_update_overlay_yaml())
            .map_err(|err| map_io_or_invalid(module.id(), err))?;
        Ok(path)
    }

    fn resolve_base_yaml(
        &self,
        module: &dyn ClinicalModule,
        explicit_path: Option<&Path>,
    ) -> Result<(String, MappingSource, String), MappingResolveError> {
        let module_id = module.id();

        if let Some(path) = explicit_path {
            if !path.exists() {
                return Err(MappingResolveError::NotFound {
                    path: path.display().to_string(),
                });
            }
            let text = read_yaml_file(module_id, path)?;
            return Ok((
                text,
                MappingSource::Explicit(path.to_path_buf()),
                path.display().to_string(),
            ));
        }

        let module_path = self.active_mapping_path(module_id)?;
        if module_path.exists() {
            let text = read_yaml_file(module_id, &module_path)?;
            return Ok((
                text,
                MappingSource::ModuleConfig(module_path.clone()),
                module_path.display().to_string(),
            ));
        }

        if let Some(ws_path) =
            self.find_workspace_file(module_id, BASE_MAPPING_FILENAME, BASE_EXAMPLE_FILENAME)
        {
            let text = read_yaml_file(module_id, &ws_path)?;
            return Ok((
                text,
                MappingSource::WorkspaceConfig(ws_path.clone()),
                ws_path.display().to_string(),
            ));
        }

        Ok((
            module.default_mapping_yaml().to_string(),
            MappingSource::ModuleDefault,
            format!("<default:{module_id}>"),
        ))
    }

    fn resolve_overlay_yaml(
        &self,
        module: &dyn ClinicalModule,
    ) -> Result<(String, MappingSource), MappingResolveError> {
        let module_id = module.id();
        let module_overlay = self.active_update_overlay_path(module_id)?;
        if module_overlay.exists() {
            let text = read_yaml_file(module_id, &module_overlay)?;
            return Ok((text, MappingSource::ModuleConfig(module_overlay)));
        }

        if let Some(ws_overlay) =
            self.find_workspace_file(module_id, UPDATE_OVERLAY_FILENAME, UPDATE_EXAMPLE_FILENAME)
        {
            let text = read_yaml_file(module_id, &ws_overlay)?;
            return Ok((text, MappingSource::WorkspaceConfig(ws_overlay)));
        }

        Ok((
            module.default_update_overlay_yaml().to_string(),
            MappingSource::ModuleDefault,
        ))
    }

    fn find_workspace_file(
        &self,
        module_id: &str,
        primary_name: &str,
        example_name: &str,
    ) -> Option<PathBuf> {
        let ws_dir = self.workspace_config_dir.as_ref()?;
        let per_module_primary = ws_dir.join(module_id).join(primary_name);
        if per_module_primary.is_file() {
            return Some(per_module_primary);
        }
        let per_module_example = ws_dir.join(module_id).join(example_name);
        if per_module_example.is_file() {
            return Some(per_module_example);
        }
        if module_id == DEFAULT_MODULE_ID {
            let root_primary = ws_dir.join(primary_name);
            if root_primary.is_file() {
                return Some(root_primary);
            }
            let root_example = ws_dir.join(example_name);
            if root_example.is_file() {
                return Some(root_example);
            }
        }
        None
    }

    /// Resolve and validate the base mapping YAML for `module`.
    pub fn resolve_base_mapping(
        &self,
        module: &dyn ClinicalModule,
        explicit_path: Option<&Path>,
    ) -> Result<ResolvedMapping, MappingResolveError> {
        let (base_text, source, label) = self.resolve_base_yaml(module, explicit_path)?;
        let config = parse_mapping_for_schema(&base_text, None, module.schema(), &label)
            .map_err(|err| map_parse_err(module.id(), err))?;
        Ok(ResolvedMapping {
            config,
            source,
            overlay_source: None,
        })
    }

    /// Resolve, merge update overlay (when applicable), filter, and validate mapping for `mode`.
    pub fn resolve_for_mode(
        &self,
        module: &dyn ClinicalModule,
        mode: BatchMode,
        explicit_path: Option<&Path>,
    ) -> Result<ResolvedMapping, MappingResolveError> {
        let (base_text, source, label) = self.resolve_base_yaml(module, explicit_path)?;
        let (overlay_text, overlay_source) = match mode {
            BatchMode::Create => (None, None),
            BatchMode::Update | BatchMode::Delete => {
                let (ov, ov_src) = self.resolve_overlay_yaml(module)?;
                (Some(ov), Some(ov_src))
            }
        };

        let merged =
            parse_mapping_for_schema(&base_text, overlay_text.as_deref(), module.schema(), &label)
                .map_err(|err| map_parse_err(module.id(), err))?;

        let config = match mode {
            BatchMode::Create => merged,
            BatchMode::Update => {
                filter_update_mapping(&merged).map_err(|err| map_parse_err(module.id(), err))?
            }
            BatchMode::Delete => {
                filter_delete_mapping(&merged).map_err(|err| map_parse_err(module.id(), err))?
            }
        };

        Ok(ResolvedMapping {
            config,
            source,
            overlay_source,
        })
    }

    /// Resolve and filter mapping for [`TemplateMode`].
    pub fn resolve_for_template_mode(
        &self,
        module: &dyn ClinicalModule,
        mode: TemplateMode,
        explicit_path: Option<&Path>,
    ) -> Result<ResolvedMapping, MappingResolveError> {
        let batch_mode = match mode {
            TemplateMode::Create => BatchMode::Create,
            TemplateMode::Update => BatchMode::Update,
            TemplateMode::Delete => BatchMode::Delete,
        };
        self.resolve_for_mode(module, batch_mode, explicit_path)
    }

    /// Convenience helper returning only the resolved [`MappingConfig`] for `mode`.
    pub fn load_for_mode(
        &self,
        module: &dyn ClinicalModule,
        mode: BatchMode,
        explicit_path: Option<&Path>,
    ) -> Result<MappingConfig, MappingResolveError> {
        Ok(self.resolve_for_mode(module, mode, explicit_path)?.config)
    }

    /// Convenience helper returning only the resolved [`MappingConfig`] for `mode`.
    pub fn load_for_template_mode(
        &self,
        module: &dyn ClinicalModule,
        mode: TemplateMode,
        explicit_path: Option<&Path>,
    ) -> Result<MappingConfig, MappingResolveError> {
        Ok(self
            .resolve_for_template_mode(module, mode, explicit_path)?
            .config)
    }

    /// Read the active `defaults` section for `module`.
    pub fn read_record_defaults(
        &self,
        module: &dyn ClinicalModule,
        explicit_path: Option<&Path>,
    ) -> Result<DefaultsSpec, MappingResolveError> {
        Ok(self
            .resolve_base_mapping(module, explicit_path)?
            .config
            .defaults)
    }

    /// Losslessly save `defaults.medicalRecordInfo` and `defaults.normal_desc_value` into
    /// `<module_config_dir>/mapping.yaml`, seeding it first if absent.
    pub fn save_record_defaults(
        &self,
        module: &dyn ClinicalModule,
        record_info: &Map<String, Value>,
        normal_desc_value: &str,
    ) -> Result<PathBuf, MappingResolveError> {
        let path = self.ensure_active_mapping_file(module)?;
        save_record_defaults_for_schema(&path, record_info, normal_desc_value, module.schema())
            .map_err(|err| map_io_or_invalid(module.id(), err))?;
        Ok(path)
    }

    /// Best-effort extraction of `defaults.medicalRecordInfo.healthfacilitiesId`.
    pub fn extract_default_facility(
        &self,
        module: &dyn ClinicalModule,
        explicit_path: Option<&Path>,
    ) -> Option<String> {
        let resolved = self.resolve_base_mapping(module, explicit_path).ok()?;
        extract_mapping_default_facility_from_config(&resolved.config)
    }
}

fn read_yaml_file(module_id: &str, path: &Path) -> Result<String, MappingResolveError> {
    fs::read_to_string(path).map_err(|err| MappingResolveError::Io {
        module_id: module_id.to_string(),
        detail: format!("{}: {err}", path.display()),
    })
}

fn map_config_dir_err(module_id: &str, err: HsskError) -> MappingResolveError {
    MappingResolveError::Invalid {
        module_id: module_id.to_string(),
        detail: err.to_string(),
    }
}

fn map_parse_err(module_id: &str, err: HsskError) -> MappingResolveError {
    match err {
        HsskError::Io(io_err) => MappingResolveError::Io {
            module_id: module_id.to_string(),
            detail: io_err.to_string(),
        },
        other => MappingResolveError::Invalid {
            module_id: module_id.to_string(),
            detail: other.to_string(),
        },
    }
}

fn map_io_or_invalid(module_id: &str, err: HsskError) -> MappingResolveError {
    map_parse_err(module_id, err)
}
