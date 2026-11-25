use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::stepper::{Stepper, StepperItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, EventEmitter, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px,
};
use hssk_core::auth::{AuthClient, ProfileData, ProfileOutcome, TokenData, mask};
use hssk_core::config::Settings;
use hssk_core::ui_settings::Language;

use crate::i18n::{TextKey, format_ttl, tr};
use crate::theme::surface_tint;

#[derive(Debug, Clone)]
pub enum WorkspaceSession {
    Authenticated {
        token: TokenData,
        profile: Option<ProfileData>,
    },
    Offline,
}

#[derive(Debug, Clone)]
pub enum WorkspaceEvent {
    SwitchAccountRequested(WorkspaceSession),
    SignOutRequested,
    SignInRequested,
    LanguageChanged(Language),
}

pub struct WorkspaceShellView {
    lang: Language,
    settings: Settings,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    session: WorkspaceSession,
    retrying_profile: bool,
    profile_error: Option<String>,
}

impl EventEmitter<WorkspaceEvent> for WorkspaceShellView {}

impl WorkspaceShellView {
    pub fn new(
        lang: Language,
        settings: Settings,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        session: WorkspaceSession,
        cx: &mut Context<Self>,
    ) -> Self {
        let needs_profile_fetch = matches!(
            &session,
            WorkspaceSession::Authenticated { profile: None, .. }
        );

        let mut view = Self {
            lang,
            settings,
            tokio_rt,
            session,
            retrying_profile: false,
            profile_error: None,
        };

        view.start_ttl_ticker(cx);
        if needs_profile_fetch {
            view.retry_profile(cx);
        }
        view
    }

    fn toggle_language(&mut self, cx: &mut Context<Self>) {
        self.lang = self.lang.toggled();
        cx.emit(WorkspaceEvent::LanguageChanged(self.lang));
        cx.notify();
    }

    fn start_ttl_ticker(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_alive = this.update(cx, |view, cx| {
                    if matches!(view.session, WorkspaceSession::Authenticated { .. }) {
                        cx.notify();
                    }
                });
                if keep_alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn retry_profile(&mut self, cx: &mut Context<Self>) {
        let token_str = match &self.session {
            WorkspaceSession::Authenticated { token, .. } => token.token.clone(),
            WorkspaceSession::Offline => return,
        };
        if self.retrying_profile {
            return;
        }
        self.retrying_profile = true;
        self.profile_error = None;
        let settings = self.settings.clone();
        let rt = self.tokio_rt.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(async move {
                        let client = AuthClient::new(settings.clone())?;
                        client.refresh_profile(&settings, &token_str).await
                    })
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.retrying_profile = false;
                if let WorkspaceSession::Authenticated {
                    ref mut profile, ..
                } = view.session
                {
                    match res {
                        Ok(ProfileOutcome::Loaded(p)) => {
                            *profile = Some(p);
                            view.profile_error = None;
                        }
                        Ok(ProfileOutcome::Unavailable { reason }) => {
                            view.profile_error = Some(reason);
                        }
                        Err(err) => {
                            view.profile_error = Some(err.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_session_cluster(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;

        match &self.session {
            WorkspaceSession::Authenticated { token, profile } => {
                let rem = token.seconds_remaining();
                let (tone_color, state_label) = match rem {
                    Some(s) if s <= 0 => (theme.danger, tr(lang, TextKey::SessionExpired)),
                    Some(s) if s <= 300 => (theme.warning, tr(lang, TextKey::SessionExpiring)),
                    _ => (theme.success, tr(lang, TextKey::SessionOnline)),
                };
                let identity = profile
                    .as_ref()
                    .map(ProfileData::identity_label)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Token {}", mask(&token.token)));
                let ttl_text = format_ttl(lang, rem);
                let session_snapshot = self.session.clone();

                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(999.0))
                            .border_1()
                            .border_color(tone_color.alpha(0.35))
                            .bg(surface_tint(tone_color, is_dark))
                            .child(div().size(px(8.0)).rounded(px(999.0)).bg(tone_color))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(identity),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(tone_color)
                                    .child(format!("· {state_label} ({ttl_text})")),
                            ),
                    )
                    .when(profile.is_none(), |this| {
                        this.child(
                            Button::new("ws-retry-profile")
                                .secondary()
                                .compact()
                                .loading(self.retrying_profile)
                                .icon(IconName::RefreshCw)
                                .label(tr(lang, TextKey::RetryProfileCta))
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.retry_profile(cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("ws-switch-account")
                            .secondary()
                            .compact()
                            .label(tr(lang, TextKey::SwitchAccountCta))
                            .on_click(cx.listener(move |_this, _, _window, cx| {
                                cx.emit(WorkspaceEvent::SwitchAccountRequested(
                                    session_snapshot.clone(),
                                ));
                            })),
                    )
                    .child(
                        Button::new("ws-sign-out")
                            .ghost()
                            .compact()
                            .label(tr(lang, TextKey::SignOutCta))
                            .on_click(cx.listener(|_this, _, _window, cx| {
                                cx.emit(WorkspaceEvent::SignOutRequested);
                            })),
                    )
            }
            WorkspaceSession::Offline => h_flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(999.0))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.muted)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(Icon::new(IconName::CircleAlert).with_size(Size::XSmall))
                        .child(tr(lang, TextKey::SessionOffline)),
                )
                .child(
                    Button::new("ws-sign-in")
                        .primary()
                        .compact()
                        .icon(IconName::User)
                        .label(tr(lang, TextKey::SignInHeaderCta))
                        .on_click(cx.listener(|_this, _, _window, cx| {
                            cx.emit(WorkspaceEvent::SignInRequested);
                        })),
                ),
        }
    }
}

impl Render for WorkspaceShellView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session_cluster = self.render_session_cluster(cx);
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;
        let login_url = self.settings.login_url.clone();

        let header = h_flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .px(px(20.0))
            .py(px(12.0))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.popover)
            // Left brand + dry-run safety badge
            .child(
                h_flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(32.0))
                            .rounded(px(8.0))
                            .bg(surface_tint(theme.primary, is_dark))
                            .text_color(theme.primary)
                            .child(Icon::new(IconName::Building2).with_size(Size::Small)),
                    )
                    .child(
                        v_flex()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(tr(lang, TextKey::AppTitle)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.warning)
                                    .child(tr(lang, TextKey::DryRunSafetyPill)),
                            ),
                    ),
            )
            // Center Safety Stepper
            .child(
                div().w(px(360.0)).child(
                    Stepper::new("workspace-safety-stepper")
                        .with_size(Size::Small)
                        .selected_index(0)
                        .item(StepperItem::new().child(tr(lang, TextKey::StepperPickFile)))
                        .item(StepperItem::new().child(tr(lang, TextKey::StepperValidate)))
                        .item(StepperItem::new().child(tr(lang, TextKey::StepperRun))),
                ),
            )
            // Right session cluster + portal link + VI/EN
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(session_cluster)
                    .child(
                        Button::new("ws-open-portal")
                            .ghost()
                            .compact()
                            .icon(IconName::ExternalLink)
                            .on_click(move |_, _, _| {
                                let _ = open::that(&login_url);
                            }),
                    )
                    .child(
                        Button::new("ws-lang-toggle")
                            .ghost()
                            .compact()
                            .icon(IconName::Globe)
                            .label(tr(lang, TextKey::LangSwitchLabel))
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.toggle_language(cx);
                            })),
                    ),
            );

        let profile_missing_alert = match (&self.session, &self.profile_error) {
            (WorkspaceSession::Authenticated { profile: None, .. }, Some(err)) => Some(format!(
                "{}: {err}",
                tr(lang, TextKey::ProfileUnavailableBadge)
            )),
            _ => None,
        };

        let left_rail = v_flex()
            .w(px(340.0))
            .flex_shrink_0()
            .gap(px(14.0))
            .child(
                v_flex()
                    .p(px(18.0))
                    .gap(px(8.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme.warning.alpha(0.35))
                    .bg(theme.popover)
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .with_size(Size::Small)
                                    .text_color(theme.warning),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(tr(lang, TextKey::WorkspaceSafetyNoteTitle)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .line_height(px(19.0))
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::WorkspaceSafetyNoteBody)),
                    ),
            )
            .child(
                v_flex()
                    .p(px(18.0))
                    .gap(px(8.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                Icon::new(IconName::FileText)
                                    .with_size(Size::Small)
                                    .text_color(theme.primary),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(tr(lang, TextKey::OfflineToolsCardTitle)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .line_height(px(19.0))
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::OfflineToolsCardBody)),
                    ),
            );

        let right_main = v_flex()
            .flex_1()
            .gap(px(16.0))
            .when_some(profile_missing_alert, |this, msg| {
                this.child(
                    Alert::warning("ws-profile-missing-banner", msg)
                        .title(tr(lang, TextKey::ProfileUnavailableBadge)),
                )
            })
            .child(
                v_flex()
                    .p(px(24.0))
                    .gap(px(12.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(tr(lang, TextKey::WorkspaceHeroTitle)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .line_height(px(22.0))
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::WorkspaceHeroBody)),
                    ),
            )
            .child(
                v_flex()
                    .p(px(24.0))
                    .gap(px(8.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                Icon::new(IconName::Info)
                                    .with_size(Size::Small)
                                    .text_color(theme.info),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(tr(lang, TextKey::PhaseStatusTitle)),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .line_height(px(21.0))
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::PhaseStatusBody)),
                    ),
            );

        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(header)
            .child(
                h_flex()
                    .flex_1()
                    .items_start()
                    .p(px(24.0))
                    .gap(px(20.0))
                    .child(left_rail)
                    .child(right_main),
            )
    }
}
