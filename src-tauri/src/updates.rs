//! The dashboard can request an update, but it cannot supply a download URL,
//! disable verification or silently accept a different release at install time.
use super::{blocking, main_only, RuntimeState};
use serde::Serialize;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

#[derive(Default)]
pub(super) struct UpdateGate(AtomicBool);
struct Operation<'a>(&'a AtomicBool);
impl UpdateGate {
    fn begin(&self) -> Result<Operation<'_>, String> {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "updates.busy")?;
        Ok(Operation(&self.0))
    }
}
impl Drop for Operation<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateCheckResult {
    available: bool,
    version: String,
    current_version: String,
    notes: String,
    published_at: String,
}

#[derive(Default)]
struct Progress {
    downloaded: u64,
    last: Option<Option<u8>>,
}
impl Progress {
    fn push(&mut self, chunk: usize, total: Option<u64>) -> Option<Option<u8>> {
        self.downloaded = self.downloaded.saturating_add(chunk as u64);
        let percent = total
            .filter(|n| *n > 0)
            .map(|n| ((self.downloaded as u128 * 100 / n as u128).min(100)) as u8);
        if self.last == Some(percent) {
            return None;
        }
        self.last = Some(percent);
        Some(percent)
    }
}

fn report(app: &AppHandle, version: &str, stage: &str, percent: Option<u8>) {
    let _ = app.emit_to(
        "main",
        "update-download-progress",
        serde_json::json!({"stage":stage,"version":version,"percent":percent}),
    );
}

fn failure(error: Error) -> String {
    match error {
        Error::Minisign(_) | Error::SignatureUtf8(_) | Error::Base64(_) => {
            "updates.invalidSignature"
        }
        Error::Reqwest(_) | Error::Network(_) => "updates.network",
        _ => "updates.failed",
    }
    .into()
}

fn trusted_release(url: &str, version: &str, signature: &str) -> bool {
    let Some(asset) = url.strip_prefix(&format!(
        "https://github.com/qingmiao-tech/vitality-keeper/releases/download/v{version}/"
    )) else {
        return false;
    };
    !signature.trim().is_empty()
        && !asset.is_empty()
        && !asset.contains(['/', '?', '#'])
        && (asset.ends_with(".exe") || asset.ends_with(".msi") || asset.ends_with(".app.tar.gz"))
}

async fn available(app: &AppHandle) -> Result<Option<Update>, String> {
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(failure)?;
    let next = tokio::time::timeout(Duration::from_secs(15), updater.check())
        .await
        .map_err(|_| "updates.network")?
        .map_err(failure)?;
    if let Some(update) = &next {
        if !trusted_release(
            update.download_url.as_str(),
            &update.version,
            &update.signature,
        ) {
            return Err("updates.invalidRelease".into());
        }
    }
    Ok(next)
}

#[tauri::command]
pub(super) async fn check_for_updates(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<UpdateCheckResult, String> {
    main_only(&window)?;
    let gate = app.state::<UpdateGate>();
    let _operation = gate.begin()?;
    let current_version = app.package_info().version.to_string();
    Ok(match available(&app).await? {
        Some(update) => UpdateCheckResult {
            available: true,
            version: update.version,
            current_version,
            notes: update.body.unwrap_or_default(),
            published_at: update.date.map(|date| date.to_string()).unwrap_or_default(),
        },
        None => UpdateCheckResult {
            available: false,
            version: current_version.clone(),
            current_version,
            notes: String::new(),
            published_at: String::new(),
        },
    })
}

#[tauri::command]
pub(super) async fn install_update(
    app: AppHandle,
    window: WebviewWindow,
    expected_version: String,
) -> Result<serde_json::Value, String> {
    main_only(&window)?;
    let gate = app.state::<UpdateGate>();
    let _operation = gate.begin()?;
    let mut update = available(&app)
        .await?
        .filter(|u| u.version == expected_version)
        .ok_or("updates.changed")?;
    update.timeout = Some(Duration::from_secs(300));
    let mut progress = Progress::default();
    let bytes = update
        .download(
            |len, total| {
                if let Some(value) = progress.push(len, total) {
                    report(&app, &expected_version, "downloading", value);
                }
            },
            || report(&app, &expected_version, "verifying", Some(100)),
        )
        .await
        .map_err(failure)?;
    // download() verifies the Tauri signature *after* the final progress callback.
    if app.state::<RuntimeState>().flow.lock().unwrap().active() {
        return Err("updates.inBreak".into());
    }
    report(&app, &expected_version, "installing", Some(100));
    blocking(move || update.install(bytes).map_err(failure)).await?;
    Ok(serde_json::json!({"version":expected_version}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_and_installs_are_exclusive_and_recover_after_an_error() {
        let gate = UpdateGate::default();
        let check = gate.begin().unwrap();
        assert!(gate.begin().is_err());
        drop(check);
        assert!(gate.begin().is_ok());
    }
    #[test]
    fn progress_emits_only_for_distinct_percentages_or_indeterminate_status() {
        let mut p = Progress::default();
        assert_eq!(p.push(1, None), Some(None));
        assert_eq!(p.push(1, Some(0)), None);
        assert_eq!(
            (0..10_000)
                .filter(|_| p.push(1, Some(10_000)).is_some())
                .count(),
            101
        );
        assert_eq!(p.push(usize::MAX, Some(100)), None);
    }
    #[test]
    fn rejects_unexpected_versions_hosts_and_missing_signatures() {
        let release="https://github.com/qingmiao-tech/vitality-keeper/releases/download/v0.2.6/Vitality.app.tar.gz";
        assert!(trusted_release(release, "0.2.6", "signature"));
        assert!(!trusted_release(release, "0.2.5", "signature"));
        assert!(!trusted_release(
            &release.replace("github.com", "example.org"),
            "0.2.6",
            "signature"
        ));
        assert!(!trusted_release(release, "0.2.6", ""));
    }
}
