use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, EventEmitter, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, relative, rems,
};
use hssk_app::{BatchMode, ClinicalModule, MappingConfig, parse_mapping_for_schema};
use hssk_platform::auth::load_profile;
use hssk_platform::errors::HsskError;
use hssk_platform::events::Language;
use serde_json::{Map, Number, Value};

use crate::app::root::{AppServices, NavTarget};
use crate::app::theme::{recessed_bg, strong_border, surface_tint};
use crate::components::{BannerAction, ErrorBanner, ErrorBannerKind};
use crate::i18n::{TextKey, format_mapping_error, record_field_label, tr};

/// Pending switch/navigation target held while prompting to discard unsaved config edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingConfigDiscard {
    Mode(BatchMode),
    Nav(NavTarget),
}

/// Events emitted by [`ModuleConfigPanel`] to its enclosing [`BatchWorkspaceView`].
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

/// Snapshot of the Record Defaults editor values for pure dirty tracking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordPrefsSnapshot {
    pub normal_desc_value: String,
    pub fields: Vec<(String, RecordFieldValue)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordFieldValue {
    Text(String),
    Bool(bool),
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
            (None, Some(_)) => true, // example loaded over broken file — must write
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
}

struct RecordFieldEntry {
    key: String,
    control: FieldControl,
}

#[derive(Debug, Clone)]
enum FeedbackBanner {
    Success(String),
    Error(String),
}

/// Determine whether the advanced YAML configuration section should be expanded.
pub fn should_show_yaml_section(yaml_expanded: bool, has_mapping_error: bool) -> bool {
    yaml_expanded || has_mapping_error
}

/// Per-module Configuration panel (`Cấu hình` tab inside [`BatchWorkspaceView`]):
/// `defaults.medicalRecordInfo` schema editor + collapsible advanced mapping YAML file actions.
pub struct ModuleConfigPanel {
    services: AppServices,
    module: Arc<dyn ClinicalModule>,
    lang: Language,

    mapping: Option<MappingConfig>,
    mapping_error: Option<String>,
    facility_label: String,
    normal_desc_input: Option<Entity<InputState>>,
    record_fields: Vec<RecordFieldEntry>,
    yaml_expanded: bool,

    tracker: RecordDirtyTracker,
    discard_guard: ConfigDiscardGuard,
    feedback: Option<FeedbackBanner>,
    _record_subs: Vec<Subscription>,
}

impl EventEmitter<ModuleConfigEvent> for ModuleConfigPanel {}

impl ModuleConfigPanel {
    pub fn new(
        lang: Language,
        services: AppServices,
        module_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let module = services
            .registry
            .get(module_id)
            .unwrap_or_else(|| services.registry.default_module());

        let mut panel = Self {
            services,
            module,
            lang,
            mapping: None,
            mapping_error: None,
            facility_label: tr(lang, TextKey::PhNotLoggedIn).to_string(),
            normal_desc_input: None,
            record_fields: Vec::new(),
            yaml_expanded: false,
            tracker: RecordDirtyTracker::default(),
            discard_guard: ConfigDiscardGuard::default(),
            feedback: None,
            _record_subs: Vec::new(),
        };
        panel.load_record_tab_from_disk(true, window, cx);
        panel
    }

    pub fn set_language(&mut self, lang: Language, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
            self.refresh_facility_label();
            cx.notify();
        }
    }

    pub fn set_module(&mut self, module_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.module.id() == module_id {
            return;
        }
        self.module = self
            .services
            .registry
            .get(module_id)
            .unwrap_or_else(|| self.services.registry.default_module());
        self.discard_guard.cancel();
        self.feedback = None;
        self.load_record_tab_from_disk(true, window, cx);
        cx.notify();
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

    fn refresh_facility_label(&mut self) {
        let profile = load_profile(&self.services.settings);
        self.facility_label = profile
            .as_ref()
            .map(|p| p.identity_label())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tr(self.lang, TextKey::PhNotLoggedIn).to_string());
    }

    fn open_mapping_file(&mut self, cx: &mut Context<Self>) {
        match self
            .services
            .mapping_service
            .ensure_active_mapping_file(self.module.as_ref())
        {
            Ok(path) => {
                let _ = open::that(&path);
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
            .mapping_service
            .ensure_active_update_overlay_file(self.module.as_ref())
        {
            Ok(path) => {
                let _ = open::that(&path);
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
        if self.mapping_error.is_none() {
            let msg = match self.lang {
                Language::Vi => "Đã tải lại cấu hình ánh xạ từ đĩa.",
                Language::En => "Reloaded mapping configuration from disk.",
            };
            self.feedback = Some(FeedbackBanner::Success(msg.to_string()));
        } else {
            self.feedback = None;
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
        let loaded = self
            .services
            .mapping_service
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
        .map_err(|e: HsskError| e.to_string());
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
        self.normal_desc_input = None;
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

        let profile = load_profile(&self.services.settings);
        self.facility_label = profile
            .as_ref()
            .map(|p| p.identity_label())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tr(self.lang, TextKey::PhNotLoggedIn).to_string());

        let normal_desc_val = mapping.defaults.normal_desc_value.clone();
        let normal_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx);
            st.set_value(normal_desc_val, window, cx);
            st
        });
        let sub_normal =
            cx.subscribe_in(&normal_input, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.feedback = None;
                    cx.notify();
                }
            });
        self._record_subs.push(sub_normal);
        self.normal_desc_input = Some(normal_input);

        for (key, val) in &mapping.defaults.medical_record_info {
            if key == "healthfacilitiesId" {
                continue;
            }
            let control = match val {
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
                    let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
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
                    let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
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
                    let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
                        if matches!(ev, InputEvent::Change) {
                            this.feedback = None;
                            cx.notify();
                        }
                    });
                    self._record_subs.push(sub);
                    FieldControl::Text(input)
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
        let normal_desc_value = self
            .normal_desc_input
            .as_ref()
            .map(|e| e.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let fields = self
            .record_fields
            .iter()
            .map(|entry| {
                let val = match &entry.control {
                    FieldControl::Text(e) => {
                        RecordFieldValue::Text(e.read(cx).value().trim().to_string())
                    }
                    FieldControl::Bool(b) => RecordFieldValue::Bool(*b),
                };
                (entry.key.clone(), val)
            })
            .collect();
        Some(RecordPrefsSnapshot {
            normal_desc_value,
            fields,
        })
    }

    fn save_record_defaults(&mut self, cx: &mut Context<Self>) -> bool {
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
                };
                raw_map.insert(key.clone(), json_val);
            }
            let coerced = coerce_record_values(&raw_map, &mapping.defaults.medical_record_info);
            match self.services.mapping_service.save_record_defaults(
                self.module.as_ref(),
                &coerced,
                &rec_snap.normal_desc_value,
            ) {
                Ok(_path) => {
                    if let Ok(resolved) = self
                        .services
                        .mapping_service
                        .resolve_base_mapping(self.module.as_ref(), None)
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
        self.feedback = Some(FeedbackBanner::Success(
            tr(self.lang, TextKey::MsgPrefsApplied).to_string(),
        ));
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
                            // Locked CSYT badge row
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_4()
                                    .px_3p5()
                                    .py_2p5()
                                    .border_b_1()
                                    .border_color(border)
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
                            // normal_desc_value row
                            .when_some(self.normal_desc_input.clone(), |this, input| {
                                let has_more = total_fields > 0;
                                this.child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_4()
                                        .px_3p5()
                                        .py_2p5()
                                        .when(has_more, |el| el.border_b_1().border_color(border))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.foreground)
                                                .child(record_field_label(
                                                    "normal_desc_value",
                                                    lang,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w_72()
                                                .flex_shrink_0()
                                                .child(Input::new(&input).with_size(Size::Small)),
                                        ),
                                )
                            })
                            // Dynamic medicalRecordInfo fields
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
            // Scrollable single-column Linear body (centered max-w 42.5rem)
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
                                let (kind, msg) = match fb {
                                    FeedbackBanner::Success(m) => (ErrorBannerKind::Success, m),
                                    FeedbackBanner::Error(m) => (ErrorBannerKind::Error, m),
                                };
                                let view = cx.entity().downgrade();
                                this.child(ErrorBanner::new(kind, msg).on_dismiss(
                                    "cfg-feedback-dismiss",
                                    move |_, cx| {
                                        let _ = view.update(cx, |v, cx| {
                                            v.feedback = None;
                                            cx.notify();
                                        });
                                    },
                                ))
                            })
                            .child(self.render_record_defaults_section(cx))
                            .child(self.render_advanced_yaml_section(cx)),
                    ),
            )
            // Sticky Bottom Action Bar: Discard/Keep confirmation OR Save/Discard/Reset bar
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
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.save_record_defaults(cx)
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
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let _ = this.save_record_defaults(cx);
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
            normal_desc_value: "Bình thường".to_string(),
            fields: vec![
                ("doctorName".to_string(), RecordFieldValue::Text("A".into())),
                ("isActive".to_string(), RecordFieldValue::Bool(true)),
            ],
        };

        let mut tracker = RecordDirtyTracker {
            snapshot: Some(base_rec.clone()),
            has_valid_mapping: true,
        };

        // Clean when snapshot matches current
        assert!(!tracker.is_dirty(Some(&base_rec)));

        // Dirty when normal_desc_value changes
        let mut modified_rec = base_rec.clone();
        modified_rec.normal_desc_value = "Không đánh giá".to_string();
        assert!(tracker.is_dirty(Some(&modified_rec)));

        // Dirty when a boolean or text field changes
        let mut bool_modified = base_rec.clone();
        bool_modified.fields[1].1 = RecordFieldValue::Bool(false);
        assert!(tracker.is_dirty(Some(&bool_modified)));

        // Saving marks clean
        tracker.mark_clean(Some(modified_rec.clone()));
        assert!(!tracker.is_dirty(Some(&modified_rec)));

        // Example restored over broken mapping (snapshot == None, valid == true) -> dirty
        tracker.snapshot = None;
        assert!(tracker.is_dirty(Some(&modified_rec)));

        // Invalid mapping on disk (has_valid_mapping == false) -> never dirty, mark_clean is a no-op
        tracker.has_valid_mapping = false;
        assert!(!tracker.is_dirty(Some(&modified_rec)));
        tracker.mark_clean(Some(modified_rec.clone()));
        assert!(tracker.snapshot.is_none());
    }

    #[test]
    fn config_discard_guard_blocks_mode_and_nav_only_when_dirty() {
        let mut guard = ConfigDiscardGuard::default();
        assert!(!guard.has_pending());

        // Clean state allows immediate mode or nav switch
        assert_eq!(
            guard.request(PendingConfigDiscard::Mode(BatchMode::Update), false),
            Some(PendingConfigDiscard::Mode(BatchMode::Update))
        );
        assert_eq!(
            guard.request(PendingConfigDiscard::Nav(NavTarget::History), false),
            Some(PendingConfigDiscard::Nav(NavTarget::History))
        );
        assert!(!guard.has_pending());

        // Dirty state holds pending mode switch until cancelled or confirmed
        assert_eq!(
            guard.request(PendingConfigDiscard::Mode(BatchMode::Delete), true),
            None
        );
        assert!(guard.has_pending());

        // Keep editing cancels pending target
        guard.cancel();
        assert!(!guard.has_pending());
        assert_eq!(guard.take_pending(), None);

        // Dirty state holds pending nav target and releases it once via take_pending
        assert_eq!(
            guard.request(
                PendingConfigDiscard::Nav(NavTarget::ClinicalModule("medical-history".to_string())),
                true,
            ),
            None
        );
        assert_eq!(
            guard.take_pending(),
            Some(PendingConfigDiscard::Nav(NavTarget::ClinicalModule(
                "medical-history".to_string()
            )))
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
}
