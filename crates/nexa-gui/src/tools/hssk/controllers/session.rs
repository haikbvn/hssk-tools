use std::sync::Arc;

use gpui_kit::{Context, EventEmitter, Window};
use nexa_platform::errors::AuthError;
use nexa_platform::secrets::{Credentials, OtpCode, TokenData};
use nexa_tool_hssk::{
    AuthSession, HsskSessionService, ProfileData, ProfileOutcome, SigninChallenge, SigninOutcome,
};
use zeroize::Zeroize;

use crate::shared::async_bridge::{spawn_tokio_once, spawn_tokio_once_in};

/// Observable HSSK session state owned by [`HsskSessionController`].
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum SessionState {
    Offline,
    Authenticated {
        token: TokenData,
        profile: Option<ProfileData>,
    },
}

/// Events emitted by [`HsskSessionController`].
#[derive(Debug, Clone)]
pub enum SessionEvent {
    ChallengeSent { masked_phone: String },
    Authenticated { username: String },
    AuthFailed(AuthError),
    ProfileRefreshed(ProfileOutcome),
    SignedOut,
}

enum InitiateSigninResult {
    OtpRequired(SigninChallenge),
    Authenticated {
        session: Box<AuthSession>,
        username: String,
    },
}

/// GPUI entity controller managing HSSK 2-step authentication, token restoration, and
/// facility profile hydration.
pub struct HsskSessionController {
    service: HsskSessionService,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    state: SessionState,
    pending_creds: Option<Credentials>,
    masked_phone: Option<String>,
    busy: bool,
    attempt_id: u64,
    last_error: Option<AuthError>,
}

impl EventEmitter<SessionEvent> for HsskSessionController {}

impl Drop for HsskSessionController {
    fn drop(&mut self) {
        self.clear_ephemeral_secrets();
    }
}

impl HsskSessionController {
    pub fn new(
        service: HsskSessionService,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        initial_state: SessionState,
    ) -> Self {
        Self {
            service,
            tokio_rt,
            state: initial_state,
            pending_creds: None,
            masked_phone: None,
            busy: false,
            attempt_id: 0,
            last_error: None,
        }
    }

    /// Restore any valid saved token and cached facility profile from local storage
    /// without performing any network calls.
    pub fn restore_initial_state(service: &HsskSessionService) -> SessionState {
        let restored = service.restore_session();
        let skew = service.config().token_exp_skew;
        match restored.token {
            Some(token) if token.is_valid(skew) => SessionState::Authenticated {
                token,
                profile: restored.profile,
            },
            _ => SessionState::Offline,
        }
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    pub fn token(&self) -> Option<&TokenData> {
        match &self.state {
            SessionState::Authenticated { token, .. } => Some(token),
            SessionState::Offline => None,
        }
    }

    pub fn profile(&self) -> Option<&ProfileData> {
        match &self.state {
            SessionState::Authenticated { profile, .. } => profile.as_ref(),
            SessionState::Offline => None,
        }
    }

    pub fn is_authenticated(&self) -> bool {
        matches!(self.state, SessionState::Authenticated { .. })
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Zeroize in-memory sign-in credentials and pending challenge state without altering
    /// any existing [`SessionState::Authenticated`].
    pub fn clear_ephemeral_secrets(&mut self) {
        if let Some(mut creds) = self.pending_creds.take() {
            creds.zeroize();
        }
        self.masked_phone = None;
    }

    /// Step 1 of 2-step sign-in (`signin_v2`).
    pub fn initiate_signin(&mut self, creds: Credentials, window: &Window, cx: &mut Context<Self>) {
        self.attempt_id = self.attempt_id.wrapping_add(1);
        let req_attempt = self.attempt_id;
        self.busy = true;
        self.last_error = None;
        self.pending_creds = Some(creds.clone());
        cx.notify();

        let svc = self.service.clone();
        let username = creds.username.clone();
        spawn_tokio_once_in(
            self.tokio_rt.clone(),
            window,
            cx,
            async move {
                match svc.initiate_signin_outcome(&creds).await? {
                    SigninOutcome::OtpRequired(challenge) => {
                        Ok(InitiateSigninResult::OtpRequired(challenge))
                    }
                    SigninOutcome::Authenticated(token) => {
                        let session = svc.commit_authenticated_session(token).await?;
                        Ok(InitiateSigninResult::Authenticated {
                            session: Box::new(session),
                            username,
                        })
                    }
                }
            },
            move |this, res, _window, cx| {
                if this.attempt_id != req_attempt {
                    return;
                }
                this.busy = false;
                match res {
                    Ok(InitiateSigninResult::OtpRequired(challenge)) => {
                        this.masked_phone = Some(challenge.masked_phone.clone());
                        this.last_error = None;
                        cx.emit(SessionEvent::ChallengeSent {
                            masked_phone: challenge.masked_phone,
                        });
                    }
                    Ok(InitiateSigninResult::Authenticated { session, username }) => {
                        let session = *session;
                        this.clear_ephemeral_secrets();
                        this.last_error = None;
                        let profile = match &session.profile {
                            ProfileOutcome::Loaded(p) => Some(p.clone()),
                            ProfileOutcome::Unavailable { .. } => None,
                        };
                        this.state = SessionState::Authenticated {
                            token: session.token.clone(),
                            profile,
                        };
                        cx.emit(SessionEvent::Authenticated { username });
                    }
                    Err(err) => {
                        if matches!(err, AuthError::InvalidCredentials { .. }) {
                            this.clear_ephemeral_secrets();
                        }
                        this.last_error = Some(err.clone());
                        cx.emit(SessionEvent::AuthFailed(err));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Request OTP re-delivery (`send-otp`) using the pending credentials.
    /// Returns `false` if no pending credentials exist.
    pub fn resend_signin(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(creds) = self.pending_creds.clone() else {
            return false;
        };
        self.attempt_id = self.attempt_id.wrapping_add(1);
        let req_attempt = self.attempt_id;
        self.busy = true;
        self.last_error = None;
        cx.notify();

        let svc = self.service.clone();
        spawn_tokio_once_in(
            self.tokio_rt.clone(),
            window,
            cx,
            async move { svc.resend_otp(&creds).await },
            move |this, res, _window, cx| {
                if this.attempt_id != req_attempt {
                    return;
                }
                this.busy = false;
                match res {
                    Ok(()) => {
                        this.last_error = None;
                        let masked_phone = this.masked_phone.clone().unwrap_or_default();
                        cx.emit(SessionEvent::ChallengeSent { masked_phone });
                    }
                    Err(err) => {
                        if matches!(err, AuthError::InvalidCredentials { .. }) {
                            this.clear_ephemeral_secrets();
                        }
                        this.last_error = Some(err.clone());
                        cx.emit(SessionEvent::AuthFailed(err));
                    }
                }
                cx.notify();
            },
        );
        true
    }

    /// Step 2 of 2-step sign-in (`check-otp` + token persistence + profile hydration).
    pub fn verify_otp(&mut self, mut otp: OtpCode, window: &Window, cx: &mut Context<Self>) {
        let Some(creds) = self.pending_creds.clone() else {
            otp.zeroize();
            let err = AuthError::OtpRejected {
                message: "missing pending credentials".to_string(),
            };
            self.last_error = Some(err.clone());
            cx.emit(SessionEvent::AuthFailed(err));
            cx.notify();
            return;
        };

        self.attempt_id = self.attempt_id.wrapping_add(1);
        let req_attempt = self.attempt_id;
        self.busy = true;
        self.last_error = None;
        let otp_for_task = otp.clone();
        let username = creds.username.clone();
        otp.zeroize();
        cx.notify();

        let svc = self.service.clone();
        spawn_tokio_once_in(
            self.tokio_rt.clone(),
            window,
            cx,
            async move { svc.verify_otp_and_commit(&creds, &otp_for_task).await },
            move |this, res, _window, cx| {
                if this.attempt_id != req_attempt {
                    return;
                }
                this.busy = false;
                match res {
                    Ok(session) => {
                        this.clear_ephemeral_secrets();
                        this.last_error = None;
                        let profile = match &session.profile {
                            ProfileOutcome::Loaded(p) => Some(p.clone()),
                            ProfileOutcome::Unavailable { .. } => None,
                        };
                        this.state = SessionState::Authenticated {
                            token: session.token.clone(),
                            profile,
                        };
                        cx.emit(SessionEvent::Authenticated { username });
                    }
                    Err(err) => {
                        this.last_error = Some(err.clone());
                        cx.emit(SessionEvent::AuthFailed(err));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Refresh facility profile metadata for the active token.
    pub fn refresh_profile(&mut self, cx: &mut Context<Self>) {
        let Some(token_str) = self.token().map(|t| t.token.clone()) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();

        let svc = self.service.clone();
        spawn_tokio_once(
            self.tokio_rt.clone(),
            cx,
            async move { svc.refresh_profile(&token_str).await },
            move |this, res, cx| {
                this.busy = false;
                match res {
                    Ok(outcome) => {
                        if let ProfileOutcome::Loaded(ref p) = outcome
                            && let SessionState::Authenticated { profile, .. } = &mut this.state
                        {
                            *profile = Some(p.clone());
                        }
                        cx.emit(SessionEvent::ProfileRefreshed(outcome));
                    }
                    Err(err) => {
                        this.last_error = Some(err.clone());
                        cx.emit(SessionEvent::AuthFailed(err));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Clear persisted token and cached profile and transition to [`SessionState::Offline`].
    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.clear_ephemeral_secrets();
        if let Err(err) = self.service.logout() {
            tracing::warn!(error = %err, "failed to clear session on sign-out");
        }
        self.mark_signed_out(cx);
    }

    /// Mark the controller signed out after an external/shell session clear
    /// (e.g. `ToolManagementService::clear_tool_session` / `GuiToolInstance::on_session_cleared`).
    pub fn mark_signed_out(&mut self, cx: &mut Context<Self>) {
        self.attempt_id = self.attempt_id.wrapping_add(1);
        self.busy = false;
        self.clear_ephemeral_secrets();
        self.state = SessionState::Offline;
        self.last_error = None;
        cx.emit(SessionEvent::SignedOut);
        cx.notify();
    }
}
