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

    /// Hide the sidebar footer card for the currently advertised version while keeping
    /// the update state accessible in Settings and the application menu.
    pub fn dismiss_card(&mut self, cx: &mut Context<Self>) {
        match &self.state {
            UpdateState::AvailableLink { version, .. }
            | UpdateState::AvailableDownload { version, .. }
            | UpdateState::ReadyToInstall { version, .. } => {
                self.dismissed_version = Some(version.clone());
            }
            UpdateState::DownloadFailed { version, .. } => {
                if let Some(ver) = version {
                    self.dismissed_version = Some(ver.clone());
                } else {
                    self.dismissed_failed = true;
                }
            }
            _ => return,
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

    pub fn cancel_download(&mut self, cx: &mut Context<Self>) {
        self.download_gen = self.download_gen.wrapping_add(1);
        if let Some(tok) = self.download_cancel.take() {
            tok.cancel();
        }
        self.state = self.fallback_state_after_cancel();
        cx.emit(UpdaterEvent::StateChanged);
        cx.notify();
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
                            if ctrl.check_gen != my_gen {
                                return;
                            }
                            ctrl.check_cancel = None;
                            if matches!(ctrl.state, UpdateState::Downloading { .. })
                                || (!manual
                                    && matches!(ctrl.state, UpdateState::ReadyToInstall { .. }))
                            {
                                return;
                            }
                            let next = state_for_check_result(
                                info,
                                &current,
                                manual,
                                std::env::consts::OS,
                                std::env::consts::ARCH,
                            );
                            if let UpdateState::AvailableDownload {
                                ref version,
                                ref asset,
                                ref html_url,
                                ref notes,
                            } = next
                            {
                                ctrl.last_download_target = Some(DownloadTarget {
                                    version: version.clone(),
                                    asset: asset.clone(),
                                    html_url: html_url.clone(),
                                    notes: notes.clone(),
                                });
                            }
                            ctrl.state = next;
                            cx.emit(UpdaterEvent::CheckCompleted { manual });
                            cx.emit(UpdaterEvent::StateChanged);
                            cx.notify();
                        });
                        break;
                    }
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        let _ = this.update(cx, |ctrl, cx| {
                            if ctrl.check_gen != my_gen {
                                return;
                            }
                            ctrl.check_cancel = None;
                            if matches!(ctrl.state, UpdateState::Checking { .. }) {
                                ctrl.state = if manual {
                                    UpdateState::CheckFailed
                                } else {
                                    UpdateState::Idle
                                };
                                cx.emit(UpdaterEvent::CheckCompleted { manual });
                                cx.emit(UpdaterEvent::StateChanged);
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
                                if ctrl.download_gen != my_gen {
                                    return;
                                }
                                ctrl.download_cancel = None;
                                ctrl.dismissed_version = None;
                                ctrl.dismissed_failed = false;
                                ctrl.state = UpdateState::ReadyToInstall {
                                    version: ver,
                                    path: path.clone(),
                                    html_url: url,
                                    notes: notes_clone,
                                };
                                cx.emit(UpdaterEvent::DownloadCompleted(path));
                                cx.emit(UpdaterEvent::StateChanged);
                                cx.notify();
                            });
                            done_loop = true;
                            break;
                        }
                        Ok(DownloadMsg::Cancelled) => {
                            let _ = this.update(cx, |ctrl, cx| {
                                if ctrl.download_gen != my_gen {
                                    return;
                                }
                                ctrl.download_cancel = None;
                                ctrl.state = ctrl.fallback_state_after_cancel();
                                cx.emit(UpdaterEvent::StateChanged);
                                cx.notify();
                            });
                            done_loop = true;
                            break;
                        }
                        Ok(DownloadMsg::Failed { verify_error }) => {
                            let url = normalized_url.clone();
                            let ver = version.clone();
                            let _ = this.update(cx, |ctrl, cx| {
                                if ctrl.download_gen != my_gen {
                                    return;
                                }
                                ctrl.download_cancel = None;
                                ctrl.dismissed_failed = false;
                                ctrl.state = UpdateState::DownloadFailed {
                                    verify_error,
                                    html_url: url,
                                    version: Some(ver),
                                };
                                cx.emit(UpdaterEvent::StateChanged);
                                cx.notify();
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
                        if ctrl.download_gen != my_gen {
                            return;
                        }
                        ctrl.download_cancel = None;
                        ctrl.dismissed_failed = false;
                        ctrl.state = UpdateState::DownloadFailed {
                            verify_error: false,
                            html_url: url,
                            version: Some(ver),
                        };
                        cx.emit(UpdaterEvent::StateChanged);
                        cx.notify();
                    });
                    break;
                }
                if let Some(pct) = latest_pct {
                    let ver = version.clone();
                    let url = normalized_url.clone();
                    let notes_clone = notes.clone();
                    let updated = this.update(cx, |ctrl, cx| {
                        if ctrl.download_gen != my_gen {
                            return;
                        }
                        ctrl.state = UpdateState::Downloading {
                            version: ver,
                            pct,
                            html_url: url,
                            notes: notes_clone,
                        };
                        cx.notify();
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
}
