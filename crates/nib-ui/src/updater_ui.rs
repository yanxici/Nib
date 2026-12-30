use nib_app_core::{PreparedUpdate, ReleaseInfo, UpdateError};
use nib_ui_kit::i18n::{Key, Locale, fill, t};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking {
        silent: bool,
    },
    NoRelease,
    UpToDate {
        latest: String,
    },
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        percent: u8,
    },
    ReadyToInstall(PreparedUpdate),
    Error {
        error: UpdateError,
        retry_release: Option<ReleaseInfo>,
    },
}

impl UpdateState {
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Checking { .. } | Self::Downloading { .. })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateSettingsPresentation {
    pub status: String,
    pub action_label: String,
    pub action_primary: bool,
    pub busy: bool,
    pub is_error: bool,
}

pub fn update_error_text(lang: Locale, err: &UpdateError) -> String {
    match err {
        UpdateError::RateLimited => t(lang, Key::UpdateErrRateLimited).to_owned(),
        UpdateError::HttpStatus { status } => fill(
            t(lang, Key::UpdateErrHttpStatus),
            &[("status", &status.to_string())],
        ),
        UpdateError::UntrustedUrl => t(lang, Key::UpdateErrUntrustedUrl).to_owned(),
        UpdateError::InvalidPayload => t(lang, Key::UpdateErrInvalidPayload).to_owned(),
        UpdateError::AssetMissing { version, portable } => fill(
            t(
                lang,
                if *portable {
                    Key::UpdateErrAssetMissingPortable
                } else {
                    Key::UpdateErrAssetMissingInstaller
                },
            ),
            &[("version", version)],
        ),
        UpdateError::DownloadTooLarge => t(lang, Key::UpdateErrDownloadTooLarge).to_owned(),
        UpdateError::ChecksumDownloadFailed { status } => fill(
            t(lang, Key::UpdateErrChecksumDownload),
            &[("status", &status.to_string())],
        ),
        UpdateError::ChecksumMissingEntry { asset } => {
            fill(t(lang, Key::UpdateErrChecksumMissing), &[("asset", asset)])
        }
        UpdateError::ChecksumMismatch => t(lang, Key::UpdateErrChecksumMismatch).to_owned(),
        UpdateError::Network(detail) => fill(t(lang, Key::UpdateErrNetwork), &[("detail", detail)]),
        UpdateError::Io(detail) => fill(t(lang, Key::UpdateErrIo), &[("detail", detail)]),
        UpdateError::UnsupportedPlatform => t(lang, Key::UpdateErrUnsupportedPlatform).to_owned(),
    }
}

pub fn update_badge_text(lang: Locale, state: &UpdateState) -> Option<String> {
    match state {
        UpdateState::Available(release) => Some(fill(
            t(lang, Key::UpdateBadgeAvailable),
            &[("version", &release.version)],
        )),
        UpdateState::Downloading { percent, .. } => Some(fill(
            t(lang, Key::UpdateBadgeDownloading),
            &[("percent", &percent.to_string())],
        )),
        UpdateState::ReadyToInstall(prepared) => Some(fill(
            t(lang, Key::UpdateBadgeReady),
            &[("version", &prepared.version)],
        )),
        _ => None,
    }
}

pub fn update_settings_presentation(
    lang: Locale,
    state: &UpdateState,
) -> UpdateSettingsPresentation {
    match state {
        UpdateState::Idle => UpdateSettingsPresentation {
            status: t(lang, Key::UpdateStatusIdle).to_owned(),
            action_label: t(lang, Key::UpdateActionCheck).to_owned(),
            action_primary: false,
            busy: false,
            is_error: false,
        },
        UpdateState::Checking { .. } => UpdateSettingsPresentation {
            status: t(lang, Key::UpdateStatusChecking).to_owned(),
            action_label: t(lang, Key::UpdateActionChecking).to_owned(),
            action_primary: false,
            busy: true,
            is_error: false,
        },
        UpdateState::NoRelease => UpdateSettingsPresentation {
            status: t(lang, Key::UpdateStatusNoRelease).to_owned(),
            action_label: t(lang, Key::UpdateActionRecheck).to_owned(),
            action_primary: false,
            busy: false,
            is_error: false,
        },
        UpdateState::UpToDate { latest } => UpdateSettingsPresentation {
            status: fill(t(lang, Key::UpdateStatusUpToDate), &[("version", latest)]),
            action_label: t(lang, Key::UpdateActionCheck).to_owned(),
            action_primary: false,
            busy: false,
            is_error: false,
        },
        UpdateState::Available(release) => UpdateSettingsPresentation {
            status: fill(
                t(lang, Key::UpdateStatusAvailable),
                &[("version", &release.version)],
            ),
            action_label: t(lang, Key::UpdateActionDownload).to_owned(),
            action_primary: true,
            busy: false,
            is_error: false,
        },
        UpdateState::Downloading { release, percent } => UpdateSettingsPresentation {
            status: fill(
                t(lang, Key::UpdateStatusDownloading),
                &[
                    ("version", &release.version),
                    ("percent", &percent.to_string()),
                ],
            ),
            action_label: fill(
                t(lang, Key::UpdateActionDownloading),
                &[("percent", &percent.to_string())],
            ),
            action_primary: false,
            busy: true,
            is_error: false,
        },
        UpdateState::ReadyToInstall(prepared) => UpdateSettingsPresentation {
            status: fill(
                t(lang, Key::UpdateStatusReady),
                &[("version", &prepared.version)],
            ),
            action_label: t(lang, Key::UpdateActionInstall).to_owned(),
            action_primary: true,
            busy: false,
            is_error: false,
        },
        UpdateState::Error { error, .. } => UpdateSettingsPresentation {
            status: update_error_text(lang, error),
            action_label: t(lang, Key::UpdateActionRetry).to_owned(),
            action_primary: false,
            busy: false,
            is_error: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_release() -> ReleaseInfo {
        ReleaseInfo {
            tag: "v0.2.4".into(),
            version: "0.2.4".into(),
            html_url: "https://github.com/yanxici/Nib/releases/tag/v0.2.4".into(),
            assets: Vec::new(),
            synthesized_from_redirect: true,
        }
    }

    fn sample_prepared() -> PreparedUpdate {
        PreparedUpdate {
            version: "0.2.4".into(),
            asset_path: PathBuf::from(r"C:\Temp\Nib-Setup-0.2.4.exe"),
            portable: false,
            sha256_verified: true,
        }
    }

    #[test]
    fn badge_only_appears_for_actionable_or_active_download_states() {
        for lang in [Locale::ZhCn, Locale::EnUs] {
            assert_eq!(update_badge_text(lang, &UpdateState::Idle), None);
            assert_eq!(
                update_badge_text(lang, &UpdateState::Checking { silent: false }),
                None
            );
            assert_eq!(update_badge_text(lang, &UpdateState::NoRelease), None);
            assert_eq!(
                update_badge_text(
                    lang,
                    &UpdateState::UpToDate {
                        latest: "0.2.3".into()
                    }
                ),
                None
            );
            assert_eq!(
                update_badge_text(
                    lang,
                    &UpdateState::Error {
                        error: UpdateError::RateLimited,
                        retry_release: None,
                    }
                ),
                None
            );

            let avail = update_badge_text(lang, &UpdateState::Available(sample_release()))
                .expect("available badge");
            assert!(avail.contains("0.2.4"));
            assert!(!avail.contains('{'));

            let dl = update_badge_text(
                lang,
                &UpdateState::Downloading {
                    release: sample_release(),
                    percent: 42,
                },
            )
            .expect("downloading badge");
            assert!(dl.contains("42%"));
            assert!(!dl.contains('{'));

            let ready = update_badge_text(lang, &UpdateState::ReadyToInstall(sample_prepared()))
                .expect("ready badge");
            assert!(ready.contains("0.2.4"));
            assert!(!ready.contains('{'));
        }
    }

    #[test]
    fn settings_presentation_localizes_every_state_and_error_without_unfilled_placeholders() {
        let states = [
            UpdateState::Idle,
            UpdateState::Checking { silent: false },
            UpdateState::NoRelease,
            UpdateState::UpToDate {
                latest: "0.2.3".into(),
            },
            UpdateState::Available(sample_release()),
            UpdateState::Downloading {
                release: sample_release(),
                percent: 65,
            },
            UpdateState::ReadyToInstall(sample_prepared()),
        ];

        for lang in [Locale::ZhCn, Locale::EnUs] {
            for state in &states {
                let p = update_settings_presentation(lang, state);
                assert!(!p.status.is_empty());
                assert!(!p.action_label.is_empty());
                assert!(!p.status.contains('{'));
                assert!(!p.action_label.contains('{'));
                assert!(!p.is_error);
                assert_eq!(p.busy, state.is_busy());
            }
            assert!(
                update_settings_presentation(lang, &UpdateState::Available(sample_release()))
                    .action_primary
            );
            assert!(
                update_settings_presentation(lang, &UpdateState::ReadyToInstall(sample_prepared()))
                    .action_primary
            );
        }

        let errors = [
            UpdateError::RateLimited,
            UpdateError::HttpStatus { status: 503 },
            UpdateError::UntrustedUrl,
            UpdateError::InvalidPayload,
            UpdateError::AssetMissing {
                version: "0.2.4".into(),
                portable: true,
            },
            UpdateError::AssetMissing {
                version: "0.2.4".into(),
                portable: false,
            },
            UpdateError::DownloadTooLarge,
            UpdateError::ChecksumDownloadFailed { status: 500 },
            UpdateError::ChecksumMissingEntry {
                asset: "Nib-Setup-0.2.4.exe".into(),
            },
            UpdateError::ChecksumMismatch,
            UpdateError::Network("timeout".into()),
            UpdateError::Io("access denied".into()),
            UpdateError::UnsupportedPlatform,
        ];

        for err in &errors {
            let zh = update_error_text(Locale::ZhCn, err);
            let en = update_error_text(Locale::EnUs, err);
            assert!(!zh.is_empty() && !en.is_empty());
            assert!(!zh.contains('{') && !en.contains('{'));
            assert_ne!(zh, en, "error copy should be localized for {err:?}");
            let pres = update_settings_presentation(
                Locale::EnUs,
                &UpdateState::Error {
                    error: err.clone(),
                    retry_release: None,
                },
            );
            assert!(pres.is_error);
            assert!(!pres.busy);
            assert_eq!(pres.status, en);
        }
    }
}
