use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div, px,
};
use hssk_app::{
    ClinicalModule, MappingConfig, MappingProfileService, ModuleRegistry, parse_mapping_for_schema,
};
use hssk_platform::auth::load_profile;
use hssk_platform::config::Settings;
use hssk_platform::errors::HsskError;
use hssk_platform::events::Language;
use hssk_platform::ui_settings::UiSettings;
use serde_json::{Map, Number, Value};

use crate::i18n::{TextKey, format_mapping_error, record_field_label, tr};

/// Comma-separated widget text -> trimmed, non-empty list (matching `preferences_dialog.py:61`).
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

/// Snapshot of the General tab values for pure dirty tracking.
#[derive(Debug, Clone, PartialEq)]
pub struct RunPrefsSnapshot {
    pub delay: f64,
    pub limit: u32,
    pub dry_run: bool,
    pub check_updates: bool,
    pub auto_purge: bool,
    pub language: Language,
}

impl From<&UiSettings> for RunPrefsSnapshot {
    fn from(ui: &UiSettings) -> Self {
        Self {
            delay: ui.delay,
            limit: ui.limit,
            dry_run: ui.dry_run,
            check_updates: ui.check_updates,
            auto_purge: ui.auto_purge,
            language: ui.language,
        }
    }
}

/// Snapshot of the Record Defaults tab values for pure dirty tracking.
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

/// Pure dirty-state coordinator for both Preferences tabs (unit-tested independently).
#[derive(Debug, Clone)]
pub struct PreferencesDirtyTracker {
    pub run_snapshot: RunPrefsSnapshot,
    pub record_snapshot: Option<RecordPrefsSnapshot>,
    pub has_valid_mapping: bool,
}

impl PreferencesDirtyTracker {
    pub fn run_dirty(&self, current: &RunPrefsSnapshot) -> bool {
        (current.delay - self.run_snapshot.delay).abs() > 1e-6
            || current.limit != self.run_snapshot.limit
            || current.dry_run != self.run_snapshot.dry_run
            || current.check_updates != self.run_snapshot.check_updates
            || current.auto_purge != self.run_snapshot.auto_purge
            || current.language != self.run_snapshot.language
    }

    pub fn record_dirty(&self, current: Option<&RecordPrefsSnapshot>) -> bool {
        if !self.has_valid_mapping {
            return false;
        }
        match (&self.record_snapshot, current) {
            (None, Some(_)) => true, // example loaded over broken file — must write
            (Some(snap), Some(cur)) => snap != cur,
            _ => false,
        }
    }

    pub fn is_dirty(
        &self,
        current_run: &RunPrefsSnapshot,
        current_record: Option<&RecordPrefsSnapshot>,
    ) -> bool {
        self.run_dirty(current_run) || self.record_dirty(current_record)
    }

    pub fn mark_clean(
        &mut self,
        current_run: RunPrefsSnapshot,
        current_record: Option<RecordPrefsSnapshot>,
    ) {
        self.run_snapshot = current_run;
        if self.has_valid_mapping {
            self.record_snapshot = current_record;
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingPrompt {
    None,
    ConfirmEnableAutoPurge,
    ConfirmDiscardChanges,
}

#[derive(Debug, Clone)]
enum FeedbackBanner {
    Success(String),
    Error(String),
}

type OnAppliedCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

pub struct PreferencesDialogView {
    settings: Settings,
    ui_settings: Arc<Mutex<UiSettings>>,
    module: Arc<dyn ClinicalModule>,
    mapping_service: MappingProfileService,
    lang: Language,
    active_tab: usize,

    // General tab state
    delay_input: Entity<InputState>,
    limit_input: Entity<InputState>,
    dry_run: bool,
    check_updates: bool,
    auto_purge: bool,
    selected_language: Language,

    // Record defaults tab state
    mapping: Option<MappingConfig>,
    mapping_error: Option<String>,
    facility_label: String,
    normal_desc_input: Option<Entity<InputState>>,
    record_fields: Vec<RecordFieldEntry>,

    // Dirty tracking & inline feedback / confirmations
    tracker: PreferencesDirtyTracker,
    pending_prompt: PendingPrompt,
    feedback: Option<FeedbackBanner>,
    on_applied: OnAppliedCallback,
    _subs: Vec<Subscription>,
}

impl PreferencesDialogView {
    pub fn new(
        settings: Settings,
        ui_settings: Arc<Mutex<UiSettings>>,
        module_id: &str,
        on_applied: impl Fn(bool, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let registry = ModuleRegistry::with_builtin_modules();
        let module = registry
            .get(module_id)
            .unwrap_or_else(|| registry.default_module());
        let mapping_service = MappingProfileService::new(settings.clone());
        let initial_ui = ui_settings.lock().map(|u| u.clone()).unwrap_or_default();
        let lang = initial_ui.language;

        let delay_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("1.0");
            st.set_value(format!("{:.1}", initial_ui.delay), window, cx);
            st
        });
        let limit_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("0");
            st.set_value(initial_ui.limit.to_string(), window, cx);
            st
        });

        let sub_delay = cx.subscribe_in(&delay_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let sub_limit = cx.subscribe_in(&limit_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });

        let run_snapshot = RunPrefsSnapshot::from(&initial_ui);

        let mut view = Self {
            settings,
            ui_settings,
            module,
            mapping_service,
            lang,
            active_tab: 0,
            delay_input,
            limit_input,
            dry_run: initial_ui.dry_run,
            check_updates: initial_ui.check_updates,
            auto_purge: initial_ui.auto_purge,
            selected_language: initial_ui.language,
            mapping: None,
            mapping_error: None,
            facility_label: tr(lang, TextKey::PhNotLoggedIn).to_string(),
            normal_desc_input: None,
            record_fields: Vec::new(),
            tracker: PreferencesDirtyTracker {
                run_snapshot,
                record_snapshot: None,
                has_valid_mapping: false,
            },
            pending_prompt: PendingPrompt::None,
            feedback: None,
            on_applied: Rc::new(on_applied),
            _subs: vec![sub_delay, sub_limit],
        };

        view.load_record_tab_from_disk(true, window, cx);
        view
    }

    fn load_record_tab_from_disk(
        &mut self,
        reset_snapshot: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loaded = self
            .mapping_service
            .resolve_base_mapping(self.module.as_ref(), None)
            .map(|resolved| resolved.config)
            .map_err(|err| format_mapping_error(self.lang, &err));
        self.populate_record_widgets(loaded, reset_snapshot, window, cx);
    }

    fn load_record_tab_from_example(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                    self.tracker.record_snapshot = None;
                }
                return;
            }
        };

        let profile = load_profile(&self.settings);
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
        let sub_normal = cx.subscribe_in(&normal_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        self._subs.push(sub_normal);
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
                    let sub = cx.subscribe_in(&input, window, |_, _, ev: &InputEvent, _, cx| {
                        if matches!(ev, InputEvent::Change) {
                            cx.notify();
                        }
                    });
                    self._subs.push(sub);
                    FieldControl::Text(input)
                }
                Value::Number(n) => {
                    let text = n.to_string();
                    let input = cx.new(|cx| {
                        let mut st = InputState::new(window, cx);
                        st.set_value(text, window, cx);
                        st
                    });
                    let sub = cx.subscribe_in(&input, window, |_, _, ev: &InputEvent, _, cx| {
                        if matches!(ev, InputEvent::Change) {
                            cx.notify();
                        }
                    });
                    self._subs.push(sub);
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
                    let sub = cx.subscribe_in(&input, window, |_, _, ev: &InputEvent, _, cx| {
                        if matches!(ev, InputEvent::Change) {
                            cx.notify();
                        }
                    });
                    self._subs.push(sub);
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
            self.tracker.record_snapshot = self.current_record_snapshot(cx);
        }
    }

    fn current_run_snapshot(&self, cx: &App) -> RunPrefsSnapshot {
        let delay = self
            .delay_input
            .read(cx)
            .value()
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.2, 10.0))
            .unwrap_or(self.tracker.run_snapshot.delay);
        let limit = self
            .limit_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok()
            .map(|v| v.min(1_000_000))
            .unwrap_or(self.tracker.run_snapshot.limit);

        RunPrefsSnapshot {
            delay,
            limit,
            dry_run: self.dry_run,
            check_updates: self.check_updates,
            auto_purge: self.auto_purge,
            language: self.selected_language,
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

    pub fn is_dirty(&self, cx: &App) -> bool {
        let cur_run = self.current_run_snapshot(cx);
        let cur_rec = self.current_record_snapshot(cx);
        self.tracker.is_dirty(&cur_run, cur_rec.as_ref())
    }

    fn apply_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let cur_run = self.current_run_snapshot(cx);
        let cur_rec = self.current_record_snapshot(cx);
        let run_dirty = self.tracker.run_dirty(&cur_run);
        let record_dirty = self.tracker.record_dirty(cur_rec.as_ref());

        if !run_dirty && !record_dirty {
            return true;
        }

        // Fallible mapping write goes first: on failure nothing else is mutated.
        if record_dirty && let (Some(mapping), Some(rec_snap)) = (&self.mapping, &cur_rec) {
            let mut raw_map = Map::new();
            for (key, val) in &rec_snap.fields {
                let json_val = match val {
                    RecordFieldValue::Text(s) => Value::String(s.clone()),
                    RecordFieldValue::Bool(b) => Value::Bool(*b),
                };
                raw_map.insert(key.clone(), json_val);
            }
            let coerced = coerce_record_values(&raw_map, &mapping.defaults.medical_record_info);
            match self.mapping_service.save_record_defaults(
                self.module.as_ref(),
                &coerced,
                &rec_snap.normal_desc_value,
            ) {
                Ok(_path) => {}
                Err(err) => {
                    let detail = format_mapping_error(self.lang, &err);
                    let msg = match self.lang {
                        Language::Vi => format!(
                            "Không thể lưu giá trị mặc định hồ sơ: {detail}\nCác thay đổi vẫn còn ở đây — hãy khắc phục rồi bấm Áp dụng lại."
                        ),
                        Language::En => format!(
                            "Could not save record defaults: {detail}\nYour edits remain here — fix the issue and press Apply again."
                        ),
                    };
                    self.feedback = Some(FeedbackBanner::Error(msg));
                    cx.notify();
                    return false;
                }
            }
        }

        let mut lang_changed = false;
        if run_dirty {
            lang_changed = cur_run.language != self.tracker.run_snapshot.language;
            if let Ok(mut ui) = self.ui_settings.lock() {
                ui.delay = cur_run.delay;
                ui.limit = cur_run.limit;
                ui.dry_run = cur_run.dry_run;
                ui.check_updates = cur_run.check_updates;
                ui.auto_purge = cur_run.auto_purge;
                ui.language = cur_run.language;
                if let Err(err) = ui.save(&self.settings) {
                    tracing::warn!(error = %err, "failed to save ui-settings.json from Preferences");
                }
            }
            if lang_changed {
                self.lang = cur_run.language;
                // Refresh locked facility label if not logged in
                let profile = load_profile(&self.settings);
                self.facility_label = profile
                    .as_ref()
                    .map(|p| p.identity_label())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| tr(self.lang, TextKey::PhNotLoggedIn).to_string());
            }
        }

        self.tracker.mark_clean(cur_run, cur_rec);
        self.pending_prompt = PendingPrompt::None;
        self.feedback = Some(FeedbackBanner::Success(
            tr(self.lang, TextKey::MsgPrefsApplied).to_string(),
        ));
        let cb = self.on_applied.clone();
        cb(lang_changed, window, cx);
        cx.notify();
        true
    }

    fn restore_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_prompt = PendingPrompt::None;
        if self.active_tab == 0 {
            let defaults = UiSettings::default();
            self.delay_input.update(cx, |st, cx| {
                st.set_value(format!("{:.1}", defaults.delay), window, cx);
            });
            self.limit_input.update(cx, |st, cx| {
                st.set_value(defaults.limit.to_string(), window, cx);
            });
            self.dry_run = defaults.dry_run;
            self.check_updates = defaults.check_updates;
            self.auto_purge = defaults.auto_purge;
            // Language is kept intact (matching Python _restore_run_defaults)
            cx.notify();
        } else {
            self.load_record_tab_from_example(window, cx);
        }
    }

    /// Check whether canceling can close immediately; if dirty, surface the discard confirmation
    /// banner and return `false`. Does not call `window.close_dialog(cx)` so `Dialog::on_cancel`
    /// (which closes automatically when returning `true`) never double-closes.
    fn can_close_on_cancel(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_dirty(cx) {
            self.pending_prompt = PendingPrompt::ConfirmDiscardChanges;
            cx.notify();
            false
        } else {
            true
        }
    }

    fn render_general_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let days = self.settings.output_retention_days;

        v_flex()
            .gap(px(14.0))
            // Group 1: Default run settings
            .child(
                v_flex()
                    .p(px(12.0))
                    .gap(px(10.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::GrpRunDefaults)),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .id("prefs-delay-label")
                                    .text_sm()
                                    .text_color(theme.foreground)
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tr(lang, TextKey::TipDelay)).build(window, cx)
                                    })
                                    .child(tr(lang, TextKey::LblDelayRows)),
                            )
                            .child(
                                div()
                                    .w(px(120.0))
                                    .child(Input::new(&self.delay_input).with_size(Size::Small)),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .id("prefs-limit-label")
                                    .text_sm()
                                    .text_color(theme.foreground)
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tr(lang, TextKey::TipLimit)).build(window, cx)
                                    })
                                    .child(tr(lang, TextKey::LblRowLimit)),
                            )
                            .child(
                                div()
                                    .w(px(120.0))
                                    .child(Input::new(&self.limit_input).with_size(Size::Small)),
                            ),
                    )
                    .child(
                        Checkbox::new("prefs-dry-run")
                            .label(tr(lang, TextKey::ChkDryRunDefault))
                            .tooltip(tr(lang, TextKey::TipDryRun))
                            .checked(self.dry_run)
                            .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                this.dry_run = *checked;
                                cx.notify();
                            })),
                    ),
            )
            // Group 2: Application settings
            .child(
                v_flex()
                    .p(px(12.0))
                    .gap(px(10.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::GrpAppSettings)),
                    )
                    .child(
                        Checkbox::new("prefs-check-updates")
                            .label(tr(lang, TextKey::ChkCheckUpdates))
                            .tooltip(tr(lang, TextKey::TipCheckUpdates))
                            .checked(self.check_updates)
                            .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                this.check_updates = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("prefs-auto-purge")
                            .label(tr(lang, TextKey::ChkAutoPurge))
                            .tooltip(tr(lang, TextKey::TipAutoPurge))
                            .checked(self.auto_purge)
                            .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                if *checked && !this.auto_purge {
                                    // Require explicit enable confirmation defaulting to No.
                                    this.pending_prompt = PendingPrompt::ConfirmEnableAutoPurge;
                                } else {
                                    this.auto_purge = false;
                                    if this.pending_prompt == PendingPrompt::ConfirmEnableAutoPurge {
                                        this.pending_prompt = PendingPrompt::None;
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .when(
                        self.pending_prompt == PendingPrompt::ConfirmEnableAutoPurge,
                        |this| {
                            let confirm_msg = match lang {
                                Language::Vi => format!(
                                    "Khi bật, mỗi lần khởi động sẽ xoá vĩnh viễn các thư mục báo cáo cũ hơn {days} ngày. Chúng chứa dữ liệu bệnh nhân và không thể khôi phục. Bật?"
                                ),
                                Language::En => format!(
                                    "When enabled, each launch permanently deletes report folders older than {days} days. These contain patient data and cannot be recovered. Enable?"
                                ),
                            };
                            this.child(
                                v_flex()
                                    .p(px(10.0))
                                    .gap(px(8.0))
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme.warning.alpha(0.5))
                                    .bg(theme.popover)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(theme.warning)
                                            .child(tr(lang, TextKey::DlgAutoPurgeEnableTitle)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .line_height(px(18.0))
                                            .text_color(theme.foreground)
                                            .child(confirm_msg),
                                    )
                                    .child(
                                        h_flex()
                                            .justify_end()
                                            .gap(px(8.0))
                                            .child(
                                                Button::new("prefs-autopurge-no")
                                                    .primary()
                                                    .compact()
                                                    .label(tr(lang, TextKey::BtnNo))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.auto_purge = false;
                                                        this.pending_prompt = PendingPrompt::None;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Button::new("prefs-autopurge-yes")
                                                    .danger()
                                                    .compact()
                                                    .label(tr(lang, TextKey::BtnYes))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.auto_purge = true;
                                                        this.pending_prompt = PendingPrompt::None;
                                                        cx.notify();
                                                    })),
                                            ),
                                    ),
                            )
                        },
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::LblLanguage)),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(
                                        Button::new("prefs-lang-vi")
                                            .compact()
                                            .small()
                                            .when(self.selected_language == Language::Vi, |b| {
                                                b.primary()
                                            })
                                            .when(self.selected_language != Language::Vi, |b| {
                                                b.secondary()
                                            })
                                            .tooltip(tr(lang, TextKey::TipLanguage))
                                            .label("Tiếng Việt")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.selected_language = Language::Vi;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("prefs-lang-en")
                                            .compact()
                                            .small()
                                            .when(self.selected_language == Language::En, |b| {
                                                b.primary()
                                            })
                                            .when(self.selected_language != Language::En, |b| {
                                                b.secondary()
                                            })
                                            .tooltip(tr(lang, TextKey::TipLanguage))
                                            .label("English")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.selected_language = Language::En;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    fn render_record_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;

        if let Some(ref err) = self.mapping_error {
            let msg = match lang {
                Language::Vi => format!(
                    "Không thể tải file mapping: {err}\n\nHãy sửa file bằng nút 'Mở file mapping' ở cửa sổ chính hoặc bấm Khôi phục cài đặt hồ sơ."
                ),
                Language::En => format!(
                    "Cannot load mapping file: {err}\n\nFix it via 'Open mapping' in the main window or click Reset record defaults."
                ),
            };
            return v_flex()
                .gap(px(12.0))
                .child(Alert::error("prefs-mapping-error", msg))
                .into_any_element();
        }

        v_flex()
            .gap(px(10.0))
            .child(
                div()
                    .text_xs()
                    .line_height(px(18.0))
                    .text_color(theme.muted_foreground)
                    .child(tr(lang, TextKey::NoteRecordDefaults)),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(tr(lang, TextKey::GrpRecordDefaults)),
            )
            .child(
                div()
                    .id("prefs-record-scroll")
                    .h(px(300.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .gap(px(8.0))
                            // Read-only locked Health Facility ID
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .w(px(210.0))
                                            .text_xs()
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .text_color(theme.foreground)
                                            .child(format!(
                                                "{}:",
                                                record_field_label("healthfacilitiesId", lang)
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("prefs-facility-locked")
                                            .flex_1()
                                            .px(px(8.0))
                                            .py(px(5.0))
                                            .rounded(px(6.0))
                                            .bg(theme.muted)
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tr(lang, TextKey::TipFacilityLocked))
                                                    .build(window, cx)
                                            })
                                            .child(self.facility_label.clone()),
                                    ),
                            )
                            // normal_desc_value
                            .when_some(self.normal_desc_input.clone(), |this, input| {
                                this.child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .w(px(210.0))
                                                .text_xs()
                                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                .text_color(theme.foreground)
                                                .child(format!(
                                                    "{}:",
                                                    record_field_label("normal_desc_value", lang)
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .child(Input::new(&input).with_size(Size::Small)),
                                        ),
                                )
                            })
                            // medicalRecordInfo fields
                            .children(self.record_fields.iter().enumerate().map(|(idx, entry)| {
                                let label = format!("{}:", record_field_label(&entry.key, lang));
                                let control_el = match &entry.control {
                                    FieldControl::Text(input) => div()
                                        .flex_1()
                                        .child(Input::new(input).with_size(Size::Small))
                                        .into_any_element(),
                                    FieldControl::Bool(checked) => {
                                        Checkbox::new(("prefs-rec-bool", idx))
                                            .checked(*checked)
                                            .on_change(cx.listener(
                                                move |this, val: &bool, _, cx| {
                                                    if let Some(f) = this.record_fields.get_mut(idx)
                                                    {
                                                        f.control = FieldControl::Bool(*val);
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                            .into_any_element()
                                    }
                                };
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .w(px(210.0))
                                            .text_xs()
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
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

impl Render for PreferencesDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let tab_body = if self.active_tab == 0 {
            self.render_general_tab(cx).into_any_element()
        } else {
            self.render_record_tab(cx).into_any_element()
        };
        let theme = cx.theme();

        v_flex()
            .gap(px(12.0))
            .child(
                TabBar::new("prefs-tabs")
                    .segmented()
                    .with_size(Size::Small)
                    .selected_index(self.active_tab)
                    .on_click(cx.listener(|this, idx: &usize, _window, cx| {
                        this.active_tab = *idx;
                        cx.notify();
                    }))
                    .child(Tab::new().label(tr(lang, TextKey::TabGeneral)))
                    .child(Tab::new().label(tr(lang, TextKey::TabRecordDefaults))),
            )
            .child(tab_body)
            .when_some(self.feedback.clone(), |this, fb| match fb {
                FeedbackBanner::Success(msg) => this.child(Alert::success("prefs-ok", msg)),
                FeedbackBanner::Error(msg) => this.child(Alert::error("prefs-err", msg)),
            })
            .when(
                self.pending_prompt == PendingPrompt::ConfirmDiscardChanges,
                |this| {
                    this.child(
                        v_flex()
                            .p(px(10.0))
                            .gap(px(8.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(theme.warning.alpha(0.5))
                            .bg(theme.background)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(theme.warning)
                                    .child(tr(lang, TextKey::DlgDiscardTitle)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::MsgDiscardChanges)),
                            )
                            .child(
                                h_flex()
                                    .justify_end()
                                    .gap(px(8.0))
                                    .child(
                                        Button::new("prefs-keep-editing")
                                            .primary()
                                            .compact()
                                            .label(tr(lang, TextKey::BtnKeepEditing))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.pending_prompt = PendingPrompt::None;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("prefs-discard-confirm")
                                            .danger()
                                            .compact()
                                            .label(tr(lang, TextKey::BtnDiscard))
                                            .on_click(|_, window, cx| {
                                                window.close_dialog(cx);
                                            }),
                                    ),
                            ),
                    )
                },
            )
    }
}

pub fn open_preferences_dialog(
    settings: Settings,
    ui_settings: Arc<Mutex<UiSettings>>,
    module_id: String,
    on_applied: impl Fn(bool, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| {
        PreferencesDialogView::new(settings, ui_settings, &module_id, on_applied, window, cx)
    });

    window.open_dialog(cx, move |dialog, _window, cx| {
        let lang = view.read(cx).lang;
        let active_tab = view.read(cx).active_tab;
        let dirty = view.read(cx).is_dirty(cx);

        let restore_label = if active_tab == 1 {
            tr(lang, TextKey::BtnRestoreRecordDefaults)
        } else {
            tr(lang, TextKey::BtnRestoreRunDefaults)
        };

        let view_cancel_cb = view.clone();
        let view_restore = view.clone();
        let view_cancel_btn = view.clone();
        let view_apply = view.clone();
        let view_ok = view.clone();

        dialog
            .title(tr(lang, TextKey::DlgPrefsTitle))
            .width(px(620.0))
            .centered()
            .overlay_closable(false)
            .keyboard(true)
            .on_cancel(move |_, _window, cx| {
                view_cancel_cb.update(cx, |v, cx| v.can_close_on_cancel(cx))
            })
            .child(view.clone())
            .footer(
                DialogFooter::new().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            Button::new("prefs-restore")
                                .ghost()
                                .compact()
                                .icon(IconName::RotateCcw)
                                .label(restore_label)
                                .on_click(move |_, window, cx| {
                                    view_restore.update(cx, |v, cx| {
                                        v.restore_active_tab(window, cx);
                                    });
                                }),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    Button::new("prefs-cancel")
                                        .secondary()
                                        .label(tr(lang, TextKey::BtnCancel))
                                        .on_click(move |_, window, cx| {
                                            let can_close = view_cancel_btn
                                                .update(cx, |v, cx| v.can_close_on_cancel(cx));
                                            if can_close {
                                                window.close_dialog(cx);
                                            }
                                        }),
                                )
                                .child(
                                    Button::new("prefs-apply")
                                        .secondary()
                                        .disabled(!dirty)
                                        .label(tr(lang, TextKey::BtnApply))
                                        .on_click(move |_, window, cx| {
                                            view_apply.update(cx, |v, cx| {
                                                let _ = v.apply_changes(window, cx);
                                            });
                                        }),
                                )
                                .child(
                                    Button::new("prefs-ok")
                                        .primary()
                                        .label(tr(lang, TextKey::BtnOk))
                                        .on_click(move |_, window, cx| {
                                            let saved = view_ok
                                                .update(cx, |v, cx| v.apply_changes(window, cx));
                                            if saved {
                                                window.close_dialog(cx);
                                            }
                                        }),
                                ),
                        ),
                ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn split_list_text_and_coerce_record_values_match_python_parity() {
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
        assert_eq!(coerced.get("doctorName"), Some(&json!("Bác sĩ B")));
    }

    #[test]
    fn dirty_tracker_tracks_run_and_record_changes_and_resets_on_apply() {
        let base_run = RunPrefsSnapshot::from(&UiSettings::default());
        let base_rec = RecordPrefsSnapshot {
            normal_desc_value: "Bình thường".to_string(),
            fields: vec![("doctorName".to_string(), RecordFieldValue::Text("A".into()))],
        };

        let mut tracker = PreferencesDirtyTracker {
            run_snapshot: base_run.clone(),
            record_snapshot: Some(base_rec.clone()),
            has_valid_mapping: true,
        };

        assert!(!tracker.is_dirty(&base_run, Some(&base_rec)));

        // Change run setting -> dirty
        let mut modified_run = base_run.clone();
        modified_run.delay = 2.5;
        assert!(tracker.run_dirty(&modified_run));
        assert!(tracker.is_dirty(&modified_run, Some(&base_rec)));

        // Change record field -> dirty
        let mut modified_rec = base_rec.clone();
        modified_rec.normal_desc_value = "Không đánh giá".to_string();
        assert!(tracker.record_dirty(Some(&modified_rec)));
        assert!(tracker.is_dirty(&base_run, Some(&modified_rec)));

        // Apply marks both clean
        tracker.mark_clean(modified_run.clone(), Some(modified_rec.clone()));
        assert!(!tracker.is_dirty(&modified_run, Some(&modified_rec)));

        // Broken mapping (record_snapshot None, has_valid_mapping true after example restore) -> dirty
        tracker.record_snapshot = None;
        assert!(tracker.record_dirty(Some(&modified_rec)));

        // Invalid mapping on disk -> record tab not dirty
        tracker.has_valid_mapping = false;
        assert!(!tracker.record_dirty(Some(&modified_rec)));
    }
}
