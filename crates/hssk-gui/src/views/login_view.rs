use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputContentType, InputEvent, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit, ParentElement as _, Render,
    Role, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Window,
    div, img, relative, rems,
};
use hssk_platform::auth::{AuthSession, Credentials, OtpCode};
use hssk_platform::errors::AuthError;
use hssk_platform::events::Language;
use hssk_platform::ui_settings::ThemePreference;
use zeroize::Zeroize;

use crate::app::assets::ASSET_APP_ICON;
use crate::app::root::LoginMode;
use crate::app::theme::{recessed_bg, strong_border, surface_tint};
use crate::components::TitlebarTabStrip;
use crate::controllers::{SessionController, SessionEvent};
use crate::i18n::{TextKey, format_auth_error, tr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginStep {
    Credentials,
    Otp,
}

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginValidationError {
    EmptyUsername,
    EmptyPassword,
    EmptyOtp,
}

/// Trim surrounding whitespace on username and verify neither username nor password is empty.
pub fn validate_credentials_input(
    username: &str,
    password: &str,
) -> Result<String, LoginValidationError> {
    let trimmed_user = username.trim();
    if trimmed_user.is_empty() {
        return Err(LoginValidationError::EmptyUsername);
    }
    if password.is_empty() {
        return Err(LoginValidationError::EmptyPassword);
    }
    Ok(trimmed_user.to_string())
}

/// Trim outer whitespace/newlines on OTP input WITHOUT stripping leading zeros.
pub fn normalize_otp_input(raw: &str) -> Result<String, LoginValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LoginValidationError::EmptyOtp);
    }
    Ok(trimmed.to_string())
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum LoginEvent {
    Completed {
        session: AuthSession,
        username: String,
    },
    SkippedOffline,
    CancelledSwitch,
    LanguageChanged(Language),
    ThemeChanged(ThemePreference),
}

pub struct LoginView {
    mode: LoginMode,
    lang: Language,
    theme_pref: ThemePreference,
    step: LoginStep,
    session: Entity<SessionController>,
    username_input: Entity<InputState>,
    password_input: Entity<InputState>,
    otp_input: Entity<InputState>,
    submitted_username: Option<String>,
    masked_phone: Option<String>,
    validation_error: Option<LoginValidationError>,
    error: Option<AuthError>,
    rate_limit_remaining: Option<u64>,
    resend_cooldown: u64,
    cooldown_epoch: u64,
    awaiting_challenge_advance: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<LoginEvent> for LoginView {}

impl Drop for LoginView {
    fn drop(&mut self) {
        self.cooldown_epoch = self.cooldown_epoch.wrapping_add(1);
    }
}

fn next_theme(pref: ThemePreference) -> ThemePreference {
    match pref {
        ThemePreference::System => ThemePreference::Light,
        ThemePreference::Light => ThemePreference::Dark,
        ThemePreference::Dark => ThemePreference::System,
    }
}

fn theme_icon(pref: ThemePreference) -> IconName {
    match pref {
        ThemePreference::System => IconName::Monitor,
        ThemePreference::Light => IconName::Sun,
        ThemePreference::Dark => IconName::Moon,
    }
}

fn theme_label(lang: Language, pref: ThemePreference) -> &'static str {
    match pref {
        ThemePreference::System => tr(lang, TextKey::ThemeSystem),
        ThemePreference::Light => tr(lang, TextKey::ThemeLight),
        ThemePreference::Dark => tr(lang, TextKey::ThemeDark),
    }
}

fn validation_error_text(lang: Language, err: LoginValidationError) -> &'static str {
    match err {
        LoginValidationError::EmptyUsername => tr(lang, TextKey::LoginErrEmptyUsername),
        LoginValidationError::EmptyPassword => tr(lang, TextKey::LoginErrEmptyPassword),
        LoginValidationError::EmptyOtp => tr(lang, TextKey::LoginErrEmptyOtp),
    }
}

impl LoginView {
    pub fn new(
        mode: LoginMode,
        lang: Language,
        theme_pref: ThemePreference,
        last_username: Option<&str>,
        session: Entity<SessionController>,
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
            |this, _entity, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.clear_errors_on_edit(cx);
                }
                InputEvent::PressEnter { .. } if this.step == LoginStep::Credentials => {
                    let pw_focus = this.password_input.read(cx).focus_handle(cx);
                    pw_focus.focus(window, cx);
                }
                _ => {}
            },
        );
        let sub_pw = cx.subscribe_in(
            &password_input,
            window,
            |this, _entity, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.clear_errors_on_edit(cx);
                }
                InputEvent::PressEnter { .. } if this.step == LoginStep::Credentials => {
                    this.submit_credentials(window, cx);
                }
                _ => {}
            },
        );
        let sub_otp = cx.subscribe_in(
            &otp_input,
            window,
            |this, _entity, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.clear_errors_on_edit(cx);
                }
                InputEvent::PressEnter { .. } if this.step == LoginStep::Otp => {
                    this.submit_otp(window, cx);
                }
                _ => {}
            },
        );

        let obs_session = cx.observe(&session, |_, _, cx| cx.notify());

        let sub_session = cx.subscribe_in(
            &session,
            window,
            |this, _ctrl, ev: &SessionEvent, window, cx| match ev {
                SessionEvent::ChallengeSent { masked_phone } => {
                    if !masked_phone.is_empty() || this.masked_phone.is_none() {
                        this.masked_phone = Some(masked_phone.clone());
                    }
                    this.error = None;
                    this.validation_error = None;
                    this.step = LoginStep::Otp;
                    this.password_input.update(cx, |s, cx| s.clean(window, cx));
                    if this.awaiting_challenge_advance {
                        this.otp_input.update(cx, |s, cx| s.clean(window, cx));
                    }
                    this.awaiting_challenge_advance = false;
                    this.start_cooldown_timer(None, Some(30), cx);
                    this.otp_input.focus_handle(cx).focus(window, cx);
                    cx.notify();
                }
                SessionEvent::Authenticated { session, username } => {
                    this.error = None;
                    this.validation_error = None;
                    this.submitted_username = None;
                    this.awaiting_challenge_advance = false;
                    this.password_input.update(cx, |s, cx| s.clean(window, cx));
                    this.otp_input.update(cx, |s, cx| s.clean(window, cx));
                    cx.emit(LoginEvent::Completed {
                        session: session.clone(),
                        username: username.clone(),
                    });
                }
                SessionEvent::AuthFailed(err) => {
                    if let AuthError::RateLimited {
                        retry_after_secs: Some(secs),
                        ..
                    } = err
                    {
                        this.start_cooldown_timer(Some(*secs), None, cx);
                    }
                    if matches!(err, AuthError::InvalidCredentials { .. }) {
                        if this.step == LoginStep::Otp {
                            this.step = LoginStep::Credentials;
                            this.masked_phone = None;
                        }
                        this.password_input.update(cx, |s, cx| s.clean(window, cx));
                        this.password_input.focus_handle(cx).focus(window, cx);
                    }
                    if matches!(err, AuthError::OtpExpired { .. }) {
                        this.resend_cooldown = 0;
                        this.otp_input.update(cx, |s, cx| s.clean(window, cx));
                        this.otp_input.focus_handle(cx).focus(window, cx);
                    }
                    this.awaiting_challenge_advance = false;
                    this.validation_error = None;
                    this.error = Some(err.clone());
                    cx.notify();
                }
                SessionEvent::ProfileRefreshed(_) | SessionEvent::SignedOut => {}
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
            theme_pref,
            step: LoginStep::Credentials,
            session,
            username_input,
            password_input,
            otp_input,
            submitted_username: None,
            masked_phone: None,
            validation_error: None,
            error: None,
            rate_limit_remaining: None,
            resend_cooldown: 0,
            cooldown_epoch: 0,
            awaiting_challenge_advance: false,
            _subs: vec![sub_user, sub_pw, sub_otp, obs_session, sub_session],
        }
    }

    fn clear_errors_on_edit(&mut self, cx: &mut Context<Self>) {
        let had_err = self.error.take().is_some();
        let had_val = self.validation_error.take().is_some();
        if had_err || had_val {
            cx.notify();
        }
    }

    fn toggle_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lang = self.lang.toggled();
        let lang = self.lang;
        self.username_input.update(cx, |s, cx| {
            s.set_placeholder(tr(lang, TextKey::UsernamePlaceholder), window, cx);
        });
        self.password_input.update(cx, |s, cx| {
            s.set_placeholder(tr(lang, TextKey::PasswordPlaceholder), window, cx);
        });
        self.otp_input.update(cx, |s, cx| {
            s.set_placeholder(tr(lang, TextKey::OtpPlaceholder), window, cx);
        });
        cx.emit(LoginEvent::LanguageChanged(self.lang));
        cx.notify();
    }

    fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        self.theme_pref = next_theme(self.theme_pref);
        cx.emit(LoginEvent::ThemeChanged(self.theme_pref));
        cx.notify();
    }

    fn clean_ephemeral_inputs_and_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.session
            .update(cx, |ctrl, _| ctrl.clear_ephemeral_secrets());
        self.submitted_username = None;
        self.password_input.update(cx, |s, cx| s.clean(window, cx));
        self.otp_input.update(cx, |s, cx| s.clean(window, cx));
    }

    fn go_back_to_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step = LoginStep::Credentials;
        self.masked_phone = None;
        self.error = None;
        self.validation_error = None;
        self.awaiting_challenge_advance = false;
        self.clean_ephemeral_inputs_and_secrets(window, cx);
        self.password_input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn submit_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).is_busy() || self.rate_limit_remaining.unwrap_or(0) > 0 {
            return;
        }
        let raw_user = self.username_input.read(cx).value().to_string();
        let password = self.password_input.read(cx).value().to_string();

        let username = match validate_credentials_input(&raw_user, &password) {
            Ok(user) => user,
            Err(val_err) => {
                self.error = None;
                self.validation_error = Some(val_err);
                match val_err {
                    LoginValidationError::EmptyUsername => {
                        self.username_input.focus_handle(cx).focus(window, cx);
                    }
                    LoginValidationError::EmptyPassword | LoginValidationError::EmptyOtp => {
                        self.password_input.focus_handle(cx).focus(window, cx);
                    }
                }
                cx.notify();
                return;
            }
        };

        self.error = None;
        self.validation_error = None;
        self.submitted_username = Some(username.clone());
        self.awaiting_challenge_advance = true;
        let creds = Credentials::new(username, password);
        self.session.update(cx, |ctrl, cx| {
            ctrl.initiate_signin(creds, window, cx);
        });
    }

    fn resend_otp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).is_busy()
            || self.resend_cooldown > 0
            || self.rate_limit_remaining.unwrap_or(0) > 0
        {
            return;
        }
        self.error = None;
        self.validation_error = None;
        self.awaiting_challenge_advance = false;
        let resent = self
            .session
            .update(cx, |ctrl, cx| ctrl.resend_signin(window, cx));
        if !resent {
            self.go_back_to_credentials(window, cx);
        }
    }

    fn submit_otp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).is_busy() || self.rate_limit_remaining.unwrap_or(0) > 0 {
            return;
        }

        let raw_otp = self.otp_input.read(cx).value().to_string();
        let otp_raw = match normalize_otp_input(&raw_otp) {
            Ok(code) => code,
            Err(val_err) => {
                self.error = None;
                self.validation_error = Some(val_err);
                self.otp_input.focus_handle(cx).focus(window, cx);
                cx.notify();
                return;
            }
        };

        self.error = None;
        self.validation_error = None;
        let mut otp = OtpCode::new(otp_raw);
        let otp_for_ctrl = otp.clone();
        otp.zeroize();
        self.session.update(cx, |ctrl, cx| {
            ctrl.verify_otp(otp_for_ctrl, window, cx);
        });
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
        if event.keystroke.key == "escape" {
            if self.step == LoginStep::Otp {
                cx.stop_propagation();
                self.go_back_to_credentials(window, cx);
            } else if self.mode == LoginMode::SwitchAccount {
                cx.stop_propagation();
                self.clean_ephemeral_inputs_and_secrets(window, cx);
                cx.emit(LoginEvent::CancelledSwitch);
            }
        }
    }

    fn render_step_pill(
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
            (theme.tab_active, theme.foreground, strong_border(theme))
        } else if completed {
            (
                surface_tint(theme.success, is_dark),
                theme.success,
                theme.success.alpha(0.35),
            )
        } else {
            (
                gpui_kit::transparent_black(),
                theme.muted_foreground,
                gpui_kit::transparent_black(),
            )
        };

        h_flex()
            .id(if index == 0 { "step-0" } else { "step-1" })
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded(theme.radius_tokens().md)
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .when(completed, |el| {
                el.child(Icon::new(IconName::Check).with_size(Size::XSmall))
            })
            .child(div().whitespace_nowrap().child(label.to_string()))
    }

    fn render_trust_point(icon: IconName, label: &str, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap_2()
            .child(
                div()
                    .mt_0p5()
                    .flex_shrink_0()
                    .text_color(theme.primary)
                    .child(Icon::new(icon).with_size(Size::XSmall)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .text_xs()
                    .line_height(relative(1.45))
                    .text_color(theme.foreground)
                    .child(label.to_string()),
            )
    }

    fn render_error_callout(&self, cx: &App) -> Option<impl IntoElement> {
        let lang = self.lang;
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let danger = theme.danger;

        let (heading, detail) = if let Some(val_err) = self.validation_error {
            (None, validation_error_text(lang, val_err).to_string())
        } else {
            let err = self.error.as_ref()?;
            (
                Some(tr(lang, TextKey::AuthErrTitle)),
                format_auth_error(lang, err, self.rate_limit_remaining),
            )
        };

        Some(
            h_flex()
                .id("login-callout-error")
                .role(Role::Alert)
                .w_full()
                .min_w_0()
                .items_start()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(theme.radius_tokens().md)
                .border_1()
                .border_color(danger.alpha(0.35))
                .bg(surface_tint(danger, is_dark))
                .child(
                    div()
                        .mt_0p5()
                        .flex_shrink_0()
                        .text_color(danger)
                        .child(Icon::new(IconName::CircleAlert).with_size(Size::XSmall)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .when_some(heading, |col, title| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(danger)
                                    .child(title),
                            )
                        })
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_xs()
                                .line_height(relative(1.45))
                                .text_color(theme.foreground)
                                .child(detail),
                        ),
                ),
        )
    }
}

impl Render for LoginView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let theme_pref = self.theme_pref;
        let busy = self.session.read(cx).is_busy();
        let rl_remaining = self.rate_limit_remaining;
        let rl_blocked = rl_remaining.unwrap_or(0) > 0;
        let version = hssk_platform::crate_version();

        let left_trust_rail = v_flex()
            .w(rems(17.0))
            .min_w_0()
            .overflow_hidden()
            .gap_4()
            .flex_shrink_0()
            .p_6()
            .justify_between()
            .bg(recessed_bg(theme))
            .border_r_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap_2p5()
                            .child(
                                img(ASSET_APP_ICON)
                                    .size_9()
                                    .object_fit(ObjectFit::Contain)
                                    .flex_shrink_0(),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(tr(lang, TextKey::AppTitle)),
                                    )
                                    .child(
                                        div()
                                            .self_start()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(theme.radius_tokens().sm)
                                            .border_1()
                                            .border_color(theme.border)
                                            .bg(theme.popover)
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(format!("v{version}")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_xs()
                            .line_height(relative(1.5))
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::LoginSubtitle)),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_3()
                            .pt_0p5()
                            .child(Self::render_trust_point(
                                IconName::Lock,
                                tr(lang, TextKey::LoginTrustDirectHttps),
                                cx,
                            ))
                            .child(Self::render_trust_point(
                                IconName::KeyRound,
                                tr(lang, TextKey::LoginTrustKeychain),
                                cx,
                            ))
                            .child(Self::render_trust_point(
                                IconName::ShieldCheck,
                                tr(lang, TextKey::LoginTrustDryRunDefault),
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .line_height(relative(1.4))
                    .pt_3p5()
                    .border_t_1()
                    .border_color(theme.border)
                    .text_xs()
                    .text_color(theme.muted_foreground.alpha(0.8))
                    .child(tr(lang, TextKey::LoginTrustFooter)),
            );

        let form_title = match self.step {
            LoginStep::Credentials => match self.mode {
                LoginMode::Initial => tr(lang, TextKey::LoginTitle),
                LoginMode::SwitchAccount => tr(lang, TextKey::LoginSwitchTitle),
            },
            LoginStep::Otp => tr(lang, TextKey::OtpTitle),
        };

        let form_header = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(form_title),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .flex_shrink_0()
                    .child(self.render_step_pill(
                        0,
                        tr(lang, TextKey::StepCredentials),
                        self.step == LoginStep::Credentials,
                        self.step == LoginStep::Otp,
                        cx,
                    ))
                    .child(self.render_step_pill(
                        1,
                        tr(lang, TextKey::StepOtp),
                        self.step == LoginStep::Otp,
                        false,
                        cx,
                    )),
            );

        let callout = self.render_error_callout(cx);

        let form_body = match self.step {
            LoginStep::Credentials => {
                let cta_label = if busy {
                    tr(lang, TextKey::SigningInCta).to_string()
                } else if let Some(secs) = rl_remaining {
                    format!("{} ({secs}s)", tr(lang, TextKey::SignInCta))
                } else {
                    tr(lang, TextKey::SignInCta).to_string()
                };

                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_3p5()
                    .when_some(callout, |this, el| this.child(el))
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1p5()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::UsernameLabel)),
                            )
                            .child(
                                Input::new(&self.username_input)
                                    .prefix(Icon::new(IconName::User).with_size(Size::Small))
                                    .content_type(InputContentType::Username)
                                    .cleanable(!busy)
                                    .disabled(busy)
                                    .tab_index(1),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1p5()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::PasswordLabel)),
                            )
                            .child(
                                Input::new(&self.password_input)
                                    .prefix(Icon::new(IconName::Lock).with_size(Size::Small))
                                    .content_type(InputContentType::Password)
                                    .mask_toggle()
                                    .disabled(busy)
                                    .tab_index(2),
                            ),
                    )
                    .child(
                        Button::new("login-submit-creds")
                            .primary()
                            .w_full()
                            .loading(busy)
                            .disabled(busy || rl_blocked)
                            .label(cta_label)
                            .icon(IconName::ArrowRight)
                            .tab_index(3)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_credentials(window, cx);
                            })),
                    )
            }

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
                let verify_label = if busy {
                    tr(lang, TextKey::VerifyingOtpCta).to_string()
                } else if let Some(secs) = rl_remaining {
                    format!("{} ({secs}s)", tr(lang, TextKey::VerifyOtpCta))
                } else {
                    tr(lang, TextKey::VerifyOtpCta).to_string()
                };

                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_3p5()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_3()
                            .py_2p5()
                            .rounded(theme.radius_tokens().md)
                            .border_1()
                            .border_color(theme.border)
                            .bg(recessed_bg(theme))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start()
                                    .gap_2()
                                    .child(
                                        div()
                                            .mt_0p5()
                                            .flex_shrink_0()
                                            .text_color(theme.primary)
                                            .child(
                                                Icon::new(IconName::ShieldCheck)
                                                    .with_size(Size::Small),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .line_height(relative(1.4))
                                            .text_xs()
                                            .text_color(theme.foreground)
                                            .child(format!(
                                                "{} {phone_text}",
                                                tr(lang, TextKey::OtpSentHintPrefix)
                                            )),
                                    ),
                            )
                            .when_some(self.submitted_username.clone(), |row, user| {
                                row.child(
                                    div()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(user),
                                )
                            }),
                    )
                    .when_some(callout, |this, el| this.child(el))
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1p5()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::OtpLabel)),
                            )
                            .child(
                                Input::new(&self.otp_input)
                                    .prefix(Icon::new(IconName::KeyRound).with_size(Size::Small))
                                    .content_type(InputContentType::OneTimeCode)
                                    .cleanable(!busy)
                                    .disabled(busy)
                                    .tab_index(1),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .line_height(relative(1.4))
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr(lang, TextKey::OtpHint)),
                            ),
                    )
                    .child(
                        Button::new("login-verify-otp")
                            .primary()
                            .w_full()
                            .loading(busy)
                            .disabled(busy || rl_blocked)
                            .label(verify_label)
                            .icon(IconName::Check)
                            .tab_index(2)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_otp(window, cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("login-otp-back")
                                    .ghost()
                                    .compact()
                                    .small()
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
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .disabled(busy || self.resend_cooldown > 0 || rl_blocked)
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
                .ghost()
                .compact()
                .xsmall()
                .label(tr(lang, TextKey::ContinueOfflineCta))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.clean_ephemeral_inputs_and_secrets(window, cx);
                    cx.emit(LoginEvent::SkippedOffline);
                })),
            LoginMode::SwitchAccount => Button::new("login-cancel-switch")
                .ghost()
                .compact()
                .xsmall()
                .label(tr(lang, TextKey::CancelSwitchCta))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.clean_ephemeral_inputs_and_secrets(window, cx);
                    cx.emit(LoginEvent::CancelledSwitch);
                })),
        };

        let right_auth_form = v_flex()
            .flex_1()
            .min_w_0()
            .p_6()
            .justify_between()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .child(form_header)
                    .child(form_body),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_4()
                    .mt_5()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(footer_action)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .child(
                                Button::new("login-theme-toggle")
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .icon(theme_icon(theme_pref))
                                    .label(theme_label(lang, theme_pref))
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.cycle_theme(cx);
                                    })),
                            )
                            .child(
                                Button::new("login-lang-toggle")
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::Globe)
                                    .label(tr(lang, TextKey::LangSwitchLabel))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_language(window, cx);
                                    })),
                            ),
                    ),
            );

        v_flex()
            .id("login-screen")
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(TitlebarTabStrip::new().center_title("HSSK Tools"))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .child(
                        h_flex()
                            .w_full()
                            .max_w(rems(49.0))
                            .rounded(theme.radius_tokens().xl)
                            .border_1()
                            .border_color(strong_border(theme))
                            .bg(theme.popover)
                            .overflow_hidden()
                            .items_stretch()
                            .child(left_trust_rail)
                            .child(right_auth_form),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LoginValidationError, normalize_otp_input, validate_credentials_input,
        validation_error_text,
    };
    use hssk_platform::events::Language;

    #[test]
    fn validate_credentials_requires_non_empty_user_and_password_and_trims_username() {
        assert_eq!(
            validate_credentials_input("   ", "secret"),
            Err(LoginValidationError::EmptyUsername)
        );
        assert_eq!(
            validate_credentials_input("admin_20045", ""),
            Err(LoginValidationError::EmptyPassword)
        );
        assert_eq!(
            validate_credentials_input("  admin_20045  ", "my pass"),
            Ok("admin_20045".to_string())
        );
    }

    #[test]
    fn normalize_otp_rejects_blank_and_preserves_leading_zeros() {
        assert_eq!(
            normalize_otp_input("  \n\t "),
            Err(LoginValidationError::EmptyOtp)
        );
        assert_eq!(normalize_otp_input(" 004812\n"), Ok("004812".to_string()));
    }

    #[test]
    fn validation_errors_have_distinct_non_empty_vi_and_en_messages() {
        for lang in [Language::Vi, Language::En] {
            let u = validation_error_text(lang, LoginValidationError::EmptyUsername);
            let p = validation_error_text(lang, LoginValidationError::EmptyPassword);
            let o = validation_error_text(lang, LoginValidationError::EmptyOtp);
            assert!(!u.is_empty());
            assert!(!p.is_empty());
            assert!(!o.is_empty());
            assert_ne!(u, p);
            assert_ne!(p, o);
        }
    }
}
