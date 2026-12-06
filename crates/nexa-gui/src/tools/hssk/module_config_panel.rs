use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::IndexPath;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::time_field::{
    HourCycle, TimeField, TimeFieldEvent, TimeFieldState, TimePrecision,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, EventEmitter, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, relative, rems,
};
use nexa_platform::config::write_atomic;
use nexa_platform::errors::{MappingResolveError, NexaError};
use nexa_platform::events::Language;
use nexa_tool_hssk::{
    BatchMode, ClinicalModule, ExamTypeOption, HsskMappingService, MappingConfig, ProfileData,
    parse_mapping_for_schema,
};
use serde_json::{Map, Number, Value};

use crate::i18n::{TextKey, format_mapping_error, record_field_label, tr};
use crate::shared::async_bridge::spawn_tokio_once_in;
use crate::shared::components::{BannerAction, ErrorBanner, ErrorBannerKind};
use crate::shared::theme::{recessed_bg, strong_border, surface_tint};
use crate::shell::root::AppServices;
use crate::tools::NavTarget;
use crate::tools::hssk::controllers::{HsskSessionController, SessionEvent};

/// Pending switch/navigation target held while prompting to discard unsaved config edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingConfigDiscard {
    Mode(BatchMode),
    Guide,
    Nav(NavTarget),
}

/// Events emitted by [`ModuleConfigPanel`] to its enclosing [`BatchWorkspaceView`](super::batch_workspace::BatchWorkspaceView).
#[derive(Debug, Clone)]
pub enum ModuleConfigEvent {
    MappingUpdated,
    DiscardConfirmed(PendingConfigDiscard),
}

/// Comma-separated widget text -> trimmed, non-empty list.
pub fn split_list_text(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// Convert widget-space record strings/booleans into save-space JSON values matching `reference`.
///
/// - Any key that is a `Value::Array` in `reference` has comma-separated text split into a JSON array of strings.
/// - Any key that is an integer/float `Value::Number` in `reference` is parsed back into a `Value::Number` if valid.
/// - Any key that is a `Value::Bool` in `reference` preserves boolean values.
pub fn coerce_record_values(
    record_info: &Map<String, Value>,
    reference: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, val) in record_info {
        let coerced = match (val, reference.get(key)) {
            (Value::String(s), Some(Value::Array(_))) => {
                Value::Array(split_list_text(s).into_iter().map(Value::String).collect())
            }
            (Value::String(s), Some(Value::Number(ref_num))) => {
                let trimmed = s.trim();
                if ref_num.is_i64() || ref_num.is_u64() {
                    trimmed
                        .parse::<i64>()
                        .map(|n| Value::Number(Number::from(n)))
                        .unwrap_or_else(|_| Value::String(trimmed.to_string()))
                } else {
                    trimmed
                        .replace(',', ".")
                        .parse::<f64>()
                        .ok()
                        .and_then(Number::from_f64)
                        .map(Value::Number)
                        .unwrap_or_else(|| Value::String(trimmed.to_string()))
                }
            }
            _ => val.clone(),
        };
        out.insert(key.clone(), coerced);
    }
    out
}

/// Select dropdown option for `defaults.medicalRecordInfo.typeOfExamination`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExamTypeSelectItem {
    pub id: i64,
    pub label: SharedString,
}

impl SelectItem for ExamTypeSelectItem {
    type Value = i64;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.id
    }
}

/// Format an examination type option label as `"{name} ({id})"` (or `"{id}"` when `name` is empty).
pub fn format_exam_type_label(id: i64, name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        id.to_string()
    } else {
        format!("{trimmed} ({id})")
    }
}

/// Build `Select` items from `groupType == 3` catalog options, appending any custom saved
/// `current_code` that is missing from the catalog so existing configurations are preserved.
pub fn build_exam_type_select_items(
    options: &[ExamTypeOption],
    current_code: Option<i64>,
) -> Vec<ExamTypeSelectItem> {
    let mut items: Vec<ExamTypeSelectItem> = options
        .iter()
        .map(|opt| ExamTypeSelectItem {
            id: opt.id,
            label: format_exam_type_label(opt.id, &opt.name).into(),
        })
        .collect();
    if let Some(code) = current_code
        && !items.iter().any(|item| item.id == code)
    {
        items.push(ExamTypeSelectItem {
            id: code,
            label: code.to_string().into(),
        });
    }
    items
}

/// Resolve a saved `typeOfExamination` value (numeric id or non-numeric name/code string)
/// against `options` before falling back to `i64` parsing.
pub fn resolve_exam_type_code(val: &Value, options: &[ExamTypeOption]) -> Option<i64> {
    match val {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok())),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            let needle = trimmed.to_lowercase();
            if let Some(opt) = options.iter().find(|opt| {
                opt.name.trim().to_lowercase() == needle
                    || opt
                        .code
                        .as_deref()
                        .is_some_and(|c| c.trim().to_lowercase() == needle)
                    || opt.id.to_string() == trimmed
            }) {
                return Some(opt.id);
            }
            trimmed.parse::<i64>().ok()
        }
        _ => None,
    }
}

/// Save `defaults.medicalRecordInfo`, rewriting `<workflow_config_dir>/mapping.yaml` from
/// `module.default_mapping_yaml()` first when `restored_from_defaults` is `true` so saving
/// after restoring defaults over a corrupt file on disk recovers cleanly.
pub fn save_restored_record_defaults(
    mapping_service: &HsskMappingService,
    module: &dyn ClinicalModule,
    record_info: &Map<String, Value>,
    restored_from_defaults: bool,
) -> Result<std::path::PathBuf, MappingResolveError> {
    if restored_from_defaults {
        let path = mapping_service.active_mapping_path(module.id())?;
        write_atomic(&path, module.default_mapping_yaml().as_bytes(), false).map_err(|err| {
            MappingResolveError::Io {
                module_id: module.id().to_string(),
                detail: format!("{}: {err}", path.display()),
            }
        })?;
    }
    mapping_service.save_record_defaults(module, record_info)
}

/// Parse `"HH:mm"` or `"HH:mm:ss"` into a valid [`jiff::civil::Time`] with seconds truncated to `0`.
pub fn parse_hh_mm(raw: &str) -> Option<jiff::civil::Time> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split(':');
    let h_str = parts.next()?;
    let m_str = parts.next()?;
    let s_str = parts.next();
    if parts.next().is_some() {
        return None;
    }
    if h_str.is_empty()
        || m_str.is_empty()
        || !h_str.bytes().all(|b| b.is_ascii_digit())
        || !m_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let hour: i8 = h_str.parse().ok()?;
    let minute: i8 = m_str.parse().ok()?;
    let second: i8 = match s_str {
        Some(s) => {
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()?
        }
        None => 0,
    };
    let _ = jiff::civil::Time::new(hour, minute, second, 0).ok()?;
    jiff::civil::Time::new(hour, minute, 0, 0).ok()
}

/// Format a [`jiff::civil::Time`] as `"HH:mm"`.
pub fn format_hh_mm(time: jiff::civil::Time) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

/// Snapshot of the Record Defaults editor values for pure dirty tracking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordPrefsSnapshot {
    pub fields: Vec<(String, RecordFieldValue)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordFieldValue {
    Text(String),
    Bool(bool),
    Int(i64),
}

/// Pure dirty-state coordinator for [`ModuleConfigPanel`] (unit-tested independently).
#[derive(Debug, Clone, Default)]
pub struct RecordDirtyTracker {
    pub snapshot: Option<RecordPrefsSnapshot>,
    pub has_valid_mapping: bool,
}

impl RecordDirtyTracker {
    pub fn is_dirty(&self, current: Option<&RecordPrefsSnapshot>) -> bool {
        if !self.has_valid_mapping {
            return false;
        }
        match (&self.snapshot, current) {
            (None, Some(_)) => true,
            (Some(snap), Some(cur)) => snap != cur,
            _ => false,
        }
    }

    pub fn mark_clean(&mut self, current: Option<RecordPrefsSnapshot>) {
        if self.has_valid_mapping {
            self.snapshot = current;
        }
    }
}

/// Pure decision helper for guarding mode/navigation switches when unsaved config edits exist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigDiscardGuard {
    pending: Option<PendingConfigDiscard>,
}

impl ConfigDiscardGuard {
    /// Request switching to `target`. Returns `Some(target)` if switching can proceed
    /// immediately (form is clean), or `None` if the discard prompt must be shown first.
    pub fn request(
        &mut self,
        target: PendingConfigDiscard,
        is_dirty: bool,
    ) -> Option<PendingConfigDiscard> {
        if !is_dirty {
            self.pending = None;
            Some(target)
        } else {
            self.pending = Some(target);
            None
        }
    }

    pub fn cancel(&mut self) {
        self.pending = None;
    }

    pub fn take_pending(&mut self) -> Option<PendingConfigDiscard> {
        self.pending.take()
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }
}

enum FieldControl {
    Text(Entity<InputState>),
    Bool(bool),
    ExamTypeSelect(Entity<SelectState<Vec<ExamTypeSelectItem>>>),
    OptionalTime {
        enabled: bool,
        state: Entity<TimeFieldState>,
    },
}

struct RecordFieldEntry {
    key: String,
    control: FieldControl,
}

#[derive(Debug, Clone)]
enum FeedbackBanner {
    Error(String),
}

/// Determine whether the advanced YAML configuration section should be expanded.
pub fn should_show_yaml_section(yaml_expanded: bool, has_mapping_error: bool) -> bool {
    yaml_expanded || has_mapping_error
}

/// Per-module Configuration panel (`Cấu hình` tab inside [`BatchWorkspaceView`](super::batch_workspace::BatchWorkspaceView)):
/// `defaults.medicalRecordInfo` schema editor + collapsible advanced mapping YAML file actions.
pub struct ModuleConfigPanel {
    services: AppServices,
    session: Entity<HsskSessionController>,
    module: Arc<dyn ClinicalModule>,
    lang: Language,

    mapping: Option<MappingConfig>,
    mapping_error: Option<String>,
    facility_label: String,
    exam_type_options: Vec<ExamTypeOption>,
    exam_type_sync_gen: u64,
    record_fields: Vec<RecordFieldEntry>,
    yaml_expanded: bool,

    tracker: RecordDirtyTracker,
    discard_guard: ConfigDiscardGuard,
    restored_from_defaults: bool,
    feedback: Option<FeedbackBanner>,
    _session_sub: Subscription,
    _record_subs: Vec<Subscription>,
}

impl EventEmitter<ModuleConfigEvent> for ModuleConfigPanel {}

impl ModuleConfigPanel {
    pub fn new(
        lang: Language,
        services: AppServices,
        session: Entity<HsskSessionController>,
        module_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hssk_rt = services.runtime.hssk();
        let module = hssk_rt
            .registry()
            .get(module_id)
            .unwrap_or_else(|| hssk_rt.registry().default_module());
        let exam_type_options = hssk_rt.batch_service().load_cached_exam_types();
        let session_sub = cx.subscribe(&session, |this, _, ev: &SessionEvent, cx| {
            if matches!(
                ev,
                SessionEvent::Authenticated { .. }
                    | SessionEvent::ProfileRefreshed(_)
                    | SessionEvent::SignedOut
            ) {
                let profile = this.session.read(cx).profile().cloned();
                this.refresh_facility_label_from(profile.as_ref());
                cx.notify();
            }
        });

        let mut panel = Self {
            services,
            session,
            module,
            lang,
            mapping: None,
            mapping_error: None,
            facility_label: tr(lang, TextKey::PhNotLoggedIn).to_string(),
            exam_type_options,
            exam_type_sync_gen: 0,
            record_fields: Vec::new(),
            yaml_expanded: false,
            tracker: RecordDirtyTracker::default(),
            discard_guard: ConfigDiscardGuard::default(),
            restored_from_defaults: false,
            feedback: None,
            _session_sub: session_sub,
            _record_subs: Vec::new(),
        };
        panel.load_record_tab_from_disk(true, window, cx);
        panel.sync_exam_types_in_background(window, cx);
        panel
    }

    pub fn on_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_facility_label(cx);
        self.sync_exam_types_in_background(window, cx);
        cx.notify();
    }

    pub fn reload_after_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exam_type_options = self
            .services
            .runtime
            .hssk()
            .batch_service()
            .load_cached_exam_types();
        self.discard_guard.cancel();
        self.feedback = None;
        self.load_record_tab_from_disk(true, window, cx);
        self.refresh_facility_label(cx);
        cx.notify();
    }

    pub fn set_language(&mut self, lang: Language, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
            self.refresh_facility_label(cx);
            cx.notify();
        }
    }

    pub fn set_module(&mut self, module_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.module.id() == module_id {
            return;
        }
        let registry = self.services.runtime.hssk().registry();
        self.module = registry
            .get(module_id)
            .unwrap_or_else(|| registry.default_module());
        self.discard_guard.cancel();
        self.feedback = None;
        self.load_record_tab_from_disk(true, window, cx);
        self.sync_exam_types_in_background(window, cx);
        cx.notify();
    }

    fn sync_exam_types_in_background(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.exam_type_sync_gen = self.exam_type_sync_gen.wrapping_add(1);
        let sync_gen = self.exam_type_sync_gen;
        let hssk_rt = self.services.runtime.hssk();
        let skew = hssk_rt.config().token_exp_skew;
        let token = self
            .session
            .read(cx)
            .token()
            .filter(|t| t.is_valid(skew))
            .map(|t| t.token.clone());
        let batch_service = hssk_rt.batch_service().clone();
        let tokio_rt = self.services.tokio_rt.clone();

        spawn_tokio_once_in(
            tokio_rt,
            window,
            cx,
            async move {
                batch_service
                    .sync_exam_types_async(token.as_deref(), false)
                    .await
            },
            move |this, options, window, cx| {
                if this.exam_type_sync_gen != sync_gen {
                    return;
                }
                this.exam_type_options = options;
                for entry in &this.record_fields {
                    if entry.key == "typeOfExamination"
                        && let FieldControl::ExamTypeSelect(sel) = &entry.control
                    {
                        let selected = sel.read(cx).selected_value().copied();
                        let new_items =
                            build_exam_type_select_items(&this.exam_type_options, selected);
                        sel.update(cx, |state, cx| {
                            state.set_items(new_items, window, cx);
                            if let Some(code) = selected {
                                state.set_selected_value(&code, window, cx);
                            }
                        });
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        let cur = self.current_record_snapshot(cx);
        self.tracker.is_dirty(cur.as_ref())
    }

    pub fn prompt_discard_for(&mut self, pending: PendingConfigDiscard, cx: &mut Context<Self>) {
        let dirty = self.is_dirty(cx);
        if let Some(immediate) = self.discard_guard.request(pending, dirty) {
            cx.emit(ModuleConfigEvent::DiscardConfirmed(immediate));
        } else {
            cx.notify();
        }
    }

    pub fn discard_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_dirty(cx) {
            self.load_record_tab_from_disk(true, window, cx);
        }
        self.discard_guard.cancel();
        self.feedback = None;
        cx.notify();
    }

    fn refresh_facility_label(&mut self, cx: &App) {
        let profile = self.session.read(cx).profile().cloned();
        self.refresh_facility_label_from(profile.as_ref());
    }

    fn refresh_facility_label_from(&mut self, session_profile: Option<&ProfileData>) {
        let disk_profile;
        let profile = match session_profile {
            Some(p) => Some(p),
            None => {
                disk_profile = self
                    .services
                    .runtime
                    .hssk()
                    .session_service()
                    .load_cached_profile();
                disk_profile.as_ref()
            }
        };
        self.facility_label = profile
            .map(|p| p.identity_label())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tr(self.lang, TextKey::PhNotLoggedIn).to_string());
    }

    fn open_mapping_file(&mut self, cx: &mut Context<Self>) {
        match self
            .services
            .runtime
            .hssk()
            .mapping_service()
            .ensure_active_mapping_file(self.module.as_ref())
        {
            Ok(path) => {
                let _ = open::that_detached(&path);
            }
            Err(err) => {
                self.feedback = Some(FeedbackBanner::Error(format!(
                    "{}: {}",
                    tr(self.lang, TextKey::DlgMappingError),
                    format_mapping_error(self.lang, &err)
                )));
                cx.notify();
            }
        }
    }

    fn open_update_mapping_file(&mut self, cx: &mut Context<Self>) {
        match self
            .services
            .runtime
            .hssk()
            .mapping_service()
            .ensure_active_update_overlay_file(self.module.as_ref())
        {
            Ok(path) => {
                let _ = open::that_detached(&path);
            }
            Err(err) => {
                self.feedback = Some(FeedbackBanner::Error(format!(
                    "{}: {}",
                    tr(self.lang, TextKey::DlgMappingError),
                    format_mapping_error(self.lang, &err)
                )));
                cx.notify();
            }
        }
    }

    fn reload_mapping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.discard_guard.cancel();
        self.load_record_tab_from_disk(true, window, cx);
        self.feedback = None;
        if self.mapping_error.is_none() {
            window.push_notification(
                Notification::success(tr(self.lang, TextKey::CfgMappingReloaded)),
                cx,
            );
        }
        cx.emit(ModuleConfigEvent::MappingUpdated);
        cx.notify();
    }

    fn load_record_tab_from_disk(
        &mut self,
        reset_snapshot: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restored_from_defaults = false;
        let loaded = self
            .services
            .runtime
            .hssk()
            .mapping_service()
            .resolve_base_mapping(self.module.as_ref(), None)
            .map(|resolved| resolved.config)
            .map_err(|err| format_mapping_error(self.lang, &err));
        self.populate_record_widgets(loaded, reset_snapshot, window, cx);
    }

    fn restore_record_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.discard_guard.cancel();
        self.feedback = None;
        let parsed: Result<MappingConfig, String> = parse_mapping_for_schema(
            self.module.default_mapping_yaml(),
            None,
            self.module.schema(),
            "<default>",
        )
        .map_err(|e: NexaError| e.to_string());
        self.restored_from_defaults = parsed.is_ok();
        self.populate_record_widgets(parsed, false, window, cx);
        cx.notify();
    }

    fn populate_record_widgets(
        &mut self,
        result: Result<MappingConfig, String>,
        reset_snapshot: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.record_fields.clear();
        self._record_subs.clear();

        let mapping = match result {
            Ok(m) => {
                self.mapping_error = None;
                m
            }
            Err(err) => {
                self.mapping = None;
                self.mapping_error = Some(err);
                self.tracker.has_valid_mapping = false;
                if reset_snapshot {
                    self.tracker.snapshot = None;
                }
                return;
            }
        };

        let profile = self.session.read(cx).profile().cloned().or_else(|| {
            self.services
                .runtime
                .hssk()
                .session_service()
                .load_cached_profile()
        });
        self.facility_label = profile
            .as_ref()
            .map(|p| p.identity_label())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tr(self.lang, TextKey::PhNotLoggedIn).to_string());

        for (key, val) in &mapping.defaults.medical_record_info {
            if key == "healthfacilitiesId" {
                continue;
            }
            let control = if key == "typeOfExamination" {
                let current_code = resolve_exam_type_code(val, &self.exam_type_options);
                let items = build_exam_type_select_items(&self.exam_type_options, current_code);
                let selected_index = current_code.and_then(|code| {
                    items
                        .iter()
                        .position(|item| item.id == code)
                        .map(|row| IndexPath::default().row(row))
                });
                let select_state = cx.new(|cx| SelectState::new(items, selected_index, window, cx));
                let sub = cx.subscribe_in(
                    &select_state,
                    window,
                    |this, _, ev: &SelectEvent<Vec<ExamTypeSelectItem>>, _, cx| {
                        if matches!(ev, SelectEvent::Confirm(_)) {
                            this.feedback = None;
                            cx.notify();
                        }
                    },
                );
                self._record_subs.push(sub);
                FieldControl::ExamTypeSelect(select_state)
            } else if key == "examinationHour" {
                let parsed = match val {
                    Value::String(s) => parse_hh_mm(s),
                    _ => None,
                };
                let enabled = parsed.is_some();
                let initial_time = parsed.unwrap_or_else(|| jiff::civil::time(8, 0, 0, 0));
                let state = cx.new(|cx| {
                    let mut st = TimeFieldState::new(window, cx)
                        .precision(TimePrecision::Minute)
                        .hour_cycle(HourCycle::H23);
                    st.set_time(initial_time, window, cx);
                    st
                });
                let sub = cx.subscribe_in(&state, window, |this, _, ev: &TimeFieldEvent, _, cx| {
                    if matches!(ev, TimeFieldEvent::Change(_)) {
                        this.feedback = None;
                        cx.notify();
                    }
                });
                self._record_subs.push(sub);
                FieldControl::OptionalTime { enabled, state }
            } else {
                match val {
                    Value::Bool(b) => FieldControl::Bool(*b),
                    Value::Array(items) => {
                        let joined = items
                            .iter()
                            .map(|v| match v {
                                Value::String(s) => s.clone(),
                                other => other.to_string(),
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        let input = cx.new(|cx| {
                            let mut st = InputState::new(window, cx);
                            st.set_value(joined, window, cx);
                            st
                        });
                        let sub =
                            cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
                                if matches!(ev, InputEvent::Change) {
                                    this.feedback = None;
                                    cx.notify();
                                }
                            });
                        self._record_subs.push(sub);
                        FieldControl::Text(input)
                    }
                    Value::Number(n) => {
                        let text = n.to_string();
                        let input = cx.new(|cx| {
                            let mut st = InputState::new(window, cx);
                            st.set_value(text, window, cx);
                            st
                        });
                        let sub =
                            cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
                                if matches!(ev, InputEvent::Change) {
                                    this.feedback = None;
                                    cx.notify();
                                }
                            });
                        self._record_subs.push(sub);
                        FieldControl::Text(input)
                    }
                    other => {
                        let mut text = match other {
                            Value::Null => String::new(),
                            Value::String(s) => s.clone(),
                            _ => other.to_string(),
                        };
                        let mut placeholder = String::new();
                        if key == "doctorName"
                            && let Some(ref prof) = profile
                            && !prof.display_name.is_empty()
                        {
                            if text.is_empty() {
                                text = prof.display_name.clone();
                            }
                            placeholder = match self.lang {
                                Language::Vi => format!("(từ tài khoản: {})", prof.display_name),
                                Language::En => format!("(from account: {})", prof.display_name),
                            };
                        }
                        let input = cx.new(|cx| {
                            let mut st = InputState::new(window, cx);
                            if !placeholder.is_empty() {
                                st = st.placeholder(placeholder);
                            }
                            st.set_value(text, window, cx);
                            st
                        });
                        let sub =
                            cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
                                if matches!(ev, InputEvent::Change) {
                                    this.feedback = None;
                                    cx.notify();
                                }
                            });
                        self._record_subs.push(sub);
                        FieldControl::Text(input)
                    }
                }
            };
            self.record_fields.push(RecordFieldEntry {
                key: key.clone(),
                control,
            });
        }

        self.mapping = Some(mapping);
        self.tracker.has_valid_mapping = true;
        if reset_snapshot {
            self.tracker.snapshot = self.current_record_snapshot(cx);
        }
    }

    fn current_record_snapshot(&self, cx: &App) -> Option<RecordPrefsSnapshot> {
        self.mapping.as_ref()?;
        let fields = self
            .record_fields
            .iter()
            .map(|entry| {
                let val = match &entry.control {
                    FieldControl::Text(e) => {
                        RecordFieldValue::Text(e.read(cx).value().trim().to_string())
                    }
                    FieldControl::Bool(b) => RecordFieldValue::Bool(*b),
                    FieldControl::ExamTypeSelect(sel) => sel
                        .read(cx)
                        .selected_value()
                        .copied()
                        .map(RecordFieldValue::Int)
                        .unwrap_or_else(|| RecordFieldValue::Text(String::new())),
                    FieldControl::OptionalTime { enabled, state } => {
                        if *enabled {
                            RecordFieldValue::Text(format_hh_mm(state.read(cx).time()))
                        } else {
                            RecordFieldValue::Text(String::new())
                        }
                    }
                };
                (entry.key.clone(), val)
            })
            .collect();
        Some(RecordPrefsSnapshot { fields })
    }

    fn save_record_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let cur_rec = self.current_record_snapshot(cx);
        if !self.tracker.is_dirty(cur_rec.as_ref()) {
            return true;
        }

        if let (Some(mapping), Some(rec_snap)) = (&self.mapping, &cur_rec) {
            let mut raw_map = Map::new();
            for (key, val) in &rec_snap.fields {
                let json_val = match val {
                    RecordFieldValue::Text(s) => Value::String(s.clone()),
                    RecordFieldValue::Bool(b) => Value::Bool(*b),
                    RecordFieldValue::Int(n) => Value::Number(Number::from(*n)),
                };
                raw_map.insert(key.clone(), json_val);
            }
            let coerced = coerce_record_values(&raw_map, &mapping.defaults.medical_record_info);
            let mapping_svc = self.services.runtime.hssk().mapping_service();
            match save_restored_record_defaults(
                mapping_svc,
                self.module.as_ref(),
                &coerced,
                self.restored_from_defaults,
            ) {
                Ok(_path) => {
                    self.restored_from_defaults = false;
                    if let Ok(resolved) =
                        mapping_svc.resolve_base_mapping(self.module.as_ref(), None)
                    {
                        self.mapping = Some(resolved.config);
                    }
                }
                Err(err) => {
                    let detail = format_mapping_error(self.lang, &err);
                    let msg = match self.lang {
                        Language::Vi => format!(
                            "Không thể lưu giá trị mặc định hồ sơ: {detail}\nCác thay đổi vẫn còn ở đây — hãy khắc phục rồi bấm Lưu thay đổi lại."
                        ),
                        Language::En => format!(
                            "Could not save record defaults: {detail}\nYour edits remain here — fix the issue and press Save changes again."
                        ),
                    };
                    self.feedback = Some(FeedbackBanner::Error(msg));
                    cx.notify();
                    return false;
                }
            }
        }

        self.tracker.mark_clean(cur_rec);
        self.feedback = None;
        window.push_notification(
            Notification::success(tr(self.lang, TextKey::MsgPrefsApplied)),
            cx,
        );
        cx.emit(ModuleConfigEvent::MappingUpdated);
        cx.notify();
        true
    }

    fn render_advanced_yaml_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let recessed = recessed_bg(theme);
        let border = theme.border;
        let has_mapping_error = self.mapping_error.is_some();
        let expanded = should_show_yaml_section(self.yaml_expanded, has_mapping_error);
        let caps = self.module.capabilities();
        let supports_overlay = caps.supports_update || caps.supports_delete;
        let toggle_label = tr(
            lang,
            if expanded {
                TextKey::BtnHideAdvancedYaml
            } else {
                TextKey::BtnShowAdvancedYaml
            },
        );

        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Icon::new(IconName::SlidersHorizontal)
                                    .with_size(Size::XSmall)
                                    .text_color(theme.muted_foreground),
                            )
                            .child(section_heading(
                                tr(lang, TextKey::GrpAdvancedYaml),
                                theme.muted_foreground,
                            )),
                    )
                    .child(
                        Button::new("cfg-toggle-advanced-yaml")
                            .ghost()
                            .compact()
                            .small()
                            .when(!expanded, |b| b.icon(IconName::ChevronRight))
                            .label(toggle_label)
                            .disabled(has_mapping_error)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.yaml_expanded = !this.yaml_expanded;
                                cx.notify();
                            })),
                    ),
            )
            .when(expanded, |this| {
                this.child(
                    v_flex()
                        .p_3p5()
                        .gap_3()
                        .rounded(theme.radius_tokens().lg)
                        .border_1()
                        .border_color(border)
                        .bg(recessed)
                        .child(
                            div()
                                .text_xs()
                                .line_height(relative(1.5))
                                .text_color(theme.muted_foreground)
                                .child(tr(lang, TextKey::NoteMappingFiles)),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("cfg-open-mapping")
                                        .secondary()
                                        .compact()
                                        .small()
                                        .icon(IconName::FileText)
                                        .label(tr(lang, TextKey::BtnOpenMapping))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_mapping_file(cx);
                                        })),
                                )
                                .when(supports_overlay, |flex| {
                                    flex.child(
                                        Button::new("cfg-open-update-mapping")
                                            .secondary()
                                            .compact()
                                            .small()
                                            .icon(IconName::FileText)
                                            .label(tr(lang, TextKey::BtnOpenUpdateMapping))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_update_mapping_file(cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("cfg-reload-mapping")
                                        .secondary()
                                        .compact()
                                        .small()
                                        .icon(IconName::RefreshCw)
                                        .label(tr(lang, TextKey::BtnReloadMapping))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.reload_mapping(window, cx);
                                        })),
                                ),
                        ),
                )
            })
    }

    fn render_record_defaults_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let recessed = recessed_bg(theme);
        let border = theme.border;

        if let Some(ref err) = self.mapping_error {
            let msg = match lang {
                Language::Vi => format!(
                    "Không thể tải file mapping: {err}\n\nHãy sửa file bằng nút 'Mở file mapping.yaml' bên dưới hoặc bấm Khôi phục mặc định."
                ),
                Language::En => format!(
                    "Cannot load mapping file: {err}\n\nFix it via 'Open mapping' below or click Restore record defaults."
                ),
            };
            let view = cx.entity().downgrade();
            return v_flex()
                .gap_3()
                .child(
                    ErrorBanner::new(ErrorBannerKind::Error, msg).action(BannerAction {
                        id: "cfg-restore-broken-mapping".into(),
                        label: tr(lang, TextKey::BtnRestoreRecordDefaults).into(),
                        icon: Some(IconName::RotateCcw),
                        on_click: std::rc::Rc::new(move |window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.restore_record_defaults(window, cx);
                            });
                        }),
                    }),
                )
                .into_any_element();
        }

        let total_fields = self.record_fields.len();
        let radius_lg = theme.radius_tokens().lg;
        let radius_md = theme.radius_tokens().md;

        v_flex()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .line_height(relative(1.5))
                    .text_color(theme.muted_foreground)
                    .child(tr(lang, TextKey::NoteRecordDefaults)),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(section_heading(
                        tr(lang, TextKey::GrpRecordDefaults),
                        theme.muted_foreground,
                    ))
                    .child(
                        v_flex()
                            .rounded(radius_lg)
                            .border_1()
                            .border_color(border)
                            .bg(recessed)
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_4()
                                    .px_3p5()
                                    .py_2p5()
                                    .when(total_fields > 0, |el| {
                                        el.border_b_1().border_color(border)
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.foreground)
                                            .child(record_field_label("healthfacilitiesId", lang)),
                                    )
                                    .child(
                                        h_flex()
                                            .id("cfg-facility-locked")
                                            .items_center()
                                            .gap_1p5()
                                            .max_w_72()
                                            .px_2p5()
                                            .py_1()
                                            .rounded(radius_md)
                                            .border_1()
                                            .border_color(strong_border(theme))
                                            .bg(theme.popover)
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tr(lang, TextKey::TipFacilityLocked))
                                                    .build(window, cx)
                                            })
                                            .child(
                                                Icon::new(IconName::ShieldCheck)
                                                    .with_size(Size::XSmall)
                                                    .text_color(theme.muted_foreground),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family(theme.mono_font_family.clone())
                                                    .child(self.facility_label.clone()),
                                            ),
                                    ),
                            )
                            .children(self.record_fields.iter().enumerate().map(|(idx, entry)| {
                                let label = record_field_label(&entry.key, lang);
                                let is_last = idx + 1 == total_fields;
                                let control_el = match &entry.control {
                                    FieldControl::Text(input) => div()
                                        .w_72()
                                        .flex_shrink_0()
                                        .child(Input::new(input).with_size(Size::Small))
                                        .into_any_element(),
                                    FieldControl::Bool(checked) => {
                                        let key = entry.key.clone();
                                        Switch::new(ElementId::Name(
                                            format!("cfg-rec-bool-{}", entry.key).into(),
                                        ))
                                        .checked(*checked)
                                        .accessibility_label(label.clone())
                                        .on_change(cx.listener(move |this, val: &bool, _, cx| {
                                            if let Some(f) =
                                                this.record_fields.iter_mut().find(|f| f.key == key)
                                            {
                                                f.control = FieldControl::Bool(*val);
                                                this.feedback = None;
                                                cx.notify();
                                            }
                                        }))
                                        .into_any_element()
                                    }
                                    FieldControl::ExamTypeSelect(select_state) => div()
                                        .w_72()
                                        .flex_shrink_0()
                                        .child(
                                            Select::new(select_state)
                                                .id("cfg-rec-type-of-exam")
                                                .with_size(Size::Small)
                                                .accessibility_label(label.clone()),
                                        )
                                        .into_any_element(),
                                    FieldControl::OptionalTime { enabled, state } => {
                                        let key = entry.key.clone();
                                        let state_for_toggle = state.clone();
                                        h_flex()
                                            .w_72()
                                            .flex_shrink_0()
                                            .items_center()
                                            .justify_end()
                                            .gap_2()
                                            .child(
                                                Switch::new("cfg-rec-exam-hour-toggle")
                                                    .checked(*enabled)
                                                    .accessibility_label(label.clone())
                                                    .on_change(cx.listener(
                                                        move |this, val: &bool, window, cx| {
                                                            if let Some(f) = this
                                                                .record_fields
                                                                .iter_mut()
                                                                .find(|f| f.key == key)
                                                                && let FieldControl::OptionalTime {
                                                                    enabled,
                                                                    ..
                                                                } = &mut f.control
                                                            {
                                                                *enabled = *val;
                                                                if *val {
                                                                    state_for_toggle.update(
                                                                        cx,
                                                                        |st, cx| {
                                                                            st.focus(window, cx);
                                                                        },
                                                                    );
                                                                }
                                                                this.feedback = None;
                                                                cx.notify();
                                                            }
                                                        },
                                                    )),
                                            )
                                            .child(
                                                TimeField::new(state)
                                                    .with_size(Size::Small)
                                                    .disabled(!*enabled),
                                            )
                                            .into_any_element()
                                    }
                                };

                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_4()
                                    .px_3p5()
                                    .py_2p5()
                                    .when(!is_last, |el| el.border_b_1().border_color(border))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.foreground)
                                            .child(label),
                                    )
                                    .child(control_el)
                            })),
                    ),
            )
            .into_any_element()
    }
}

fn section_heading(title: &'static str, color: gpui_kit::Hsla) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(title)
}

impl Render for ModuleConfigPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (popover_bg, recessed, border_color, fg, warning, is_dark, radius_full) = {
            let theme = cx.theme();
            (
                theme.popover,
                recessed_bg(theme),
                theme.border,
                theme.foreground,
                theme.warning,
                theme.is_dark(),
                theme.radius_full(),
            )
        };
        let lang = self.lang;
        let dirty = self.is_dirty(cx);
        let has_discard_prompt = self.discard_guard.has_pending();

        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            .bg(popover_bg)
            .child(
                div()
                    .id("module-config-body-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(rems(42.5))
                            .mx_auto()
                            .px_6()
                            .py_5()
                            .gap_4()
                            .when_some(self.feedback.clone(), |this, fb| {
                                let FeedbackBanner::Error(msg) = fb;
                                let view = cx.entity().downgrade();
                                this.child(
                                    ErrorBanner::new(ErrorBannerKind::Error, msg).on_dismiss(
                                        "cfg-feedback-dismiss",
                                        move |_, cx| {
                                            let _ = view.update(cx, |v, cx| {
                                                v.feedback = None;
                                                cx.notify();
                                            });
                                        },
                                    ),
                                )
                            })
                            .child(self.render_record_defaults_section(cx))
                            .child(self.render_advanced_yaml_section(cx)),
                    ),
            )
            .when(has_discard_prompt, |this| {
                let discard_text = tr(lang, TextKey::MsgDiscardChanges).replace('\n', " ");
                this.child(
                    h_flex()
                        .min_h_11()
                        .flex_shrink_0()
                        .px_4()
                        .py_2()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2p5()
                        .border_t_1()
                        .border_color(warning.alpha(0.45))
                        .bg(surface_tint(warning, is_dark))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .with_size(Size::XSmall)
                                        .text_color(warning),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .child(discard_text),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("cfg-discard-keep")
                                        .secondary()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnKeepEditing))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.discard_guard.cancel();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("cfg-discard-confirm")
                                        .danger()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnDiscard))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let pending = this.discard_guard.take_pending();
                                            this.discard_edits(window, cx);
                                            if let Some(pending) = pending {
                                                cx.emit(ModuleConfigEvent::DiscardConfirmed(
                                                    pending,
                                                ));
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("cfg-discard-save")
                                        .primary()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnSaveChanges))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if this.save_record_defaults(window, cx)
                                                && let Some(pending) =
                                                    this.discard_guard.take_pending()
                                            {
                                                cx.emit(ModuleConfigEvent::DiscardConfirmed(
                                                    pending,
                                                ));
                                            }
                                        })),
                                ),
                        ),
                )
            })
            .when(!has_discard_prompt, |this| {
                this.child(
                    h_flex()
                        .min_h_11()
                        .flex_shrink_0()
                        .px_4()
                        .py_2()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .border_t_1()
                        .border_color(border_color)
                        .bg(recessed)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    Button::new("cfg-restore-defaults")
                                        .ghost()
                                        .compact()
                                        .small()
                                        .icon(IconName::RotateCcw)
                                        .label(tr(lang, TextKey::BtnRestoreRecordDefaults))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.restore_record_defaults(window, cx);
                                        })),
                                )
                                .when(dirty, |el| {
                                    el.child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div().size_1p5().rounded(radius_full).bg(warning),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(warning)
                                                    .child(tr(lang, TextKey::UnsavedChangesBanner)),
                                            ),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("cfg-discard-changes")
                                        .secondary()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnDiscardChanges))
                                        .disabled(!dirty)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.discard_edits(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("cfg-save-changes")
                                        .primary()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnSaveChanges))
                                        .disabled(!dirty)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let _ = this.save_record_defaults(window, cx);
                                        })),
                                ),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_tool_hssk::HSSK_TOOL_ID;
    use serde_json::json;

    #[test]
    fn split_list_text_and_coerce_record_values_match_contract() {
        assert_eq!(
            split_list_text(" 0000 - Bình thường , I10 - Tăng huyết áp ,  "),
            vec!["0000 - Bình thường", "I10 - Tăng huyết áp"]
        );
        assert!(split_list_text(" , , ").is_empty());

        let mut reference = Map::new();
        reference.insert(
            "diagnosesDischargeList".to_string(),
            json!(["0000 - Bình thường"]),
        );
        reference.insert("typeOfExamination".to_string(), json!(100));
        reference.insert("weight".to_string(), json!(60.5));
        reference.insert("isActive".to_string(), json!(true));
        reference.insert("doctorName".to_string(), json!("Bác sĩ A"));

        let mut edited = Map::new();
        edited.insert(
            "diagnosesDischargeList".to_string(),
            Value::String("A01, B02, ".to_string()),
        );
        edited.insert(
            "typeOfExamination".to_string(),
            Value::String("200".to_string()),
        );
        edited.insert("weight".to_string(), Value::String("62,5".to_string()));
        edited.insert("isActive".to_string(), Value::Bool(false));
        edited.insert(
            "doctorName".to_string(),
            Value::String("Bác sĩ B".to_string()),
        );

        let coerced = coerce_record_values(&edited, &reference);
        assert_eq!(
            coerced.get("diagnosesDischargeList"),
            Some(&json!(["A01", "B02"]))
        );
        assert_eq!(coerced.get("typeOfExamination"), Some(&json!(200)));
        assert_eq!(coerced.get("weight"), Some(&json!(62.5)));
        assert_eq!(coerced.get("isActive"), Some(&json!(false)));
        assert_eq!(coerced.get("doctorName"), Some(&json!("Bác sĩ B")));
    }

    #[test]
    fn record_dirty_tracker_handles_clean_dirty_and_broken_mapping_recovery() {
        let base_rec = RecordPrefsSnapshot {
            fields: vec![
                ("doctorName".to_string(), RecordFieldValue::Text("A".into())),
                ("isActive".to_string(), RecordFieldValue::Bool(true)),
                ("typeOfExamination".to_string(), RecordFieldValue::Int(100)),
            ],
        };

        let mut tracker = RecordDirtyTracker {
            snapshot: Some(base_rec.clone()),
            has_valid_mapping: true,
        };

        assert!(!tracker.is_dirty(Some(&base_rec)));

        let mut modified_rec = base_rec.clone();
        modified_rec.fields[0].1 = RecordFieldValue::Text("B".into());
        assert!(tracker.is_dirty(Some(&modified_rec)));

        let mut bool_modified = base_rec.clone();
        bool_modified.fields[1].1 = RecordFieldValue::Bool(false);
        assert!(tracker.is_dirty(Some(&bool_modified)));

        let mut int_modified = base_rec.clone();
        int_modified.fields[2].1 = RecordFieldValue::Int(15);
        assert!(tracker.is_dirty(Some(&int_modified)));

        tracker.mark_clean(Some(modified_rec.clone()));
        assert!(!tracker.is_dirty(Some(&modified_rec)));

        tracker.snapshot = None;
        assert!(tracker.is_dirty(Some(&modified_rec)));

        tracker.has_valid_mapping = false;
        assert!(!tracker.is_dirty(Some(&modified_rec)));
        tracker.mark_clean(Some(modified_rec.clone()));
        assert!(tracker.snapshot.is_none());
    }

    #[test]
    fn format_exam_type_label_formats_named_and_unnamed_codes() {
        assert_eq!(
            format_exam_type_label(100, "Khám sức khỏe"),
            "Khám sức khỏe (100)"
        );
        assert_eq!(
            format_exam_type_label(15, "  Khám sức khỏe định kỳ  "),
            "Khám sức khỏe định kỳ (15)"
        );
        assert_eq!(format_exam_type_label(999, ""), "999");
        assert_eq!(format_exam_type_label(999, "   "), "999");
    }

    #[test]
    fn build_exam_type_select_items_preserves_custom_saved_code() {
        let options = vec![
            ExamTypeOption {
                id: 100,
                group_type: Some(3),
                code: None,
                name: "Khám sức khỏe".to_string(),
            },
            ExamTypeOption {
                id: 15,
                group_type: Some(3),
                code: None,
                name: "Khám sức khỏe định kỳ".to_string(),
            },
        ];

        let existing = build_exam_type_select_items(&options, Some(100));
        assert_eq!(existing.len(), 2);
        assert_eq!(existing[0].id, 100);
        assert_eq!(existing[0].label, "Khám sức khỏe (100)");

        let with_custom = build_exam_type_select_items(&options, Some(999));
        assert_eq!(with_custom.len(), 3);
        assert_eq!(
            with_custom[2],
            ExamTypeSelectItem {
                id: 999,
                label: "999".into(),
            }
        );

        let none = build_exam_type_select_items(&options, None);
        assert_eq!(none.len(), 2);
    }

    #[test]
    fn parse_and_format_hh_mm_handle_valid_and_invalid_inputs() {
        assert_eq!(parse_hh_mm("08:30"), Some(jiff::civil::time(8, 30, 0, 0)));
        assert_eq!(
            parse_hh_mm("23:59:45"),
            Some(jiff::civil::time(23, 59, 0, 0))
        );
        assert_eq!(parse_hh_mm(" 00:00 "), Some(jiff::civil::time(0, 0, 0, 0)));

        assert_eq!(parse_hh_mm(""), None);
        assert_eq!(parse_hh_mm("   "), None);
        assert_eq!(parse_hh_mm("24:00"), None);
        assert_eq!(parse_hh_mm("12:60"), None);
        assert_eq!(parse_hh_mm("12:30:60"), None);
        assert_eq!(parse_hh_mm("invalid"), None);
        assert_eq!(parse_hh_mm("+8:00"), None);
        assert_eq!(parse_hh_mm("08:30:00:00"), None);

        assert_eq!(format_hh_mm(jiff::civil::time(8, 5, 42, 0)), "08:05");
        assert_eq!(format_hh_mm(jiff::civil::time(23, 59, 0, 0)), "23:59");
    }

    #[test]
    fn config_discard_guard_blocks_mode_and_nav_only_when_dirty() {
        let mut guard = ConfigDiscardGuard::default();
        assert!(!guard.has_pending());

        assert_eq!(
            guard.request(PendingConfigDiscard::Mode(BatchMode::Update), false),
            Some(PendingConfigDiscard::Mode(BatchMode::Update))
        );
        assert_eq!(
            guard.request(PendingConfigDiscard::Nav(NavTarget::History), false),
            Some(PendingConfigDiscard::Nav(NavTarget::History))
        );
        assert!(!guard.has_pending());

        assert_eq!(
            guard.request(PendingConfigDiscard::Mode(BatchMode::Delete), true),
            None
        );
        assert!(guard.has_pending());

        guard.cancel();
        assert!(!guard.has_pending());
        assert_eq!(guard.take_pending(), None);

        assert_eq!(
            guard.request(PendingConfigDiscard::Guide, false),
            Some(PendingConfigDiscard::Guide)
        );
        assert_eq!(guard.request(PendingConfigDiscard::Guide, true), None);
        assert_eq!(guard.take_pending(), Some(PendingConfigDiscard::Guide));
        assert!(!guard.has_pending());

        let tool_target = NavTarget::tool(HSSK_TOOL_ID, Some("health-checkup".to_string()));
        assert_eq!(
            guard.request(PendingConfigDiscard::Nav(tool_target.clone()), true),
            None
        );
        assert_eq!(
            guard.take_pending(),
            Some(PendingConfigDiscard::Nav(tool_target))
        );
        assert!(!guard.has_pending());
    }

    #[test]
    fn advanced_yaml_disclosure_stays_collapsed_unless_toggled_or_errored() {
        assert!(!should_show_yaml_section(false, false));
        assert!(should_show_yaml_section(true, false));
        assert!(should_show_yaml_section(false, true));
        assert!(should_show_yaml_section(true, true));
    }

    #[test]
    fn resolve_exam_type_code_resolves_names_codes_ids_and_numeric_strings() {
        let options = vec![
            ExamTypeOption {
                id: 100,
                group_type: Some(3),
                code: Some("KSK".to_string()),
                name: "Khám sức khỏe".to_string(),
            },
            ExamTypeOption {
                id: 15,
                group_type: Some(3),
                code: Some("KSK_DK".to_string()),
                name: "Khám sức khỏe định kỳ".to_string(),
            },
        ];

        assert_eq!(
            resolve_exam_type_code(&json!("Khám sức khỏe"), &options),
            Some(100)
        );
        assert_eq!(
            resolve_exam_type_code(&json!("  khám sức khỏe định kỳ "), &options),
            Some(15)
        );
        assert_eq!(resolve_exam_type_code(&json!(" ksk "), &options), Some(100));
        assert_eq!(resolve_exam_type_code(&json!("15"), &options), Some(15));
        assert_eq!(resolve_exam_type_code(&json!("999"), &options), Some(999));
        assert_eq!(resolve_exam_type_code(&json!(100), &options), Some(100));
        assert_eq!(resolve_exam_type_code(&json!(""), &options), None);
        assert_eq!(resolve_exam_type_code(&json!("unknown"), &options), None);
        assert_eq!(resolve_exam_type_code(&Value::Null, &options), None);
    }

    #[test]
    fn save_restored_record_defaults_recovers_from_corrupt_mapping_file() {
        use nexa_platform::config::AppSettings;
        use nexa_tool_hssk::HealthCheckupModule;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let mapping_svc = HsskMappingService::new(settings).with_workspace_config_dir(None);
        let module = HealthCheckupModule;

        let active_path = mapping_svc.active_mapping_path(module.id()).unwrap();
        std::fs::create_dir_all(active_path.parent().unwrap()).unwrap();
        std::fs::write(&active_path, ":::corrupt [yaml: content").unwrap();

        assert!(mapping_svc.resolve_base_mapping(&module, None).is_err());

        let mut rec_info = Map::new();
        rec_info.insert("typeOfExamination".to_string(), json!(15));
        rec_info.insert(
            "reasonsMedicalexamination".to_string(),
            json!("Khám định kỳ"),
        );

        assert!(
            mapping_svc
                .save_record_defaults(&module, &rec_info)
                .is_err()
        );

        let saved_path =
            save_restored_record_defaults(&mapping_svc, &module, &rec_info, true).unwrap();
        assert_eq!(saved_path, active_path);

        let resolved = mapping_svc.resolve_base_mapping(&module, None).unwrap();
        assert_eq!(
            resolved
                .config
                .defaults
                .medical_record_info
                .get("typeOfExamination"),
            Some(&json!(15))
        );
        assert_eq!(
            resolved
                .config
                .defaults
                .medical_record_info
                .get("reasonsMedicalexamination"),
            Some(&json!("Khám định kỳ"))
        );
    }
}
