use std::path::PathBuf;

use gpui_kit::{Context, ExternalPaths};
use nexa_platform::events::Language;
use nexa_tool_hssk::{
    BatchMode, HSSK_TOOL_ID, HsskUiSettings, TemplateCatalogOptions, TemplateMode, TemplateOptions,
};
use zeroize::Zeroizing;

use super::{
    BatchWorkspaceView, WorkspaceTab, first_excel_path, format_template_saved_notice,
    resolve_mode_switch_transition,
};
use crate::i18n::{TextKey, tr};
use crate::shared::components::ErrorBannerKind;

impl BatchWorkspaceView {
    pub fn choose_excel(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || !matches!(self.active_tab, WorkspaceTab::Mode(_)) {
            return;
        }
        let mut dlg = rfd::AsyncFileDialog::new()
            .set_title(tr(self.lang, TextKey::BtnChooseExcel))
            .add_filter("Excel (*.xlsx, *.xlsm)", &["xlsx", "xlsm"]);

        if let Some(cur) = self.batch.read(cx).input_path() {
            if let Some(parent) = cur.parent()
                && parent.exists()
            {
                dlg = dlg.set_directory(parent);
            }
        } else if let Ok(ui) = self.services.ui_settings.lock()
            && let Some(ref last) = ui
                .get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
                .last_file
        {
            let p = PathBuf::from(last);
            if let Some(parent) = p.parent()
                && parent.exists()
            {
                dlg = dlg.set_directory(parent);
            }
        }

        let fut = dlg.pick_file();
        cx.spawn(async move |this, cx| {
            let Some(handle) = fut.await else {
                return;
            };
            let path = handle.path().to_path_buf();
            let _ = this.update(cx, |view, cx| {
                view.set_excel_path(path, cx);
            });
        })
        .detach();
    }

    pub fn set_excel_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.workflow_banner_dismissed = false;
        self.batch
            .update(cx, |b, cx| b.set_input_path(Some(path), cx));
        self.start_validate(cx);
    }

    pub fn handle_dropped_paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) -> bool {
        if self.is_busy(cx) {
            return false;
        }
        if self.active_tab == WorkspaceTab::Config {
            if self.is_config_dirty(cx) {
                return false;
            }
            if let Some(excel) = first_excel_path(paths.paths()) {
                let mode = self.batch.read(cx).batch_mode();
                self.active_tab = WorkspaceTab::Mode(mode);
                self.set_excel_path(excel, cx);
                return true;
            }
            return false;
        }
        if self.active_tab == WorkspaceTab::Guide {
            if let Some(excel) = first_excel_path(paths.paths()) {
                let mode = self.batch.read(cx).batch_mode();
                self.active_tab = WorkspaceTab::Mode(mode);
                self.set_excel_path(excel, cx);
                return true;
            }
            return false;
        }
        if let Some(excel) = first_excel_path(paths.paths()) {
            self.set_excel_path(excel, cx);
        } else {
            self.set_notice(
                ErrorBannerKind::Warning,
                tr(self.lang, TextKey::DropInvalidFile),
                cx,
            );
        }
        true
    }

    pub(super) fn open_recent_file(&mut self, path_str: String, cx: &mut Context<Self>) {
        let p = PathBuf::from(&path_str);
        if p.exists() {
            self.set_excel_path(p, cx);
            return;
        }
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            let mut hssk_ui: HsskUiSettings = ui.get_tool_settings(HSSK_TOOL_ID);
            hssk_ui.recent_files.retain(|x| x != &path_str);
            let _ = ui.set_tool_settings(HSSK_TOOL_ID, &hssk_ui);
            let _ = ui.save(&self.services.settings);
        }
        let msg = match self.lang {
            Language::Vi => format!("File không còn tồn tại: {path_str}"),
            Language::En => format!("File no longer exists: {path_str}"),
        };
        self.set_notice(ErrorBannerKind::Warning, msg, cx);
    }

    pub fn make_excel_template(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || !matches!(self.active_tab, WorkspaceTab::Mode(_)) {
            return;
        }
        let b = self.batch.read(cx);
        let mode = b.batch_mode();
        let module_id = b.module_id().to_string();
        let current_input = b.input_path().cloned();
        let lang = self.lang;
        let hssk_rt = self.services.runtime.hssk();
        let batch_service = hssk_rt.batch_service().clone();
        let skew = hssk_rt.config().token_exp_skew;
        let tokio_rt = self.services.tokio_rt.clone();
        let active_token = self
            .session
            .read(cx)
            .token()
            .filter(|t| t.is_valid(skew))
            .map(|t| Zeroizing::new(t.token.clone()));

        let (tpl_mode, default_name) = match mode {
            BatchMode::Create => (TemplateMode::Create, "hssk_template.xlsx"),
            BatchMode::Update => (TemplateMode::Update, "hssk_update_template.xlsx"),
            BatchMode::Delete => (TemplateMode::Delete, "hssk_delete_template.xlsx"),
        };

        let mut dlg = rfd::AsyncFileDialog::new()
            .set_title(tr(lang, TextKey::BtnTemplate))
            .set_file_name(default_name)
            .add_filter("Excel (*.xlsx)", &["xlsx"]);
        if let Some(ref cur) = current_input
            && let Some(parent) = cur.parent()
            && parent.exists()
        {
            dlg = dlg.set_directory(parent);
        }
        let fut = dlg.save_file();

        cx.spawn(async move |this, cx| {
            let Some(handle) = fut.await else {
                return;
            };
            let mut dest = handle.path().to_path_buf();
            if dest
                .extension()
                .and_then(|e| e.to_str())
                .is_none_or(|e| !e.eq_ignore_ascii_case("xlsx"))
            {
                dest.set_extension("xlsx");
            }

            let res = cx
                .background_executor()
                .spawn(async move {
                    let module = batch_service.registry().resolve(&module_id)?;
                    let mapping = batch_service
                        .mapping_service()
                        .load_for_template_mode(&*module, tpl_mode, None)?;
                    tokio_rt.block_on(batch_service.generate_template_async(
                        &module_id,
                        &dest,
                        &mapping,
                        TemplateOptions {
                            mode: tpl_mode,
                            examples: true,
                            protect: true,
                            brand_label: Some("HSSK"),
                        },
                        TemplateCatalogOptions::default(),
                        active_token.as_deref().map(|z| z.as_str()),
                    ))
                })
                .await;

            let _ = this.update(cx, |view, cx| match res {
                Ok(gen_res) => {
                    let _ = open::that_detached(&gen_res.path);
                    let msg = format_template_saved_notice(view.lang, &gen_res);
                    view.set_notice(ErrorBannerKind::Success, msg, cx);
                }
                Err(err) => {
                    view.set_notice(
                        ErrorBannerKind::Error,
                        format!("{}: {err}", tr(view.lang, TextKey::DlgTemplateError)),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub(super) fn switch_to_mode(&mut self, target: BatchMode, cx: &mut Context<Self>) {
        if self.active_tab == WorkspaceTab::Mode(target) {
            return;
        }
        let prev_mode = self.batch.read(cx).batch_mode();
        if prev_mode != target {
            self.batch.update(cx, |b, cx| b.set_batch_mode(target, cx));
        }
        let actual_mode = self.batch.read(cx).batch_mode();
        let (next_tab, mode_changed, should_validate) = resolve_mode_switch_transition(
            prev_mode,
            actual_mode,
            self.mapping_changed_in_config,
            self.session_changed_in_config,
        );
        self.active_tab = next_tab;
        if mode_changed {
            self.autofill_summary = None;
            self.workflow_banner_dismissed = false;
        }
        if should_validate && self.has_file(cx) {
            self.start_validate(cx);
        }
        cx.notify();
    }

    pub fn start_validate(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx)
            || !self.has_file(cx)
            || !matches!(self.active_tab, WorkspaceTab::Mode(_))
        {
            return;
        }
        self.mapping_changed_in_config = false;
        self.session_changed_in_config = false;
        let expected_facility_id = self
            .session
            .read(cx)
            .profile()
            .and_then(|p| p.healthfacilities_id.clone());
        self.batch
            .update(cx, |b, cx| b.validate_current(expected_facility_id, cx));
    }
}
