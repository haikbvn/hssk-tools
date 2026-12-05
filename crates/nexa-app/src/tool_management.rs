//! Cross-surface tool management: discovery snapshots, enable/disable, pinning, sidebar ordering,
//! and lock-guarded non-destructive resets.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use nexa_platform::errors::NexaError;
use nexa_platform::events::Language;
use nexa_platform::lock::RunLock;
use nexa_platform::storage::ToolPreference;
use nexa_platform::ui_settings::UiSettings;
use nexa_sdk::{
    AuthRequirement, NexaTool, ToolAuthStatus, ToolCapabilities, ToolCategory, ToolContext,
    ToolDescriptor, ToolIcon, WorkflowDescriptor,
};

use crate::registry::ToolRegistry;

/// Direction to move an enabled tool within its sidebar group (`Pinned` or `ToolCategory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    Up,
    Down,
}

/// Non-destructive categories selectable for [`ToolManagementService::reset_tool`].
///
/// Resets **never** delete `ledger_entries`, `runs`, `export_presets`, or user `mapping*.yaml`
/// files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResetScope {
    pub cache: bool,
    pub preferences: bool,
    pub session: bool,
}

impl ToolResetScope {
    /// Safe default reset: clears cached catalogs and tool preferences/UI settings while keeping
    /// any saved provider session intact.
    pub const fn default_safe() -> Self {
        Self {
            cache: true,
            preferences: true,
            session: false,
        }
    }

    /// Clear cache, preferences/UI settings, and saved provider session credentials
    /// (still preserves `ledger_entries`, `runs`, and `mapping*.yaml`).
    pub const fn all() -> Self {
        Self {
            cache: true,
            preferences: true,
            session: true,
        }
    }

    /// Returns `true` when no reset categories are enabled.
    pub const fn is_empty(&self) -> bool {
        !self.cache && !self.preferences && !self.session
    }
}

/// Summary of state cleared by [`ToolManagementService::reset_tool`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResetSummary {
    pub tool_id: String,
    pub cleared_catalogs: usize,
    pub cleared_kv_entries: usize,
    pub cleared_ui_settings: bool,
    pub preferences_reset: bool,
    pub session_cleared: bool,
}

/// Combined registry metadata, SQLite curation preferences, live auth status, storage counts,
/// and directories for a single registered tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedToolSnapshot {
    pub descriptor: ToolDescriptor,
    pub display_name: String,
    pub description: String,
    pub enabled: bool,
    pub pinned: bool,
    pub sort_order: Option<i64>,
    pub registration_index: usize,
    pub auth_status: ToolAuthStatus,
    pub workflows: Vec<WorkflowDescriptor>,
    pub cached_catalog_count: usize,
    pub kv_entry_count: usize,
    pub config_dir: PathBuf,
    pub output_dir: PathBuf,
}

impl ManagedToolSnapshot {
    pub fn id(&self) -> &'static str {
        self.descriptor.id
    }

    pub fn cli_command(&self) -> &'static str {
        self.descriptor.cli_command
    }

    pub fn category(&self) -> ToolCategory {
        self.descriptor.category
    }

    pub fn icon(&self) -> ToolIcon {
        self.descriptor.icon
    }

    pub fn auth(&self) -> AuthRequirement {
        self.descriptor.auth
    }

    pub fn capabilities(&self) -> ToolCapabilities {
        self.descriptor.capabilities
    }
}

/// Cross-surface tool curation and maintenance service shared by `nexa-cli` and `nexa-gui`.
#[derive(Clone)]
pub struct ToolManagementService {
    ctx: ToolContext,
    registry: ToolRegistry,
}

impl ToolManagementService {
    pub fn new(ctx: ToolContext, registry: ToolRegistry) -> Self {
        Self { ctx, registry }
    }

    pub fn registry(&self) -> &ToolRegistry {
        &self.registry
    }

    pub fn context(&self) -> &ToolContext {
        &self.ctx
    }

    /// Build deterministically ordered snapshots for every registered tool.
    ///
    /// Ordered by sidebar group (`Pinned` first, then `PortalIntegrations`, `LocalUtilities`,
    /// `DataAndReports`), and within each group by `(sort_order.unwrap_or(i64::MAX), registration_index)`.
    pub fn list_snapshots(&self, lang: Language) -> Result<Vec<ManagedToolSnapshot>, NexaError> {
        let prefs = self.load_preference_map()?;
        let mut snapshots = Vec::with_capacity(self.registry.len());
        for (registration_index, tool) in self.registry.list().into_iter().enumerate() {
            let id = tool.descriptor().id;
            let pref = prefs.get(id);
            snapshots.push(self.build_snapshot(&tool, registration_index, pref, lang)?);
        }
        snapshots.sort_by_key(|snap| {
            (
                sidebar_group_rank(snap.pinned, snap.descriptor.category),
                snap.sort_order.unwrap_or(i64::MAX),
                snap.registration_index,
            )
        });
        Ok(snapshots)
    }

    /// Build a snapshot for a single registered tool, or return [`NexaError::UnknownTool`].
    pub fn get_snapshot(
        &self,
        tool_id: &str,
        lang: Language,
    ) -> Result<ManagedToolSnapshot, NexaError> {
        let tool = self.registry.resolve(tool_id)?;
        let registration_index = self.registry.registration_index(tool_id).unwrap_or(0);
        let pref = self.ctx.store.get_tool_preference(tool_id)?;
        self.build_snapshot(&tool, registration_index, pref.as_ref(), lang)
    }

    /// Return whether `tool_id` is enabled. Registered tools without a SQLite preference row
    /// default to `true`.
    pub fn is_enabled(&self, tool_id: &str) -> Result<bool, NexaError> {
        let _ = self.registry.resolve(tool_id)?;
        Ok(self
            .ctx
            .store
            .get_tool_preference(tool_id)?
            .map(|p| p.enabled)
            .unwrap_or(true))
    }

    /// Return `Ok(())` if `tool_id` is registered and enabled, [`NexaError::UnknownTool`] if
    /// unregistered, or [`NexaError::ToolDisabled`] if disabled.
    pub fn ensure_enabled(&self, tool_id: &str) -> Result<(), NexaError> {
        if !self.is_enabled(tool_id)? {
            return Err(NexaError::ToolDisabled {
                tool_id: tool_id.to_string(),
            });
        }
        Ok(())
    }

    /// Enable or disable `tool_id`, preserving its `pinned` flag and `sort_order`.
    ///
    /// Disabling acquires [`RunLock::acquire_for_tool`] so active CLI/GUI jobs cannot be disrupted.
    pub fn set_enabled(&self, tool_id: &str, enabled: bool) -> Result<(), NexaError> {
        let _ = self.registry.resolve(tool_id)?;
        let _lock = if !enabled {
            Some(RunLock::acquire_for_tool(&self.ctx.settings, tool_id)?)
        } else {
            None
        };

        let existing = self.ctx.store.get_tool_preference(tool_id)?;
        let updated = ToolPreference {
            tool_id: tool_id.to_string(),
            enabled,
            pinned: existing.as_ref().is_some_and(|p| p.pinned),
            sort_order: existing.and_then(|p| p.sort_order),
            updated_at: utc_now_iso8601(),
        };
        self.ctx.store.upsert_tool_preference(&updated)?;
        Ok(())
    }

    /// Pin or unpin `tool_id`, appending it to the end of its target sidebar group's `sort_order`.
    pub fn set_pinned(&self, tool_id: &str, pinned: bool) -> Result<(), NexaError> {
        let target_tool = self.registry.resolve(tool_id)?;
        let target_category = target_tool.descriptor().category;
        let prefs = self.load_preference_map()?;

        let target_existing = prefs.get(tool_id);
        let target_currently_pinned = target_existing.is_some_and(|p| p.pinned);
        if target_currently_pinned == pinned {
            return Ok(());
        }
        let target_enabled = target_existing.map(|p| p.enabled).unwrap_or(true);

        // Collect all existing peers already in the destination group (excluding `tool_id`),
        // ordered deterministically, then append `tool_id` at the end and normalize dense `0..N`.
        let mut group_entries: Vec<(String, bool, Option<i64>, usize)> = self
            .registry
            .list()
            .into_iter()
            .enumerate()
            .filter_map(|(reg_idx, tool)| {
                let desc = tool.descriptor();
                if desc.id == tool_id {
                    return None;
                }
                let pref = prefs.get(desc.id);
                let peer_pinned = pref.is_some_and(|p| p.pinned);
                let in_target_group = if pinned {
                    peer_pinned
                } else {
                    !peer_pinned && desc.category == target_category
                };
                if !in_target_group {
                    return None;
                }
                let peer_enabled = pref.map(|p| p.enabled).unwrap_or(true);
                let peer_order = pref.and_then(|p| p.sort_order);
                Some((desc.id.to_string(), peer_enabled, peer_order, reg_idx))
            })
            .collect();

        group_entries.sort_by_key(|(_, _, order, reg_idx)| (order.unwrap_or(i64::MAX), *reg_idx));

        let now = utc_now_iso8601();
        let mut batch: Vec<ToolPreference> = Vec::with_capacity(group_entries.len() + 1);
        for (idx, (peer_id, peer_enabled, _, _)) in group_entries.into_iter().enumerate() {
            batch.push(ToolPreference {
                tool_id: peer_id,
                enabled: peer_enabled,
                pinned,
                sort_order: Some(idx as i64),
                updated_at: now.clone(),
            });
        }
        batch.push(ToolPreference {
            tool_id: tool_id.to_string(),
            enabled: target_enabled,
            pinned,
            sort_order: Some(batch.len() as i64),
            updated_at: now,
        });

        self.ctx.store.upsert_tool_preferences_batch(&batch)?;
        Ok(())
    }

    /// Return `(can_move_up, can_move_down)` for `tool_id` among enabled peers in its sidebar group.
    ///
    /// Disabled tools are omitted from the sidebar and return `(false, false)`.
    pub fn can_move_in_sidebar(&self, tool_id: &str) -> Result<(bool, bool), NexaError> {
        let Some((peers, pos, _)) = self.enabled_sidebar_peers(tool_id)? else {
            return Ok((false, false));
        };
        Ok((pos > 0, pos + 1 < peers.len()))
    }

    /// Move an enabled tool one step `Up` or `Down` within its sidebar group (`Pinned` or
    /// `ToolCategory`), normalizing dense `0..N` `sort_order` via
    /// [`nexa_platform::storage::StateStore::upsert_tool_preferences_batch`].
    ///
    /// Returns `Ok(true)` if the tool moved, or `Ok(false)` if disabled or already at the boundary.
    pub fn move_in_sidebar(&self, tool_id: &str, dir: MoveDirection) -> Result<bool, NexaError> {
        let Some((mut peers, pos, group_pinned)) = self.enabled_sidebar_peers(tool_id)? else {
            return Ok(false);
        };

        let swap_idx = match dir {
            MoveDirection::Up => {
                if pos == 0 {
                    return Ok(false);
                }
                pos - 1
            }
            MoveDirection::Down => {
                if pos + 1 >= peers.len() {
                    return Ok(false);
                }
                pos + 1
            }
        };

        peers.swap(pos, swap_idx);

        let now = utc_now_iso8601();
        let batch: Vec<ToolPreference> = peers
            .into_iter()
            .enumerate()
            .map(|(idx, peer_id)| ToolPreference {
                tool_id: peer_id,
                enabled: true,
                pinned: group_pinned,
                sort_order: Some(idx as i64),
                updated_at: now.clone(),
            })
            .collect();

        self.ctx.store.upsert_tool_preferences_batch(&batch)?;
        Ok(true)
    }

    /// Perform a lock-guarded, non-destructive reset of `tool_id` according to `scope`.
    ///
    /// Acquires [`RunLock::acquire_for_tool`] before mutating state. Never deletes
    /// `ledger_entries`, `runs`, `export_presets`, or user `mapping*.yaml` files.
    pub fn reset_tool(
        &self,
        tool_id: &str,
        scope: ToolResetScope,
    ) -> Result<ToolResetSummary, NexaError> {
        let tool = self.registry.resolve(tool_id)?;
        let _lock = RunLock::acquire_for_tool(&self.ctx.settings, tool_id)?;

        let mut summary = ToolResetSummary {
            tool_id: tool_id.to_string(),
            cleared_catalogs: 0,
            cleared_kv_entries: 0,
            cleared_ui_settings: false,
            preferences_reset: false,
            session_cleared: false,
        };

        if scope.is_empty() {
            return Ok(summary);
        }

        if scope.cache {
            summary.cleared_catalogs = self.ctx.store.delete_catalogs_for_tool(tool_id)?;
        }

        if scope.preferences {
            summary.cleared_kv_entries = self.ctx.store.clear_tool_kv(tool_id)?;

            let mut ui = UiSettings::load(&self.ctx.settings)?;
            if ui.tool_settings.remove(tool_id).is_some() {
                ui.save(&self.ctx.settings)?;
                summary.cleared_ui_settings = true;
            }

            if let Some(existing) = self.ctx.store.get_tool_preference(tool_id)? {
                if existing.enabled {
                    self.ctx.store.delete_tool_preference(tool_id)?;
                } else {
                    let preserved_disabled = ToolPreference {
                        tool_id: tool_id.to_string(),
                        enabled: false,
                        pinned: false,
                        sort_order: None,
                        updated_at: utc_now_iso8601(),
                    };
                    self.ctx.store.upsert_tool_preference(&preserved_disabled)?;
                }
            }
            summary.preferences_reset = true;
        }

        if scope.session {
            tool.clear_session(&self.ctx)?;
            summary.session_cleared = true;
        }

        Ok(summary)
    }

    fn load_preference_map(&self) -> Result<HashMap<String, ToolPreference>, NexaError> {
        let list = self.ctx.store.list_tool_preferences()?;
        Ok(list
            .into_iter()
            .map(|pref| (pref.tool_id.clone(), pref))
            .collect())
    }

    fn build_snapshot(
        &self,
        tool: &Arc<dyn NexaTool>,
        registration_index: usize,
        pref: Option<&ToolPreference>,
        lang: Language,
    ) -> Result<ManagedToolSnapshot, NexaError> {
        let descriptor = tool.descriptor();
        let tool_id = descriptor.id;
        Ok(ManagedToolSnapshot {
            descriptor,
            display_name: tool.display_name(lang).to_string(),
            description: tool.description(lang).to_string(),
            enabled: pref.map(|p| p.enabled).unwrap_or(true),
            pinned: pref.is_some_and(|p| p.pinned),
            sort_order: pref.and_then(|p| p.sort_order),
            registration_index,
            auth_status: tool.auth_status(&self.ctx),
            workflows: tool.workflows(lang),
            cached_catalog_count: self.ctx.store.count_catalogs_for_tool(tool_id)?,
            kv_entry_count: self.ctx.store.count_tool_kv(tool_id)?,
            config_dir: self.ctx.settings.tool_config_dir(tool_id)?,
            output_dir: self.ctx.settings.tool_output_dir(tool_id)?,
        })
    }

    /// Resolve the ordered list of enabled peer `tool_id`s in the same sidebar group as `tool_id`,
    /// along with `tool_id`'s index and whether the group is the `Pinned` group.
    ///
    /// Returns `Ok(None)` when `tool_id` is currently disabled.
    fn enabled_sidebar_peers(
        &self,
        tool_id: &str,
    ) -> Result<Option<(Vec<String>, usize, bool)>, NexaError> {
        let target_tool = self.registry.resolve(tool_id)?;
        let target_category = target_tool.descriptor().category;
        let prefs = self.load_preference_map()?;

        let target_pref = prefs.get(tool_id);
        let target_enabled = target_pref.map(|p| p.enabled).unwrap_or(true);
        if !target_enabled {
            return Ok(None);
        }
        let target_pinned = target_pref.is_some_and(|p| p.pinned);

        let mut peers: Vec<(String, Option<i64>, usize)> = self
            .registry
            .list()
            .into_iter()
            .enumerate()
            .filter_map(|(reg_idx, tool)| {
                let desc = tool.descriptor();
                let pref = prefs.get(desc.id);
                let enabled = pref.map(|p| p.enabled).unwrap_or(true);
                if !enabled {
                    return None;
                }
                let pinned = pref.is_some_and(|p| p.pinned);
                let same_group = if target_pinned {
                    pinned
                } else {
                    !pinned && desc.category == target_category
                };
                if !same_group {
                    return None;
                }
                let sort_order = pref.and_then(|p| p.sort_order);
                Some((desc.id.to_string(), sort_order, reg_idx))
            })
            .collect();

        peers.sort_by_key(|(_, order, reg_idx)| (order.unwrap_or(i64::MAX), *reg_idx));

        let ids: Vec<String> = peers.into_iter().map(|(id, _, _)| id).collect();
        let Some(pos) = ids.iter().position(|id| id == tool_id) else {
            return Ok(None);
        };
        Ok(Some((ids, pos, target_pinned)))
    }
}

fn category_rank(category: ToolCategory) -> u8 {
    match category {
        ToolCategory::PortalIntegrations => 1,
        ToolCategory::LocalUtilities => 2,
        ToolCategory::DataAndReports => 3,
    }
}

fn sidebar_group_rank(pinned: bool, category: ToolCategory) -> u8 {
    if pinned { 0 } else { category_rank(category) }
}

/// Format current wall-clock UTC time as RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`) without extra deps.
fn utc_now_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil_from_days algorithm (days since 1970-01-01).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_reset_scope_presets() {
        let empty = ToolResetScope::default();
        assert!(empty.is_empty());

        let safe = ToolResetScope::default_safe();
        assert!(safe.cache);
        assert!(safe.preferences);
        assert!(!safe.session);
        assert!(!safe.is_empty());

        let all = ToolResetScope::all();
        assert!(all.cache);
        assert!(all.preferences);
        assert!(all.session);
        assert!(!all.is_empty());
    }

    #[test]
    fn utc_now_iso8601_formats_rfc3339_timestamp() {
        let ts = utc_now_iso8601();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z'));
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[7..8], "-");
        assert_eq!(&ts[10..11], "T");
        assert_eq!(&ts[13..14], ":");
        assert_eq!(&ts[16..17], ":");
    }
}
