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

/// Visual state of the in-app release update banner.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(dead_code)]
pub enum UpdateBannerState {
    #[default]
    Hidden,
    AvailableLink {
        version: String,
        html_url: String,
    },
    AvailableDownload {
        version: String,
        asset: Asset,
        html_url: String,
    },
    Downloading {
        version: String,
        pct: u32,
    },
    Downloaded {
        version: String,
        path: PathBuf,
    },
    Failed {
        verify_error: bool,
        html_url: String,
    },
}

/// Events emitted by [`UpdaterController`].
#[derive(Debug, Clone)]
pub enum UpdaterEvent {
    StateChanged,
    DownloadCompleted(PathBuf),
}

enum DownloadMsg {
    Progress(u64, u64),
    Finished(PathBuf),
    Cancelled,
    Failed { verify_error: bool },
}

/// GPUI controller coordinating silent release checks and verified SHA-256 downloads.
pub struct UpdaterController {
    settings: AppSettings,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    state: UpdateBannerState,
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
            state: UpdateBannerState::Hidden,
            check_cancel: None,
            download_cancel: None,
        }
    }

    pub fn state(&self) -> &UpdateBannerState {
        &self.state
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.state = UpdateBannerState::Hidden;
        cx.emit(UpdaterEvent::StateChanged);
        cx.notify();
    }

    pub fn cancel_download(&mut self, cx: &mut Context<Self>) {
        if let Some(tok) = self.download_cancel.take() {
            tok.cancel();
        }
        self.state = UpdateBannerState::Hidden;
        cx.emit(UpdaterEvent::StateChanged);
        cx.notify();
    }

    pub fn cancel_all(&mut self) {
        if let Some(tok) = self.check_cancel.take() {
            tok.cancel();
        }
        if let Some(tok) = self.download_cancel.take() {
            tok.cancel();
        }
    }

    /// Quietly check GitHub Releases for a version strictly newer than `current_version`.
    pub fn check_for_updates(&mut self, current_version: &str, cx: &mut Context<Self>) {
        if let Some(prev) = self.check_cancel.take() {
            prev.cancel();
        }
        let cancel = CancellationToken::new();
        self.check_cancel = Some(cancel.clone());

        let current = current_version.to_string();
        let (tx, mut rx) = mpsc::unbounded_channel::<Option<ReleaseInfo>>();
        self.tokio_rt.spawn(async move {
            let res = tokio::select! {
                biased;
                _ = cancel.cancelled() => None,
                info = fetch_release_info(None) => info,
            };
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            loop {
                match rx.try_recv() {
                    Ok(Some(info)) => {
                        let _ = this.update(cx, |ctrl, cx| {
                            ctrl.check_cancel = None;
                            if is_newer(&info.tag, &current) {
                                let asset = select_asset(
                                    &info.assets,
                                    std::env::consts::OS,
                                    std::env::consts::ARCH,
                                )
                                .filter(|a| a.sha256.is_some())
                                .cloned();
                                ctrl.state = match asset {
                                    Some(asset) => UpdateBannerState::AvailableDownload {
                                        version: info.tag,
                                        asset,
                                        html_url: info.html_url,
                                    },
                                    None => UpdateBannerState::AvailableLink {
                                        version: info.tag,
                                        html_url: info.html_url,
                                    },
                                };
                                cx.emit(UpdaterEvent::StateChanged);
                                cx.notify();
                            }
                        });
                        break;
                    }
                    Ok(None) | Err(mpsc::error::TryRecvError::Disconnected) => {
                        let _ = this.update(cx, |ctrl, _| {
                            ctrl.check_cancel = None;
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

    /// Download and SHA-256 verify `asset`, streaming progress into [`UpdateBannerState::Downloading`].
    pub fn start_download(
        &mut self,
        version: String,
        asset: Asset,
        html_url: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = self.download_cancel.take() {
            prev.cancel();
        }
        let cancel = CancellationToken::new();
        self.download_cancel = Some(cancel.clone());
        self.state = UpdateBannerState::Downloading {
            version: version.clone(),
            pct: 0,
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
                let mut latest_pct: Option<u32> = None;
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        DownloadMsg::Progress(done, total) => {
                            let pct = done
                                .saturating_mul(100)
                                .checked_div(total)
                                .unwrap_or(0)
                                .min(100) as u32;
                            latest_pct = Some(pct);
                        }
                        DownloadMsg::Finished(path) => {
                            let ver = version.clone();
                            let _ = this.update(cx, |ctrl, cx| {
                                ctrl.download_cancel = None;
                                ctrl.state = UpdateBannerState::Downloaded {
                                    version: ver,
                                    path: path.clone(),
                                };
                                cx.emit(UpdaterEvent::DownloadCompleted(path));
                                cx.emit(UpdaterEvent::StateChanged);
                                cx.notify();
                            });
                            done_loop = true;
                            break;
                        }
                        DownloadMsg::Cancelled => {
                            let _ = this.update(cx, |ctrl, cx| {
                                ctrl.download_cancel = None;
                                ctrl.state = UpdateBannerState::Hidden;
                                cx.emit(UpdaterEvent::StateChanged);
                                cx.notify();
                            });
                            done_loop = true;
                            break;
                        }
                        DownloadMsg::Failed { verify_error } => {
                            let url = if html_url.is_empty() {
                                RELEASES_PAGE_URL.to_string()
                            } else {
                                html_url.clone()
                            };
                            let _ = this.update(cx, |ctrl, cx| {
                                ctrl.download_cancel = None;
                                ctrl.state = UpdateBannerState::Failed {
                                    verify_error,
                                    html_url: url,
                                };
                                cx.emit(UpdaterEvent::StateChanged);
                                cx.notify();
                            });
                            done_loop = true;
                            break;
                        }
                    }
                }
                if done_loop {
                    break;
                }
                if let Some(pct) = latest_pct {
                    let ver = version.clone();
                    let _ = this.update(cx, |ctrl, cx| {
                        ctrl.state = UpdateBannerState::Downloading { version: ver, pct };
                        cx.notify();
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
        })
        .detach();
    }
}
