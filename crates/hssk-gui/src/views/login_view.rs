use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputContentType, InputEvent, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _, Subscription, Window, div,
    px,
};
use hssk_core::auth::{AuthClient, AuthSession, Credentials, OtpCode, TokenStore};
use hssk_core::config::Settings;
use hssk_core::errors::AuthError;
use hssk_core::ui_settings::Language;
use zeroize::Zeroize;

use crate::i18n::{TextKey, format_auth_error, tr};
use crate::theme::surface_tint;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginMode {
    Initial,
    SwitchAccount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginStep {
    Credentials,
    Otp,
}

#[derive(Debug, Clone)]
pub enum LoginEvent {
    Completed {
        session: AuthSession,
        username: String,
    },
    SkippedOffline,
    CancelledSwitch,
    LanguageChanged(Language),
}

pub struct LoginView {
    mode: LoginMode,
    lang: Language,
    step: LoginStep,
    settings: Settings,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    username_input: Entity<InputState>,
    password_input: Entity<InputState>,
    otp_input: Entity<InputState>,
    masked_phone: Option<String>,
    pending_creds: Option<Credentials>,
    busy: bool,
    attempt_id: u64,
    error: Option<AuthError>,
    rate_limit_remaining: Option<u64>,
    resend_cooldown: u64,
    cooldown_epoch: u64,
    _subs: Vec<Subscription>,
}

impl EventEmitter<LoginEvent> for LoginView {}

impl Drop for LoginView {
    fn drop(&mut self) {
        self.clear_ephemeral_secrets();
    }
}

impl LoginView {
    pub fn new(
        mode: LoginMode,
        lang: Language,
        last_username: Option<&str>,
        settings: Settings,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_user = last_username.unwrap_or("").to_string();
        let username_input = cx.new(|cx| {
            let mut state =
                InputState::new(window, cx).placeholder(tr(lang, TextKey::UsernamePlaceholder));
            if !initial_user.is_empty() {
                state.set_value(initial_user.clone(), window, cx);
            }
            state
        });
        let password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr(lang, TextKey::PasswordPlaceholder))
        });
        let otp_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr(lang, TextKey::OtpPlaceholder)));

        let sub_user = cx.subscribe_in(
            &username_input,
            window,
            |this, _entity, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && this.step == LoginStep::Credentials
                {
                    let pw_focus = this.password_input.read(cx).focus_handle(cx);
                    pw_focus.focus(window, cx);
                }
            },
        );
        let sub_pw = cx.subscribe_in(
            &password_input,
            window,
            |this, _entity, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && this.step == LoginStep::Credentials
                {
                    this.submit_credentials(window, cx);
                }
            },
        );
        let sub_otp = cx.subscribe_in(
            &otp_input,
            window,
            |this, _entity, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && this.step == LoginStep::Otp {
                    this.submit_otp(window, cx);
                }
            },
        );

        // Focus password immediately when last_username is prefilled, otherwise focus username.
        if initial_user.is_empty() {
            username_input.focus_handle(cx).focus(window, cx);
        } else {
            password_input.focus_handle(cx).focus(window, cx);
        }

        Self {
            mode,
            lang,
            step: LoginStep::Credentials,
            settings,
            tokio_rt,
            username_input,
            password_input,
            otp_input,
            masked_phone: None,
            pending_creds: None,
            busy: false,
            attempt_id: 0,
            error: None,
            rate_limit_remaining: None,
            resend_cooldown: 0,
            cooldown_epoch: 0,
            _subs: vec![sub_user, sub_pw, sub_otp],
        }
    }

    fn clear_ephemeral_secrets(&mut self) {
        if let Some(mut creds) = self.pending_creds.take() {
            creds.password.zeroize();
        }
    }

    fn toggle_language(&mut self, cx: &mut Context<Self>) {
        self.lang = self.lang.toggled();
        cx.emit(LoginEvent::LanguageChanged(self.lang));
        cx.notify();
    }

    fn go_back_to_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Invalidate any in-flight OTP verification or challenge request immediately.
        self.attempt_id = self.attempt_id.wrapping_add(1);
        self.busy = false;
        self.step = LoginStep::Credentials;
        self.masked_phone = None;
        self.error = None;
        self.clear_ephemeral_secrets();
        self.password_input.update(cx, |s, cx| s.clean(window, cx));
        self.otp_input.update(cx, |s, cx| s.clean(window, cx));
        self.password_input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn submit_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.rate_limit_remaining.unwrap_or(0) > 0 {
            return;
        }
        let username = self.username_input.read(cx).value().trim().to_string();
        let password = self.password_input.read(cx).value().to_string();

        if username.is_empty() || password.is_empty() {
            self.error = Some(AuthError::InvalidCredentials {
                message: "empty credentials".to_string(),
            });
            cx.notify();
            return;
        }

        self.start_signin_challenge(Credentials::new(username, password), true, window, cx);
    }

    fn resend_otp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.resend_cooldown > 0 || self.rate_limit_remaining.unwrap_or(0) > 0 {
            return;
        }
        let Some(creds) = self.pending_creds.clone() else {
            self.go_back_to_credentials(window, cx);
            return;
        };
        self.start_signin_challenge(creds, false, window, cx);
    }

    fn start_signin_challenge(
        &mut self,
        creds: Credentials,
        advance_to_otp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.attempt_id = self.attempt_id.wrapping_add(1);
        let req_attempt = self.attempt_id;
        self.busy = true;
        self.error = None;
        self.pending_creds = Some(creds.clone());
        let settings = self.settings.clone();
        let rt = self.tokio_rt.clone();
        cx.notify();

        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(async move {
                        let client = AuthClient::new(settings)?;
                        client.initiate_signin(&creds).await
                    })
                })
                .await;

            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |view, cx| {
                    if view.attempt_id != req_attempt {
                        return;
                    }
                    view.busy = false;
                    match res {
                        Ok(challenge) => {
                            view.masked_phone = Some(challenge.masked_phone);
                            view.error = None;
                            view.step = LoginStep::Otp;
                            view.password_input.update(cx, |s, cx| s.clean(window, cx));
                            if advance_to_otp {
                                view.otp_input.update(cx, |s, cx| s.clean(window, cx));
                            }
                            view.start_cooldown_timer(None, Some(30), cx);
                            view.otp_input.focus_handle(cx).focus(window, cx);
                        }
                        Err(err) => {
                            if let AuthError::RateLimited {
                                retry_after_secs: Some(secs),
                                ..
                            } = err
                            {
                                view.start_cooldown_timer(Some(secs), None, cx);
                            }
                            let is_bad_creds = matches!(err, AuthError::InvalidCredentials { .. });
                            view.error = Some(err);
                            if is_bad_creds {
                                view.clear_ephemeral_secrets();
                                view.password_input.update(cx, |s, cx| s.clean(window, cx));
                                view.password_input.focus_handle(cx).focus(window, cx);
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn submit_otp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.rate_limit_remaining.unwrap_or(0) > 0 {
            return;
        }
        let Some(creds) = self.pending_creds.clone() else {
            self.go_back_to_credentials(window, cx);
            return;
        };

        // Trim only outer whitespace/newlines, NEVER strip leading zeros.
        let otp_raw = self.otp_input.read(cx).value().trim().to_string();
        if otp_raw.is_empty() {
            self.error = Some(AuthError::OtpRejected {
                message: "empty otp".to_string(),
            });
            cx.notify();
            return;
        }

        let mut otp = OtpCode::new(otp_raw);
        self.attempt_id = self.attempt_id.wrapping_add(1);
        let req_attempt = self.attempt_id;
        self.busy = true;
        self.error = None;
        let settings = self.settings.clone();
        let rt = self.tokio_rt.clone();
        let otp_for_task = otp.clone();
        let username_for_event = creds.username.clone();
        otp.zeroize();
        cx.notify();

        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(async move {
                        let client = AuthClient::new(settings.clone())?;
                        let token = client.verify_otp(&creds, &otp_for_task).await?;
                        let store = TokenStore::os_default(&settings);
                        client.commit_authenticated_session(&store, token).await
                    })
                })
                .await;

            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |view, cx| {
                    if view.attempt_id != req_attempt {
                        return;
                    }
                    view.busy = false;
                    match res {
                        Ok(session) => {
                            view.clear_ephemeral_secrets();
                            view.error = None;
                            cx.emit(LoginEvent::Completed {
                                session,
                                username: username_for_event,
                            });
                        }
                        Err(err) => {
                            if let AuthError::RateLimited {
                                retry_after_secs: Some(secs),
                                ..
                            } = err
                            {
                                view.start_cooldown_timer(Some(secs), None, cx);
                            }
                            if matches!(err, AuthError::OtpExpired { .. }) {
                                view.resend_cooldown = 0;
                                view.otp_input.update(cx, |s, cx| s.clean(window, cx));
                                view.otp_input.focus_handle(cx).focus(window, cx);
                            }
                            view.error = Some(err);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn start_cooldown_timer(
        &mut self,
        rate_limit_secs: Option<u64>,
        resend_secs: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(secs) = rate_limit_secs {
            self.rate_limit_remaining = Some(secs.max(1));
        }
        if let Some(secs) = resend_secs {
            self.resend_cooldown = secs;
        }
        if self.rate_limit_remaining.unwrap_or(0) == 0 && self.resend_cooldown == 0 {
            return;
        }
        self.cooldown_epoch = self.cooldown_epoch.wrapping_add(1);
        let epoch = self.cooldown_epoch;

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let mut keep_going = false;
                let updated = this.update(cx, |view, cx| {
                    if view.cooldown_epoch != epoch {
                        return;
                    }
                    if let Some(ref mut rl) = view.rate_limit_remaining {
                        if *rl > 1 {
                            *rl -= 1;
                            keep_going = true;
                        } else {
                            view.rate_limit_remaining = None;
                        }
                    }
                    if view.resend_cooldown > 0 {
                        view.resend_cooldown -= 1;
                        if view.resend_cooldown > 0 {
                            keep_going = true;
                        }
                    }
                    cx.notify();
                });
                if updated.is_err() || !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.step == LoginStep::Otp {
            cx.stop_propagation();
            self.go_back_to_credentials(window, cx);
        }
    }

    fn render_step_badge(
        &self,
        index: usize,
        label: &str,
        active: bool,
        completed: bool,
        cx: &App,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let (bg, fg, border) = if active {
            (
                surface_tint(theme.primary, is_dark),
                theme.primary,
                theme.primary,
            )
        } else if completed {
            (
                surface_tint(theme.success, is_dark),
                theme.success,
                theme.border,
            )
        } else {
            (theme.muted, theme.muted_foreground, theme.border)
        };

        h_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .py(px(6.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_xs()
            .font_weight(if active {
                gpui_kit::FontWeight::SEMIBOLD
            } else {
                gpui_kit::FontWeight::MEDIUM
            })
            .text_color(fg)
            .when(completed, |el| {
                el.child(Icon::new(IconName::Check).with_size(Size::XSmall))
            })
            .child(label.to_string())
            .id(if index == 0 { "step-0" } else { "step-1" })
    }
}

impl Render for LoginView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;
        let rl_blocked = self.rate_limit_remaining.unwrap_or(0) > 0;

        let card = v_flex()
            .w_full()
            .max_w(px(430.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md()
            .overflow_hidden()
            // Top bar with clinical brand mark & VI/EN toggle
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(24.0))
                    .pt(px(22.0))
                    .pb(px(16.0))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(36.0))
                                    .rounded(px(10.0))
                                    .bg(surface_tint(theme.primary, is_dark))
                                    .text_color(theme.primary)
                                    .child(Icon::new(IconName::Building2).with_size(Size::Medium)),
                            )
                            .child(
                                v_flex()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .child(tr(lang, TextKey::LoginTitle)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(tr(lang, TextKey::LoginSubtitle)),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("login-lang-toggle")
                            .ghost()
                            .compact()
                            .icon(IconName::Globe)
                            .label(tr(lang, TextKey::LangSwitchLabel))
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.toggle_language(cx);
                            })),
                    ),
            )
            // Compact 2-step indicator
            .child(
                h_flex()
                    .px(px(24.0))
                    .pb(px(16.0))
                    .gap(px(8.0))
                    .child(self.render_step_badge(
                        0,
                        tr(lang, TextKey::StepCredentials),
                        self.step == LoginStep::Credentials,
                        self.step == LoginStep::Otp,
                        cx,
                    ))
                    .child(self.render_step_badge(
                        1,
                        tr(lang, TextKey::StepOtp),
                        self.step == LoginStep::Otp,
                        false,
                        cx,
                    )),
            );

        let body = match self.step {
            LoginStep::Credentials => v_flex()
                .px(px(24.0))
                .pb(px(20.0))
                .gap(px(14.0))
                .when_some(self.error.as_ref(), |this, err| {
                    this.child(
                        Alert::error(
                            "login-auth-error",
                            format_auth_error(lang, err, self.rate_limit_remaining),
                        )
                        .title(tr(lang, TextKey::AuthErrTitle)),
                    )
                })
                .child(
                    v_flex()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(tr(lang, TextKey::UsernameLabel)),
                        )
                        .child(
                            Input::new(&self.username_input)
                                .prefix(Icon::new(IconName::User).with_size(Size::Small))
                                .content_type(InputContentType::Username)
                                .cleanable(!self.busy)
                                .disabled(self.busy)
                                .tab_index(1),
                        ),
                )
                .child(
                    v_flex()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(tr(lang, TextKey::PasswordLabel)),
                        )
                        .child(
                            Input::new(&self.password_input)
                                .content_type(InputContentType::Password)
                                .mask_toggle()
                                .disabled(self.busy)
                                .tab_index(2),
                        ),
                )
                .child(
                    Button::new("login-submit-creds")
                        .primary()
                        .w_full()
                        .loading(self.busy)
                        .disabled(self.busy || rl_blocked)
                        .label(if self.busy {
                            tr(lang, TextKey::SigningInCta)
                        } else {
                            tr(lang, TextKey::SignInCta)
                        })
                        .icon(IconName::ArrowRight)
                        .tab_index(3)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_credentials(window, cx);
                        })),
                ),

            LoginStep::Otp => {
                let phone_text = self.masked_phone.as_deref().unwrap_or("***");
                let resend_label = if self.resend_cooldown > 0 {
                    format!(
                        "{} ({}s)",
                        tr(lang, TextKey::ResendOtpCta),
                        self.resend_cooldown
                    )
                } else {
                    tr(lang, TextKey::ResendOtpCta).to_string()
                };

                v_flex()
                    .px(px(24.0))
                    .pb(px(20.0))
                    .gap(px(14.0))
                    .child(
                        Alert::info(
                            "otp-destination-info",
                            format!("{} {}", tr(lang, TextKey::OtpSentHintPrefix), phone_text),
                        )
                        .title(tr(lang, TextKey::OtpTitle)),
                    )
                    .when_some(self.error.as_ref(), |this, err| {
                        this.child(
                            Alert::error(
                                "otp-auth-error",
                                format_auth_error(lang, err, self.rate_limit_remaining),
                            )
                            .title(tr(lang, TextKey::AuthErrTitle)),
                        )
                    })
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::OtpLabel)),
                            )
                            .child(
                                Input::new(&self.otp_input)
                                    .content_type(InputContentType::OneTimeCode)
                                    .cleanable(!self.busy)
                                    .disabled(self.busy)
                                    .tab_index(1),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr(lang, TextKey::OtpHint)),
                            ),
                    )
                    .child(
                        Button::new("login-verify-otp")
                            .primary()
                            .w_full()
                            .loading(self.busy)
                            .disabled(self.busy || rl_blocked)
                            .label(if self.busy {
                                tr(lang, TextKey::VerifyingOtpCta)
                            } else {
                                tr(lang, TextKey::VerifyOtpCta)
                            })
                            .icon(IconName::Check)
                            .tab_index(2)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_otp(window, cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("login-otp-back")
                                    .ghost()
                                    .compact()
                                    .icon(IconName::ArrowLeft)
                                    .label(tr(lang, TextKey::BackCta))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.go_back_to_credentials(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("login-otp-resend")
                                    .ghost()
                                    .compact()
                                    .icon(IconName::RefreshCw)
                                    .disabled(self.busy || self.resend_cooldown > 0 || rl_blocked)
                                    .label(resend_label)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.resend_otp(window, cx);
                                    })),
                            ),
                    )
            }
        };

        let footer_action = match self.mode {
            LoginMode::Initial => Button::new("login-offline-bypass")
                .link()
                .compact()
                .label(tr(lang, TextKey::ContinueOfflineCta))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.attempt_id = this.attempt_id.wrapping_add(1);
                    this.clear_ephemeral_secrets();
                    this.password_input.update(cx, |s, cx| s.clean(window, cx));
                    this.otp_input.update(cx, |s, cx| s.clean(window, cx));
                    cx.emit(LoginEvent::SkippedOffline);
                })),
            LoginMode::SwitchAccount => Button::new("login-cancel-switch")
                .link()
                .compact()
                .label(tr(lang, TextKey::CancelSwitchCta))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.attempt_id = this.attempt_id.wrapping_add(1);
                    this.clear_ephemeral_secrets();
                    this.password_input.update(cx, |s, cx| s.clean(window, cx));
                    this.otp_input.update(cx, |s, cx| s.clean(window, cx));
                    cx.emit(LoginEvent::CancelledSwitch);
                })),
        };

        div()
            .id("login-screen")
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .p(px(24.0))
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                card.child(body).child(
                    h_flex()
                        .items_center()
                        .justify_center()
                        .px(px(24.0))
                        .py(px(14.0))
                        .border_t_1()
                        .border_color(theme.border)
                        .bg(theme.background)
                        .child(footer_action),
                ),
            )
    }
}
