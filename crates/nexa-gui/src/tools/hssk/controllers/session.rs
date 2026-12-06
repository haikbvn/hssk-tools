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
        self.attempt_id = self.attempt_id.wrapping_add(1);
        let req_attempt = self.attempt_id;
        let expected_token = token_str.clone();
        self.busy = true;
        cx.notify();

        let svc = self.service.clone();
        spawn_tokio_once(
            self.tokio_rt.clone(),
            cx,
            async move { svc.refresh_profile(&token_str).await },
            move |this, res, cx| {
                if let Some(event) =
                    this.apply_refresh_profile_result(req_attempt, &expected_token, res)
                {
                    cx.emit(event);
                    cx.notify();
                }
            },
        );
    }

    fn apply_refresh_profile_result(
        &mut self,
        req_attempt: u64,
        expected_token: &str,
        res: Result<ProfileOutcome, AuthError>,
    ) -> Option<SessionEvent> {
        if self.attempt_id != req_attempt
            || self.token().map(|t| t.token.as_str()) != Some(expected_token)
        {
            return None;
        }
        self.busy = false;
        match res {
            Ok(outcome) => {
                if let ProfileOutcome::Loaded(ref p) = outcome
                    && let SessionState::Authenticated { profile, .. } = &mut self.state
                {
                    *profile = Some(p.clone());
                }
                self.last_error = None;
                Some(SessionEvent::ProfileRefreshed(outcome))
            }
            Err(err) => {
                self.last_error = Some(err.clone());
                Some(SessionEvent::AuthFailed(err))
            }
        }
    }

    /// Clear persisted token and cached profile and transition to [`SessionState::Offline`].
    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.clear_ephemeral_secrets();
        let res = self.service.logout();
        if let Err(ref err) = res {
            tracing::warn!(error = %err, "failed to clear session on sign-out");
        }
        let event = self.apply_sign_out_result(res);
        cx.emit(event);
        cx.notify();
    }

    fn apply_sign_out_result(&mut self, res: Result<(), AuthError>) -> SessionEvent {
        self.clear_ephemeral_secrets();
        match res {
            Ok(()) => {
                self.attempt_id = self.attempt_id.wrapping_add(1);
                self.busy = false;
                self.state = SessionState::Offline;
                self.last_error = None;
                SessionEvent::SignedOut
            }
            Err(err) => {
                self.last_error = Some(err.clone());
                SessionEvent::AuthFailed(err)
            }
        }
    }

    /// Mark the controller signed out after an external/shell session clear
    /// (e.g. `ToolManagementService::clear_tool_session` / `GuiToolInstance::on_session_cleared`).
    pub fn mark_signed_out(&mut self, cx: &mut Context<Self>) {
        let event = self.apply_sign_out_result(Ok(()));
        cx.emit(event);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_platform::config::AppSettings;
    use nexa_platform::secrets::InMemorySecretStore;
    use nexa_tool_hssk::HsskConfig;
    use tempfile::tempdir;

    fn make_controller(initial_state: SessionState) -> HsskSessionController {
        let dir = tempdir().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let svc = HsskSessionService::with_secret_store(
            settings,
            HsskConfig::default(),
            Arc::new(InMemorySecretStore::new()),
        );
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        HsskSessionController::new(svc, rt, initial_state)
    }

    #[test]
    fn stale_refresh_profile_ignored_after_sign_out_or_account_switch() {
        let tok_a = TokenData::from_token("token-account-a-123456", Some(9_999_999_999));
        let tok_b = TokenData::from_token("token-account-b-789012", Some(9_999_999_999));
        let profile_a = ProfileData {
            display_name: "Clinic A".to_string(),
            username: "admin_1001_a".to_string(),
            healthfacilities_id: Some("1001".to_string()),
            ..Default::default()
        };
        let profile_b = ProfileData {
            display_name: "Clinic B".to_string(),
            username: "admin_2002_b".to_string(),
            healthfacilities_id: Some("2002".to_string()),
            ..Default::default()
        };

        // 1. Mismatched attempt_id (e.g., sign-in/OTP started while refresh_profile was in flight):
        //    leaves busy=true and state untouched.
        let mut ctrl = make_controller(SessionState::Authenticated {
            token: tok_a.clone(),
            profile: None,
        });
        ctrl.attempt_id = 1;
        let stale_attempt = ctrl.attempt_id;
        ctrl.attempt_id = 2;
        ctrl.busy = true;
        let ev = ctrl.apply_refresh_profile_result(
            stale_attempt,
            &tok_a.token,
            Ok(ProfileOutcome::Loaded(profile_a.clone())),
        );
        assert!(ev.is_none());
        assert!(ctrl.is_busy());
        assert!(ctrl.profile().is_none());

        // 2. Account switched (token changed to Account B even with matching attempt_id):
        //    Account A's profile response MUST NOT overwrite Account B's profile or clear busy.
        ctrl.state = SessionState::Authenticated {
            token: tok_b.clone(),
            profile: Some(profile_b.clone()),
        };
        ctrl.busy = true;
        let ev = ctrl.apply_refresh_profile_result(
            ctrl.attempt_id,
            &tok_a.token,
            Ok(ProfileOutcome::Loaded(profile_a.clone())),
        );
        assert!(ev.is_none());
        assert!(ctrl.is_busy());
        assert_eq!(
            ctrl.profile()
                .and_then(|p| p.healthfacilities_id.as_deref()),
            Some("2002")
        );

        // 3. After sign-out (state is Offline): stale refresh_profile response is ignored.
        let signout_ev = ctrl.apply_sign_out_result(Ok(()));
        assert!(matches!(signout_ev, SessionEvent::SignedOut));
        let ev = ctrl.apply_refresh_profile_result(
            ctrl.attempt_id,
            &tok_b.token,
            Ok(ProfileOutcome::Loaded(profile_b)),
        );
        assert!(ev.is_none());
        assert!(!ctrl.is_authenticated());
        assert!(ctrl.profile().is_none());
    }

    #[test]
    fn sign_out_storage_failure_records_error_instead_of_silent_signed_out() {
        let tok_a = TokenData::from_token("token-account-a-123456", Some(9_999_999_999));
        let profile_a = ProfileData {
            display_name: "Clinic A".to_string(),
            username: "admin_1001_a".to_string(),
            healthfacilities_id: Some("1001".to_string()),
            ..Default::default()
        };
        let mut ctrl = make_controller(SessionState::Authenticated {
            token: tok_a.clone(),
            profile: Some(profile_a),
        });
        ctrl.pending_creds = Some(Credentials::new("admin", "secret"));

        let err = AuthError::PersistenceFailed {
            detail: "keyring delete failed".to_string(),
        };
        let ev = ctrl.apply_sign_out_result(Err(err.clone()));
        assert!(matches!(
            ev,
            SessionEvent::AuthFailed(AuthError::PersistenceFailed { .. })
        ));
        assert_eq!(ctrl.last_error, Some(err));
        assert!(
            ctrl.is_authenticated(),
            "controller must not silently transition to Offline when persisted token survived"
        );
        assert!(ctrl.pending_creds.is_none());
    }
}
