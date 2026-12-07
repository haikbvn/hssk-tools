use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Context, EventEmitter};
use nexa_platform::config::AppSettings;
use nexa_platform::updater::{
    Asset, RELEASES_PAGE_URL, ReleaseInfo, UpdateDownloadError, download_asset, fetch_release_info,
    is_newer, select_asset,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Visual and lifecycle state of the in-app release updater.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking {
        manual: bool,
    },
    UpToDate {
        version: String,
    },
    AvailableLink {
        version: String,
        html_url: String,
        notes: Option<String>,
    },
    AvailableDownload {
        version: String,
        asset: Asset,
        html_url: String,
        notes: Option<String>,
    },
    Downloading {
        version: String,
        pct: u32,
        html_url: String,
        notes: Option<String>,
    },
    ReadyToInstall {
        version: String,
        path: PathBuf,
        html_url: String,
        notes: Option<String>,
    },
    CheckFailed,
    DownloadFailed {
        verify_error: bool,
        html_url: String,
        version: Option<String>,
    },
}

/// Backward-compatible type alias preserved for `shell::controllers` re-exports.
#[allow(dead_code)]
pub type UpdateBannerState = UpdateState;

/// Events emitted by [`UpdaterController`].
#[derive(Debug, Clone)]
pub enum UpdaterEvent {
    StateChanged,
    CheckCompleted { manual: bool },
    DownloadCompleted(PathBuf),
}

enum DownloadMsg {
    Progress(u64, u64),
    Finished(PathBuf),
    Cancelled,
    Failed { verify_error: bool },
}

#[derive(Clone)]
struct DownloadTarget {
    version: String,
    asset: Asset,
    html_url: String,
    notes: Option<String>,
}

fn normalize_releases_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        RELEASES_PAGE_URL.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Pure helper mapping a GitHub release check outcome into the next [`UpdateState`].
pub fn state_for_check_result(
    info: Option<ReleaseInfo>,
    current_version: &str,
    manual: bool,
    os: &str,
    arch: &str,
) -> UpdateState {
    match info {
        Some(release) if is_newer(&release.tag, current_version) => {
            let html_url = normalize_releases_url(&release.html_url);
            let asset = select_asset(&release.assets, os, arch)
                .filter(|a| a.sha256.is_some())
                .cloned();
            match asset {
                Some(asset) => UpdateState::AvailableDownload {
                    version: release.tag,
                    asset,
                    html_url,
                    notes: release.body,
                },
                None => UpdateState::AvailableLink {
                    version: release.tag,
                    html_url,
                    notes: release.body,
                },
            }
        }
        Some(_) => {
            if manual {
                UpdateState::UpToDate {
                    version: current_version.to_string(),
                }
            } else {
                UpdateState::Idle
            }
        }
        None => {
            if manual {
                UpdateState::CheckFailed
            } else {
                UpdateState::Idle
            }
        }
    }
}

/// Pure predicate determining whether the sidebar footer update card should be shown.
///
/// Quiet states (`Idle`, `Checking`, `UpToDate`, `CheckFailed`) never appear in the sidebar.
pub fn should_show_sidebar_card_for_state(
    state: &UpdateState,
    dismissed_version: Option<&str>,
    dismissed_failed: bool,
) -> bool {
    match state {
        UpdateState::Idle
        | UpdateState::Checking { .. }
        | UpdateState::UpToDate { .. }
        | UpdateState::CheckFailed => false,
        UpdateState::Downloading { .. } => true,
        UpdateState::AvailableLink { version, .. }
        | UpdateState::AvailableDownload { version, .. }
        | UpdateState::ReadyToInstall { version, .. } => {
            dismissed_version != Some(version.as_str())
        }
        UpdateState::DownloadFailed { version, .. } => match version.as_deref() {
            Some(ver) => dismissed_version != Some(ver),
            None => !dismissed_failed,
        },
    }
}

/// GPUI controller coordinating silent/manual release checks and verified SHA-256 downloads.
pub struct UpdaterController {
    settings: AppSettings,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    state: UpdateState,
    check_gen: u64,
    download_gen: u64,
    dismissed_version: Option<String>,
    dismissed_failed: bool,
    last_download_target: Option<DownloadTarget>,
    check_cancel: Option<CancellationToken>,
    download_cancel: Option<CancellationToken>,
}

impl EventEmitter<UpdaterEvent> for UpdaterController {}

impl Drop for UpdaterController {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

impl UpdaterController {
    pub fn new(settings: AppSettings, tokio_rt: Arc<tokio::runtime::Runtime>) -> Self {
        Self {
            settings,
            tokio_rt,
            state: UpdateState::Idle,
            check_gen: 0,
            download_gen: 0,
            dismissed_version: None,
            dismissed_failed: false,
            last_download_target: None,
            check_cancel: None,
            download_cancel: None,
        }
    }

    pub fn state(&self) -> &UpdateState {
        &self.state
    }

    /// Returns `true` when the sidebar footer should render an update card/pill.
    pub fn should_show_sidebar_card(&self) -> bool {
        should_show_sidebar_card_for_state(
            &self.state,
            self.dismissed_version.as_deref(),
            self.dismissed_failed,
        )
    }

    /// Returns `true` when an installer download is currently in flight.
    pub fn is_downloading(&self) -> bool {
        matches!(self.state, UpdateState::Downloading { .. })
    }

    /// Returns `true` if a previous downloadable asset is cached for one-click retry.
    pub fn can_retry_download(&self) -> bool {
        self.last_download_target.is_some()
    }

    fn apply_dismiss_card(&mut self) -> bool {
        match &self.state {
            UpdateState::AvailableLink { version, .. }
            | UpdateState::AvailableDownload { version, .. }
            | UpdateState::ReadyToInstall { version, .. } => {
                self.dismissed_version = Some(version.clone());
                true
            }
            UpdateState::DownloadFailed { version, .. } => {
                if let Some(ver) = version {
                    self.dismissed_version = Some(ver.clone());
                } else {
                    self.dismissed_failed = true;
                }
                true
            }
            _ => false,
        }
    }

    /// Hide the sidebar footer card for the currently advertised version while keeping
    /// the update state accessible in Settings and the application menu.
    pub fn dismiss_card(&mut self, cx: &mut Context<Self>) {
        if !self.apply_dismiss_card() {
            return;
        }
        cx.emit(UpdaterEvent::StateChanged);
        cx.notify();
    }

    fn fallback_state_after_cancel(&self) -> UpdateState {
        if let Some(target) = &self.last_download_target {
            UpdateState::AvailableDownload {
                version: target.version.clone(),
                asset: target.asset.clone(),
                html_url: target.html_url.clone(),
                notes: target.notes.clone(),
            }
        } else {
            UpdateState::Idle
        }
    }

    fn apply_cancel_download(&mut self) {
        self.download_gen = self.download_gen.wrapping_add(1);
        if let Some(tok) = self.download_cancel.take() {
            tok.cancel();
        }
        self.state = self.fallback_state_after_cancel();
    }

    pub fn cancel_download(&mut self, cx: &mut Context<Self>) {
        self.apply_cancel_download();
        cx.emit(UpdaterEvent::StateChanged);
        cx.notify();
    }

    fn apply_check_result(
        &mut self,
        my_gen: u64,
        info: Option<ReleaseInfo>,
        current: &str,
        manual: bool,
        os: &str,
        arch: &str,
    ) -> Vec<UpdaterEvent> {
        if self.check_gen != my_gen {
            return Vec::new();
        }
        self.check_cancel = None;
        if matches!(self.state, UpdateState::Downloading { .. })
            || (!manual && matches!(self.state, UpdateState::ReadyToInstall { .. }))
        {
            return Vec::new();
        }
        let next = state_for_check_result(info, current, manual, os, arch);
        if let UpdateState::AvailableDownload {
            ref version,
            ref asset,
            ref html_url,
            ref notes,
        } = next
        {
            self.last_download_target = Some(DownloadTarget {
                version: version.clone(),
                asset: asset.clone(),
                html_url: html_url.clone(),
                notes: notes.clone(),
            });
        }
        self.state = next;
        vec![
            UpdaterEvent::CheckCompleted { manual },
            UpdaterEvent::StateChanged,
        ]
    }

    fn apply_check_disconnected(&mut self, my_gen: u64, manual: bool) -> Vec<UpdaterEvent> {
        if self.check_gen != my_gen {
            return Vec::new();
        }
        self.check_cancel = None;
        if matches!(self.state, UpdateState::Checking { .. }) {
            self.state = if manual {
                UpdateState::CheckFailed
            } else {
                UpdateState::Idle
            };
            vec![
                UpdaterEvent::CheckCompleted { manual },
                UpdaterEvent::StateChanged,
            ]
        } else {
            Vec::new()
        }
    }

    fn apply_download_progress(
        &mut self,
        my_gen: u64,
        version: String,
        pct: u32,
        normalized_url: String,
        notes: Option<String>,
    ) -> bool {
        if self.download_gen != my_gen {
            return false;
        }
        self.state = UpdateState::Downloading {
            version,
            pct,
            html_url: normalized_url,
            notes,
        };
        true
    }

    fn apply_download_finished(
        &mut self,
        my_gen: u64,
        version: String,
        path: PathBuf,
        normalized_url: String,
        notes: Option<String>,
    ) -> Vec<UpdaterEvent> {
        if self.download_gen != my_gen {
            return Vec::new();
        }
        self.download_cancel = None;
        self.dismissed_version = None;
        self.dismissed_failed = false;
        self.state = UpdateState::ReadyToInstall {
            version,
            path: path.clone(),
            html_url: normalized_url,
            notes,
        };
        vec![
            UpdaterEvent::DownloadCompleted(path),
            UpdaterEvent::StateChanged,
        ]
    }

    fn apply_download_cancelled(&mut self, my_gen: u64) -> Vec<UpdaterEvent> {
        if self.download_gen != my_gen {
            return Vec::new();
        }
        self.download_cancel = None;
        self.state = self.fallback_state_after_cancel();
        vec![UpdaterEvent::StateChanged]
    }

    fn apply_download_failed(
        &mut self,
        my_gen: u64,
        verify_error: bool,
        version: String,
        normalized_url: String,
    ) -> Vec<UpdaterEvent> {
        if self.download_gen != my_gen {
            return Vec::new();
        }
        self.download_cancel = None;
        self.dismissed_failed = false;
        self.state = UpdateState::DownloadFailed {
            verify_error,
            html_url: normalized_url,
            version: Some(version),
        };
        vec![UpdaterEvent::StateChanged]
    }

    fn apply_download_disconnected(
        &mut self,
        my_gen: u64,
        version: String,
        normalized_url: String,
    ) -> Vec<UpdaterEvent> {
        self.apply_download_failed(my_gen, false, version, normalized_url)
    }

    pub fn cancel_all(&mut self) {
        self.check_gen = self.check_gen.wrapping_add(1);
        self.download_gen = self.download_gen.wrapping_add(1);
        if let Some(tok) = self.check_cancel.take() {
            tok.cancel();
        }
        if let Some(tok) = self.download_cancel.take() {
            tok.cancel();
        }
    }

    /// Retry downloading the most recently selected release asset (e.g. after a failure).
    pub fn retry_download(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.last_download_target.clone() else {
            return false;
        };
        self.start_download(
            target.version,
            target.asset,
            target.html_url,
            target.notes,
            cx,
        );
        true
    }

    /// Check GitHub Releases for a version strictly newer than `current_version`.
    ///
    /// When `manual` is `false` (startup auto-check), active downloads and ready-to-install
    /// updates are never clobbered, and up-to-date/offline outcomes return quietly to `Idle`.
    pub fn check_for_updates(
        &mut self,
        current_version: &str,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.state, UpdateState::Downloading { .. }) {
            return;
        }
        if !manual && matches!(self.state, UpdateState::ReadyToInstall { .. }) {
            return;
        }

        if let Some(prev) = self.check_cancel.take() {
            prev.cancel();
        }
        self.check_gen = self.check_gen.wrapping_add(1);
        let my_gen = self.check_gen;
        let cancel = CancellationToken::new();
        self.check_cancel = Some(cancel.clone());

        if manual {
            self.dismissed_version = None;
            self.dismissed_failed = false;
        }
        self.state = UpdateState::Checking { manual };
        cx.emit(UpdaterEvent::StateChanged);
        cx.notify();

        let current = current_version.to_string();
        let (tx, mut rx) = mpsc::unbounded_channel::<Option<ReleaseInfo>>();
        self.tokio_rt.spawn(async move {
            let res = tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                info = fetch_release_info(None) => info,
            };
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            loop {
                match rx.try_recv() {
                    Ok(info) => {
                        let _ = this.update(cx, |ctrl, cx| {
                            let events = ctrl.apply_check_result(
                                my_gen,
                                info,
                                &current,
                                manual,
                                std::env::consts::OS,
                                std::env::consts::ARCH,
                            );
                            if !events.is_empty() {
                                for event in events {
                                    cx.emit(event);
                                }
                                cx.notify();
                            }
                        });
                        break;
                    }
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        let _ = this.update(cx, |ctrl, cx| {
                            let events = ctrl.apply_check_disconnected(my_gen, manual);
                            if !events.is_empty() {
                                for event in events {
                                    cx.emit(event);
                                }
                                cx.notify();
                            }
                        });
                        break;
                    }
                    Err(mpsc::error::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(80))
                            .await;
                    }
                }
            }
        })
        .detach();
    }

    /// Download and SHA-256 verify `asset`, streaming progress into [`UpdateState::Downloading`].
    pub fn start_download(
        &mut self,
        version: String,
        asset: Asset,
        html_url: String,
        notes: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev_check) = self.check_cancel.take() {
            prev_check.cancel();
        }
        self.check_gen = self.check_gen.wrapping_add(1);
        if let Some(prev) = self.download_cancel.take() {
            prev.cancel();
        }
        self.download_gen = self.download_gen.wrapping_add(1);
        let my_gen = self.download_gen;
        let cancel = CancellationToken::new();
        self.download_cancel = Some(cancel.clone());

        let normalized_url = normalize_releases_url(&html_url);
        self.dismissed_version = None;
        self.dismissed_failed = false;
        self.last_download_target = Some(DownloadTarget {
            version: version.clone(),
            asset: asset.clone(),
            html_url: normalized_url.clone(),
            notes: notes.clone(),
        });

        self.state = UpdateState::Downloading {
            version: version.clone(),
            pct: 0,
            html_url: normalized_url.clone(),
            notes: notes.clone(),
        };
        cx.emit(UpdaterEvent::StateChanged);
        cx.notify();

        let (tx, mut rx) = mpsc::unbounded_channel::<DownloadMsg>();
        let settings = self.settings.clone();

        self.tokio_rt.spawn(async move {
            let tx_prog = tx.clone();
            let res = download_asset(
                &asset,
                &settings,
                None,
                move |done, total| {
                    let _ = tx_prog.send(DownloadMsg::Progress(done, total));
                },
                cancel,
            )
            .await;

            match res {
                Ok(path) => {
                    let _ = tx.send(DownloadMsg::Finished(path));
                }
                Err(UpdateDownloadError::Cancelled) => {
                    let _ = tx.send(DownloadMsg::Cancelled);
                }
                Err(err) => {
                    let verify_error = matches!(
                        err,
                        UpdateDownloadError::MissingDigest
                            | UpdateDownloadError::SizeMismatch { .. }
                            | UpdateDownloadError::ChecksumMismatch
                    );
                    tracing::warn!(error = %err, "update download failed");
                    let _ = tx.send(DownloadMsg::Failed { verify_error });
                }
            }
        });

        cx.spawn(async move |this, cx| {
            loop {
                let mut done_loop = false;
                let mut disconnected = false;
                let mut latest_pct: Option<u32> = None;

                loop {
                    match rx.try_recv() {
                        Ok(DownloadMsg::Progress(done, total)) => {
                            let pct = done
                                .saturating_mul(100)
                                .checked_div(total)
                                .unwrap_or(0)
                                .min(100) as u32;
                            latest_pct = Some(pct);
                        }
                        Ok(DownloadMsg::Finished(path)) => {
                            let ver = version.clone();
                            let url = normalized_url.clone();
                            let notes_clone = notes.clone();
                            let _ = this.update(cx, |ctrl, cx| {
                                let events = ctrl.apply_download_finished(
                                    my_gen,
                                    ver,
                                    path,
                                    url,
                                    notes_clone,
                                );
                                if !events.is_empty() {
                                    for event in events {
                                        cx.emit(event);
                                    }
                                    cx.notify();
                                }
                            });
                            done_loop = true;
                            break;
                        }
                        Ok(DownloadMsg::Cancelled) => {
                            let _ = this.update(cx, |ctrl, cx| {
                                let events = ctrl.apply_download_cancelled(my_gen);
                                if !events.is_empty() {
                                    for event in events {
                                        cx.emit(event);
                                    }
                                    cx.notify();
                                }
                            });
                            done_loop = true;
                            break;
                        }
                        Ok(DownloadMsg::Failed { verify_error }) => {
                            let url = normalized_url.clone();
                            let ver = version.clone();
                            let _ = this.update(cx, |ctrl, cx| {
                                let events =
                                    ctrl.apply_download_failed(my_gen, verify_error, ver, url);
                                if !events.is_empty() {
                                    for event in events {
                                        cx.emit(event);
                                    }
                                    cx.notify();
                                }
                            });
                            done_loop = true;
                            break;
                        }
                        Err(mpsc::error::TryRecvError::Empty) => break,
                        Err(mpsc::error::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }

                if done_loop {
                    break;
                }
                if disconnected {
                    let url = normalized_url.clone();
                    let ver = version.clone();
                    let _ = this.update(cx, |ctrl, cx| {
                        let events = ctrl.apply_download_disconnected(my_gen, ver, url);
                        if !events.is_empty() {
                            for event in events {
                                cx.emit(event);
                            }
                            cx.notify();
                        }
                    });
                    break;
                }
                if let Some(pct) = latest_pct {
                    let ver = version.clone();
                    let url = normalized_url.clone();
                    let notes_clone = notes.clone();
                    let updated = this.update(cx, |ctrl, cx| {
                        if ctrl.apply_download_progress(my_gen, ver, pct, url, notes_clone) {
                            cx.notify();
                        }
                    });
                    if updated.is_err() {
                        break;
                    }
                }
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_asset(sha: Option<&str>) -> Asset {
        Asset {
            name: "Nexa-2.1.0-apple-silicon.dmg".into(),
            url: "https://github.com/haikbvn/hssk-tools/releases/download/v2.1.0/Nexa-2.1.0-apple-silicon.dmg".into(),
            size: 1024,
            sha256: sha.map(str::to_string),
        }
    }

    #[test]
    fn state_for_check_result_distinguishes_manual_and_silent_checks() {
        // Offline / network error
        assert_eq!(
            state_for_check_result(None, "2.0.0", false, "macos", "aarch64"),
            UpdateState::Idle
        );
        assert_eq!(
            state_for_check_result(None, "2.0.0", true, "macos", "aarch64"),
            UpdateState::CheckFailed
        );

        // Same version (up to date)
        let same = ReleaseInfo {
            tag: "v2.0.0".into(),
            html_url: "https://github.com/haikbvn/hssk-tools/releases/tag/v2.0.0".into(),
            assets: vec![],
            body: None,
            published_at: None,
        };
        assert_eq!(
            state_for_check_result(Some(same.clone()), "2.0.0", false, "macos", "aarch64"),
            UpdateState::Idle
        );
        assert_eq!(
            state_for_check_result(Some(same), "2.0.0", true, "macos", "aarch64"),
            UpdateState::UpToDate {
                version: "2.0.0".into(),
            }
        );

        // Newer release with verified asset -> AvailableDownload
        let newer_verified = ReleaseInfo {
            tag: "v2.1.0".into(),
            html_url: "https://github.com/haikbvn/hssk-tools/releases/tag/v2.1.0".into(),
            assets: vec![sample_asset(Some("deadbeef"))],
            body: Some("- New updater".into()),
            published_at: Some("2026-12-07T00:00:00Z".into()),
        };
        assert!(matches!(
            state_for_check_result(Some(newer_verified), "2.0.0", false, "macos", "aarch64"),
            UpdateState::AvailableDownload {
                ref version,
                ref notes,
                ..
            } if version == "v2.1.0" && notes.as_deref() == Some("- New updater")
        ));

        // Newer release without sha256 -> AvailableLink (fail-closed)
        let newer_unverified = ReleaseInfo {
            tag: "v2.1.0".into(),
            html_url: "".into(),
            assets: vec![sample_asset(None)],
            body: None,
            published_at: None,
        };
        assert_eq!(
            state_for_check_result(Some(newer_unverified), "2.0.0", false, "macos", "aarch64"),
            UpdateState::AvailableLink {
                version: "v2.1.0".into(),
                html_url: RELEASES_PAGE_URL.into(),
                notes: None,
            }
        );
    }

    #[test]
    fn sidebar_card_visibility_hides_quiet_and_dismissed_states() {
        assert!(!should_show_sidebar_card_for_state(
            &UpdateState::Idle,
            None,
            false
        ));
        assert!(!should_show_sidebar_card_for_state(
            &UpdateState::Checking { manual: true },
            None,
            false
        ));
        assert!(!should_show_sidebar_card_for_state(
            &UpdateState::UpToDate {
                version: "2.0.0".into()
            },
            None,
            false
        ));
        assert!(!should_show_sidebar_card_for_state(
            &UpdateState::CheckFailed,
            None,
            false
        ));

        let avail = UpdateState::AvailableLink {
            version: "v2.1.0".into(),
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(should_show_sidebar_card_for_state(&avail, None, false));
        assert!(!should_show_sidebar_card_for_state(
            &avail,
            Some("v2.1.0"),
            false
        ));
        assert!(should_show_sidebar_card_for_state(
            &avail,
            Some("v2.0.9"),
            false
        ));

        let dl = UpdateState::Downloading {
            version: "v2.1.0".into(),
            pct: 40,
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(should_show_sidebar_card_for_state(
            &dl,
            Some("v2.1.0"),
            false
        ));

        let ready = UpdateState::ReadyToInstall {
            version: "v2.1.0".into(),
            path: PathBuf::from("/tmp/Nexa.dmg"),
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(should_show_sidebar_card_for_state(&ready, None, false));
        assert!(!should_show_sidebar_card_for_state(
            &ready,
            Some("v2.1.0"),
            false
        ));
    }

    fn make_controller() -> UpdaterController {
        let dir = tempfile::tempdir().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        UpdaterController::new(settings, rt)
    }

    fn sample_release(tag: &str, sha: Option<&str>) -> ReleaseInfo {
        ReleaseInfo {
            tag: tag.into(),
            html_url: format!("https://github.com/haikbvn/hssk-tools/releases/tag/{tag}"),
            assets: vec![sample_asset(sha)],
            body: Some("- Bug fixes".into()),
            published_at: Some("2026-12-07T00:00:00Z".into()),
        }
    }

    #[test]
    fn check_gen_filtering_ignores_stale_results_and_disconnects_and_caches_target() {
        let mut ctrl = make_controller();
        ctrl.check_gen = 2;
        ctrl.check_cancel = Some(CancellationToken::new());
        ctrl.state = UpdateState::Checking { manual: true };

        // Stale check_gen result is ignored without clearing check_cancel or mutating state.
        let stale_ev = ctrl.apply_check_result(
            1,
            Some(sample_release("v2.1.0", Some("deadbeef"))),
            "2.0.0",
            true,
            "macos",
            "aarch64",
        );
        assert!(stale_ev.is_empty());
        assert!(ctrl.check_cancel.is_some());
        assert_eq!(ctrl.state(), &UpdateState::Checking { manual: true });
        assert!(!ctrl.can_retry_download());

        // Stale check_gen disconnect is also ignored.
        let stale_disc = ctrl.apply_check_disconnected(1, true);
        assert!(stale_disc.is_empty());
        assert!(ctrl.check_cancel.is_some());
        assert_eq!(ctrl.state(), &UpdateState::Checking { manual: true });

        // Matching check_gen updates state, caches last_download_target, and emits events.
        let ev = ctrl.apply_check_result(
            2,
            Some(sample_release("v2.1.0", Some("deadbeef"))),
            "2.0.0",
            true,
            "macos",
            "aarch64",
        );
        assert_eq!(ev.len(), 2);
        assert!(matches!(
            ev[0],
            UpdaterEvent::CheckCompleted { manual: true }
        ));
        assert!(matches!(ev[1], UpdaterEvent::StateChanged));
        assert!(ctrl.check_cancel.is_none());
        assert!(ctrl.can_retry_download());
        assert!(matches!(
            ctrl.state(),
            UpdateState::AvailableDownload { version, .. } if version == "v2.1.0"
        ));
    }

    #[test]
    fn download_gen_filtering_ignores_stale_transitions_and_applies_matching_ones() {
        let mut ctrl = make_controller();
        ctrl.download_gen = 5;
        ctrl.download_cancel = Some(CancellationToken::new());
        ctrl.last_download_target = Some(DownloadTarget {
            version: "v2.1.0".into(),
            asset: sample_asset(Some("deadbeef")),
            html_url: RELEASES_PAGE_URL.into(),
            notes: Some("- Notes".into()),
        });
        ctrl.state = UpdateState::Downloading {
            version: "v2.1.0".into(),
            pct: 10,
            html_url: RELEASES_PAGE_URL.into(),
            notes: Some("- Notes".into()),
        };

        // All stale download_gen transitions must be ignored.
        assert!(!ctrl.apply_download_progress(
            4,
            "v2.1.0".into(),
            50,
            RELEASES_PAGE_URL.into(),
            None
        ));
        assert!(
            ctrl.apply_download_finished(
                4,
                "v2.1.0".into(),
                PathBuf::from("/tmp/Nexa.dmg"),
                RELEASES_PAGE_URL.into(),
                None
            )
            .is_empty()
        );
        assert!(ctrl.apply_download_cancelled(4).is_empty());
        assert!(
            ctrl.apply_download_failed(4, true, "v2.1.0".into(), RELEASES_PAGE_URL.into())
                .is_empty()
        );
        assert!(
            ctrl.apply_download_disconnected(4, "v2.1.0".into(), RELEASES_PAGE_URL.into())
                .is_empty()
        );
        assert!(ctrl.download_cancel.is_some());
        assert!(matches!(
            ctrl.state(),
            UpdateState::Downloading { pct: 10, .. }
        ));

        // Matching progress updates pct.
        assert!(ctrl.apply_download_progress(
            5,
            "v2.1.0".into(),
            65,
            RELEASES_PAGE_URL.into(),
            Some("- Notes".into())
        ));
        assert!(matches!(
            ctrl.state(),
            UpdateState::Downloading { pct: 65, .. }
        ));

        // Matching finished transitions to ReadyToInstall and emits DownloadCompleted + StateChanged.
        let path = PathBuf::from("/tmp/Nexa-2.1.0.dmg");
        let fin_ev = ctrl.apply_download_finished(
            5,
            "v2.1.0".into(),
            path.clone(),
            RELEASES_PAGE_URL.into(),
            Some("- Notes".into()),
        );
        assert_eq!(fin_ev.len(), 2);
        assert!(matches!(&fin_ev[0], UpdaterEvent::DownloadCompleted(p) if p == &path));
        assert!(matches!(fin_ev[1], UpdaterEvent::StateChanged));
        assert!(ctrl.download_cancel.is_none());
        assert!(matches!(
            ctrl.state(),
            UpdateState::ReadyToInstall { version, path: p, .. } if version == "v2.1.0" && p == &path
        ));

        // Matching cancelled falls back to AvailableDownload when last_download_target exists.
        ctrl.download_gen = 6;
        ctrl.download_cancel = Some(CancellationToken::new());
        let cancel_ev = ctrl.apply_download_cancelled(6);
        assert_eq!(cancel_ev.len(), 1);
        assert!(matches!(cancel_ev[0], UpdaterEvent::StateChanged));
        assert!(ctrl.download_cancel.is_none());
        assert!(matches!(
            ctrl.state(),
            UpdateState::AvailableDownload { version, .. } if version == "v2.1.0"
        ));

        // Matching failed records verify_error=true.
        ctrl.download_gen = 7;
        ctrl.download_cancel = Some(CancellationToken::new());
        let fail_ev =
            ctrl.apply_download_failed(7, true, "v2.1.0".into(), RELEASES_PAGE_URL.into());
        assert_eq!(fail_ev.len(), 1);
        assert!(matches!(fail_ev[0], UpdaterEvent::StateChanged));
        assert_eq!(
            ctrl.state(),
            &UpdateState::DownloadFailed {
                verify_error: true,
                html_url: RELEASES_PAGE_URL.into(),
                version: Some("v2.1.0".into()),
            }
        );
    }

    #[test]
    fn disconnect_handlers_transition_download_and_check_cleanly() {
        let mut ctrl = make_controller();

        // Download disconnect -> DownloadFailed { verify_error: false, version: Some(...) }
        ctrl.download_gen = 3;
        ctrl.download_cancel = Some(CancellationToken::new());
        ctrl.dismissed_failed = true;
        let dl_ev = ctrl.apply_download_disconnected(
            3,
            "v2.2.0".into(),
            "https://github.com/haikbvn/hssk-tools/releases/tag/v2.2.0".into(),
        );
        assert_eq!(dl_ev.len(), 1);
        assert!(matches!(dl_ev[0], UpdaterEvent::StateChanged));
        assert!(ctrl.download_cancel.is_none());
        assert!(!ctrl.dismissed_failed);
        assert_eq!(
            ctrl.state(),
            &UpdateState::DownloadFailed {
                verify_error: false,
                html_url: "https://github.com/haikbvn/hssk-tools/releases/tag/v2.2.0".into(),
                version: Some("v2.2.0".into()),
            }
        );

        // Silent check disconnect transitions Checking -> Idle.
        ctrl.check_gen = 1;
        ctrl.check_cancel = Some(CancellationToken::new());
        ctrl.state = UpdateState::Checking { manual: false };
        let silent_ev = ctrl.apply_check_disconnected(1, false);
        assert_eq!(silent_ev.len(), 2);
        assert!(matches!(
            silent_ev[0],
            UpdaterEvent::CheckCompleted { manual: false }
        ));
        assert!(matches!(silent_ev[1], UpdaterEvent::StateChanged));
        assert!(ctrl.check_cancel.is_none());
        assert_eq!(ctrl.state(), &UpdateState::Idle);

        // Manual check disconnect transitions Checking -> CheckFailed.
        ctrl.check_gen = 2;
        ctrl.check_cancel = Some(CancellationToken::new());
        ctrl.state = UpdateState::Checking { manual: true };
        let manual_ev = ctrl.apply_check_disconnected(2, true);
        assert_eq!(manual_ev.len(), 2);
        assert!(matches!(
            manual_ev[0],
            UpdaterEvent::CheckCompleted { manual: true }
        ));
        assert!(matches!(manual_ev[1], UpdaterEvent::StateChanged));
        assert!(ctrl.check_cancel.is_none());
        assert_eq!(ctrl.state(), &UpdateState::CheckFailed);
    }

    #[test]
    fn check_result_does_not_clobber_active_download_or_silent_ready_to_install() {
        let mut ctrl = make_controller();
        ctrl.check_gen = 1;

        // Silent check must not clobber Downloading.
        ctrl.state = UpdateState::Downloading {
            version: "v2.1.0".into(),
            pct: 25,
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(
            ctrl.apply_check_result(
                1,
                Some(sample_release("v2.2.0", Some("abc"))),
                "2.0.0",
                false,
                "macos",
                "aarch64"
            )
            .is_empty()
        );
        assert!(matches!(
            ctrl.state(),
            UpdateState::Downloading { pct: 25, .. }
        ));

        // Manual check must also not clobber Downloading.
        assert!(
            ctrl.apply_check_result(
                1,
                Some(sample_release("v2.2.0", Some("abc"))),
                "2.0.0",
                true,
                "macos",
                "aarch64"
            )
            .is_empty()
        );
        assert!(matches!(
            ctrl.state(),
            UpdateState::Downloading { pct: 25, .. }
        ));

        // Silent check must not clobber ReadyToInstall.
        ctrl.state = UpdateState::ReadyToInstall {
            version: "v2.1.0".into(),
            path: PathBuf::from("/tmp/Nexa.dmg"),
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(
            ctrl.apply_check_result(
                1,
                Some(sample_release("v2.2.0", Some("abc"))),
                "2.0.0",
                false,
                "macos",
                "aarch64"
            )
            .is_empty()
        );
        assert!(matches!(
            ctrl.state(),
            UpdateState::ReadyToInstall { version, .. } if version == "v2.1.0"
        ));
    }

    #[test]
    fn dismiss_card_hides_cards_and_download_finished_restores_visibility() {
        let mut ctrl = make_controller();

        // Non-dismissible states return false.
        ctrl.state = UpdateState::Idle;
        assert!(!ctrl.apply_dismiss_card());
        ctrl.state = UpdateState::Checking { manual: true };
        assert!(!ctrl.apply_dismiss_card());
        ctrl.state = UpdateState::Downloading {
            version: "v2.1.0".into(),
            pct: 40,
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(!ctrl.apply_dismiss_card());

        // AvailableDownload dismissed -> sidebar card hidden.
        ctrl.state = UpdateState::AvailableDownload {
            version: "v2.1.0".into(),
            asset: sample_asset(Some("deadbeef")),
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(ctrl.should_show_sidebar_card());
        assert!(ctrl.apply_dismiss_card());
        assert!(!ctrl.should_show_sidebar_card());

        // Download finished clears dismissed_version so ReadyToInstall becomes visible again.
        ctrl.download_gen = 1;
        let fin_ev = ctrl.apply_download_finished(
            1,
            "v2.1.0".into(),
            PathBuf::from("/tmp/Nexa.dmg"),
            RELEASES_PAGE_URL.into(),
            None,
        );
        assert_eq!(fin_ev.len(), 2);
        assert!(ctrl.dismissed_version.is_none());
        assert!(ctrl.should_show_sidebar_card());

        // Dismissing ReadyToInstall hides it again.
        assert!(ctrl.apply_dismiss_card());
        assert!(!ctrl.should_show_sidebar_card());

        // Dismissing DownloadFailed with version: Some hides it.
        ctrl.dismissed_version = None;
        ctrl.dismissed_failed = false;
        ctrl.state = UpdateState::DownloadFailed {
            verify_error: false,
            html_url: RELEASES_PAGE_URL.into(),
            version: Some("v2.1.0".into()),
        };
        assert!(ctrl.should_show_sidebar_card());
        assert!(ctrl.apply_dismiss_card());
        assert!(!ctrl.should_show_sidebar_card());

        // Dismissing DownloadFailed with version: None sets dismissed_failed and hides it.
        ctrl.dismissed_version = None;
        ctrl.dismissed_failed = false;
        ctrl.state = UpdateState::DownloadFailed {
            verify_error: true,
            html_url: RELEASES_PAGE_URL.into(),
            version: None,
        };
        assert!(ctrl.should_show_sidebar_card());
        assert!(ctrl.apply_dismiss_card());
        assert!(ctrl.dismissed_failed);
        assert!(!ctrl.should_show_sidebar_card());
    }

    #[test]
    fn cancel_download_bumps_gen_cancels_token_and_falls_back() {
        let mut ctrl = make_controller();

        // With last_download_target cached -> falls back to AvailableDownload.
        let tok1 = CancellationToken::new();
        ctrl.download_gen = 10;
        ctrl.download_cancel = Some(tok1.clone());
        ctrl.last_download_target = Some(DownloadTarget {
            version: "v2.1.0".into(),
            asset: sample_asset(Some("deadbeef")),
            html_url: RELEASES_PAGE_URL.into(),
            notes: Some("- Notes".into()),
        });
        ctrl.state = UpdateState::Downloading {
            version: "v2.1.0".into(),
            pct: 80,
            html_url: RELEASES_PAGE_URL.into(),
            notes: Some("- Notes".into()),
        };

        ctrl.apply_cancel_download();
        assert_eq!(ctrl.download_gen, 11);
        assert!(tok1.is_cancelled());
        assert!(ctrl.download_cancel.is_none());
        assert!(matches!(
            ctrl.state(),
            UpdateState::AvailableDownload { version, .. } if version == "v2.1.0"
        ));

        // Without last_download_target -> falls back to Idle.
        let tok2 = CancellationToken::new();
        ctrl.download_cancel = Some(tok2.clone());
        ctrl.last_download_target = None;
        ctrl.state = UpdateState::Downloading {
            version: "v2.1.0".into(),
            pct: 15,
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };

        ctrl.apply_cancel_download();
        assert_eq!(ctrl.download_gen, 12);
        assert!(tok2.is_cancelled());
        assert!(ctrl.download_cancel.is_none());
        assert_eq!(ctrl.state(), &UpdateState::Idle);
    }
}
