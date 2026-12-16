//! Updates from GitHub Releases.
//!
//! A few seconds after start (and once a day while running) the app asks
//! GitHub for the latest release. When it has a newer file for this
//! platform, a small "Update to X" button appears next to the gear. One click
//! downloads the file, checks its SHA-256 against the one GitHub publishes,
//! and installs it:
//!
//! - Linux: the AppImage replaces itself (`$APPIMAGE`), then restarts;
//! - Windows: after a restart `msiexec` installs the .msi and starts the app;
//! - macOS: `Parketer.app` is replaced from the .dmg, then restarts.
//!
//! A build that was not installed from a release file (`cargo run`, a distro
//! package) only offers the release page.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{
    AnyElement, App, AsyncApp, BorrowAppContext as _, Global, InteractiveElement as _, IntoElement,
    ParentElement as _,
};
use parketer_core::Lang;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::i18n::{self, T, t};
use crate::settings::SettingsState;

const LATEST_API: &str = "https://api.github.com/repos/orenvadi/parketer/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/orenvadi/parketer/releases/latest";

/// The first automatic check, after start; then one a day.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(5);
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the windows take the progress of a check or download.
const POLL_EVERY: Duration = Duration::from_millis(200);

// ----- versions and release files ------------------------------------------

/// `major.minor.patch`; pre-release suffixes are not used by Parketer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u64, u64, u64);

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.strip_prefix('v').unwrap_or(s);
        let mut parts = s.split('.').map(|p| p.parse::<u64>().ok());
        let v = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(v)
    }

    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("the crate version is x.y.z")
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The end of this platform's release file name:
/// `parketer-<version><suffix>`.
pub fn platform_suffix() -> Option<&'static str> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("-linux-x86_64.AppImage")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("-windows-x86_64.msi")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("-macos-arm64.dmg")
    } else {
        None
    }
}

/// A release file for this platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The version in the file name (what gets installed), not the tag.
    pub version: Version,
    pub file_name: String,
    pub url: String,
    pub size: u64,
    /// Lowercase hex, when GitHub gives it.
    pub sha256: Option<String>,
    pub page: String,
}

#[derive(Deserialize)]
struct ApiRelease {
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

/// This platform's file in a `releases/latest` answer, if there is one.
pub fn pick(json: &str, suffix: &str) -> Result<Option<Release>, String> {
    let release: ApiRelease =
        serde_json::from_str(json).map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    Ok(release.assets.into_iter().find_map(|asset| {
        let version = asset
            .name
            .strip_prefix("parketer-")?
            .strip_suffix(suffix)
            .and_then(Version::parse)?;
        let sha256 = asset
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .map(str::to_ascii_lowercase);
        Some(Release {
            version,
            file_name: asset.name,
            url: asset.browser_download_url,
            size: asset.size,
            sha256,
            page: release.html_url.clone(),
        })
    }))
}

// ----- how this copy is installed ------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Method {
    /// Linux: the AppImage that is running (`$APPIMAGE`) is replaced.
    AppImage(PathBuf),
    /// Windows: installed by the .msi into `%LOCALAPPDATA%\Programs\Parketer`.
    Msi { exe: PathBuf },
    /// macOS: `Parketer.app`, replaced from the .dmg.
    MacBundle(PathBuf),
    /// Anything else: only the release page.
    Manual,
}

pub fn method() -> Method {
    if platform_suffix().is_none() {
        return Method::Manual;
    }
    if cfg!(target_os = "linux") {
        if let Some(path) = std::env::var_os("APPIMAGE").map(PathBuf::from)
            && path.is_file()
        {
            return Method::AppImage(path);
        }
    } else if cfg!(target_os = "windows") {
        if let (Ok(exe), Some(local)) = (std::env::current_exe(), std::env::var_os("LOCALAPPDATA"))
        {
            let installed = PathBuf::from(local)
                .join("Programs")
                .join("Parketer")
                .join("parketer.exe");
            let same =
                exe.to_string_lossy().to_lowercase() == installed.to_string_lossy().to_lowercase();
            if same {
                return Method::Msi { exe };
            }
        }
    } else if cfg!(target_os = "macos") {
        // .../Parketer.app/Contents/MacOS/parketer
        if let Ok(exe) = std::env::current_exe()
            && let Some(bundle) = exe.ancestors().nth(3)
            && bundle.extension().is_some_and(|e| e == "app")
        {
            return Method::MacBundle(bundle.to_path_buf());
        }
    }
    Method::Manual
}

// ----- the state shown in the windows --------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Checking,
    /// After a check from the menu only; automatic checks stay silent.
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        done: u64,
    },
    /// Installed (Linux, macOS) or downloaded (Windows: `file` is the .msi);
    /// a restart finishes it.
    Ready {
        release: Release,
        file: PathBuf,
    },
    /// `installing`: the failure came from the "Update" button (shown next to
    /// the gear); otherwise from a check (shown in the menu only).
    Failed {
        installing: bool,
        page: String,
    },
}

impl Phase {
    fn busy(&self) -> bool {
        matches!(self, Phase::Checking | Phase::Downloading { .. })
    }
}

pub struct UpdateState {
    /// Written by the worker thread.
    shared: Arc<Mutex<Phase>>,
    /// What the windows show; copied from `shared` while a worker runs.
    pub phase: Phase,
    method: Method,
}

impl Global for UpdateState {}

impl UpdateState {
    pub fn init(cx: &mut App) {
        cx.set_global(UpdateState {
            shared: Arc::new(Mutex::new(Phase::Idle)),
            phase: Phase::Idle,
            method: method(),
        });
        // Debug builds (cargo run) only check from the menu.
        if cfg!(debug_assertions) {
            return;
        }
        cx.spawn(async move |cx: &mut AsyncApp| {
            cx.background_executor().timer(FIRST_CHECK_AFTER).await;
            loop {
                cx.update(|cx| {
                    if SettingsState::get(cx).check_updates {
                        check(false, cx);
                    }
                });
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        })
        .detach();
    }

    /// A fixed phase and no automatic check (tests).
    #[cfg(test)]
    pub fn init_with(phase: Phase, method: Method, cx: &mut App) {
        cx.set_global(UpdateState {
            shared: Arc::new(Mutex::new(phase.clone())),
            phase,
            method,
        });
    }

    pub fn phase(cx: &App) -> Phase {
        cx.try_global::<UpdateState>()
            .map(|s| s.phase.clone())
            .unwrap_or(Phase::Idle)
    }

    fn set(phase: Phase, cx: &mut App) {
        if let Some(state) = cx.try_global::<UpdateState>() {
            *state.shared.lock().unwrap() = phase.clone();
        }
        cx.update_global::<UpdateState, _>(|state, _| state.phase = phase);
        cx.refresh_windows();
    }
}

/// Starts a check, unless one is running or an update is on its way.
pub fn check(manual: bool, cx: &mut App) {
    let Some(state) = cx.try_global::<UpdateState>() else {
        return;
    };
    if state.phase.busy() || matches!(state.phase, Phase::Ready { .. }) {
        return;
    }
    UpdateState::set(Phase::Checking, cx);
    let shared = cx.global::<UpdateState>().shared.clone();
    std::thread::spawn(move || {
        let phase = match fetch_latest() {
            Ok(Some(release)) if release.version > Version::current() => Phase::Available(release),
            Ok(_) if manual => Phase::UpToDate,
            Ok(_) => Phase::Idle,
            Err(e) => {
                eprintln!("parketer: update check failed: {e}");
                if manual {
                    Phase::Failed {
                        installing: false,
                        page: RELEASES_PAGE.into(),
                    }
                } else {
                    Phase::Idle
                }
            }
        };
        *shared.lock().unwrap() = phase;
    });
    poll(cx);
}

/// The click on the update button: download and install, or restart once
/// it is ready, or open the release page.
pub fn act(cx: &mut App) {
    let Some(state) = cx.try_global::<UpdateState>() else {
        return;
    };
    let method = state.method.clone();
    match state.phase.clone() {
        Phase::Available(release) if method == Method::Manual => cx.open_url(&release.page),
        Phase::Available(release) => {
            UpdateState::set(
                Phase::Downloading {
                    release: release.clone(),
                    done: 0,
                },
                cx,
            );
            let shared = cx.global::<UpdateState>().shared.clone();
            std::thread::spawn(move || {
                let page = release.page.clone();
                let phase = match install(&release, &method, &shared) {
                    Ok(file) => Phase::Ready { release, file },
                    Err(e) => {
                        eprintln!("parketer: update failed: {e}");
                        Phase::Failed {
                            installing: true,
                            page,
                        }
                    }
                };
                *shared.lock().unwrap() = phase;
            });
            poll(cx);
        }
        Phase::Ready { file, .. } => restart(&method, &file, cx),
        Phase::Failed { page, .. } => cx.open_url(&page),
        Phase::Idle | Phase::UpToDate => check(true, cx),
        Phase::Checking | Phase::Downloading { .. } => {}
    }
}

/// The click on "Check for updates" in the settings menu.
pub fn menu_click(cx: &mut App) {
    match UpdateState::phase(cx) {
        Phase::Available(_) | Phase::Ready { .. } => act(cx),
        _ => check(true, cx),
    }
}

/// Copies the worker's progress into the global until it is done.
fn poll(cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(POLL_EVERY).await;
            let more = cx.update(|cx| {
                let Some(state) = cx.try_global::<UpdateState>() else {
                    return false;
                };
                let now = state.shared.lock().unwrap().clone();
                if now != state.phase {
                    let busy = now.busy();
                    cx.update_global::<UpdateState, _>(|state, _| state.phase = now);
                    cx.refresh_windows();
                    busy
                } else {
                    now.busy()
                }
            });
            if !more {
                break;
            }
        }
    })
    .detach();
}

// ----- network --------------------------------------------------------------

fn agent() -> ureq::Agent {
    // ring has no post-quantum key exchange (hence the deprecation), which is
    // fine for fetching public release files.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .user_agent(format!("parketer/{}", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .build()
        .into()
}

fn fetch_latest() -> Result<Option<Release>, String> {
    let Some(suffix) = platform_suffix() else {
        return Ok(None);
    };
    let mut answer = agent()
        .get(LATEST_API)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|e| e.to_string())?;
    let json = answer
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    pick(&json, suffix)
}

/// Downloads the release file to `target`, checking its size and SHA-256.
fn download(release: &Release, target: &Path, shared: &Mutex<Phase>) -> Result<(), String> {
    let mut answer = agent()
        .get(&release.url)
        .call()
        .map_err(|e| e.to_string())?;
    let mut body = answer.body_mut().as_reader();
    let mut file = fs::File::create(target).map_err(|e| format!("{}: {e}", target.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])
            .map_err(|e| format!("{}: {e}", target.display()))?;
        done += n as u64;
        if let Phase::Downloading { done: d, .. } = &mut *shared.lock().unwrap() {
            *d = done;
        }
    }
    file.sync_all().map_err(|e| e.to_string())?;
    if done != release.size {
        return Err(format!("got {done} bytes of {}", release.size));
    }
    if let Some(expected) = &release.sha256 {
        let got = hex(&hasher.finalize());
        if &got != expected {
            return Err(format!("SHA-256 mismatch: {got}, expected {expected}"));
        }
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads and installs; returns the file that `restart` needs.
fn install(release: &Release, method: &Method, shared: &Mutex<Phase>) -> Result<PathBuf, String> {
    match method {
        Method::AppImage(appimage) => {
            // Next to the AppImage, so that the rename below is atomic; the
            // running copy keeps its old file until it exits.
            let part = appimage.with_file_name(format!(".{}.part", release.file_name));
            let result = download(release, &part, shared).and_then(|()| {
                set_executable(&part)?;
                fs::rename(&part, appimage).map_err(|e| format!("{}: {e}", appimage.display()))
            });
            if result.is_err() {
                let _ = fs::remove_file(&part);
            }
            result.map(|()| appimage.clone())
        }
        Method::Msi { .. } => {
            let dir = std::env::temp_dir().join("parketer-update");
            fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let msi = dir.join(&release.file_name);
            download(release, &msi, shared)?;
            Ok(msi)
        }
        Method::MacBundle(bundle) => {
            let dir = std::env::temp_dir().join("parketer-update");
            fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let dmg = dir.join(&release.file_name);
            download(release, &dmg, shared)?;
            let result = replace_bundle(&dmg, bundle, &dir);
            let _ = fs::remove_file(&dmg);
            result.map(|()| bundle.clone())
        }
        Method::Manual => Err("not installed from a release file".into()),
    }
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn set_executable(_: &Path) -> Result<(), String> {
    Ok(())
}

/// Runs a command; its stderr becomes the error.
fn run(cmd: &mut std::process::Command) -> Result<(), String> {
    let out = cmd.output().map_err(|e| format!("{cmd:?}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{cmd:?}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Mounts the .dmg, copies its `Parketer.app` next to `bundle` and swaps the
/// two; the old bundle is kept until the new one is in place.
fn replace_bundle(dmg: &Path, bundle: &Path, work: &Path) -> Result<(), String> {
    use std::process::Command;

    let mount = work.join("mnt");
    let _ = fs::create_dir_all(&mount);
    run(Command::new("hdiutil")
        .args([
            "attach",
            "-nobrowse",
            "-readonly",
            "-noautoopen",
            "-mountpoint",
        ])
        .arg(&mount)
        .arg(dmg))?;
    let new = bundle.with_extension("app.new");
    let old = bundle.with_extension("app.old");
    let result = (|| {
        let _ = fs::remove_dir_all(&new);
        let _ = fs::remove_dir_all(&old);
        run(Command::new("ditto")
            .arg(mount.join("Parketer.app"))
            .arg(&new))?;
        fs::rename(bundle, &old).map_err(|e| format!("{}: {e}", bundle.display()))?;
        if let Err(e) = fs::rename(&new, bundle) {
            let _ = fs::rename(&old, bundle);
            return Err(format!("{}: {e}", bundle.display()));
        }
        let _ = fs::remove_dir_all(&old);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&new);
    }
    let _ = run(Command::new("hdiutil")
        .args(["detach", "-quiet", "-force"])
        .arg(&mount));
    result
}

/// Starts the new version and quits this one.
fn restart(method: &Method, file: &Path, cx: &mut App) {
    match method {
        Method::AppImage(appimage) => {
            cx.set_restart_path(appimage.clone());
            cx.restart();
        }
        Method::MacBundle(_) => cx.restart(),
        Method::Msi { exe } => match run_msi(file, exe) {
            Ok(()) => cx.quit(),
            Err(e) => {
                eprintln!("parketer: cannot start the installer: {e}");
                UpdateState::set(
                    Phase::Failed {
                        installing: true,
                        page: RELEASES_PAGE.into(),
                    },
                    cx,
                );
            }
        },
        Method::Manual => {}
    }
}

/// Waits for this process to exit, installs the .msi with a progress bar
/// only, and starts the app again. Paths go through the environment, so
/// that no quoting can break them.
#[cfg(windows)]
fn run_msi(msi: &Path, exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = "Wait-Process -Id $env:PARKETER_PID -ErrorAction SilentlyContinue; \
         $p = Start-Process msiexec -Wait -PassThru -ArgumentList \
         ('/i \"' + $env:PARKETER_MSI + '\" /passive /norestart'); \
         Remove-Item -LiteralPath $env:PARKETER_MSI -ErrorAction SilentlyContinue; \
         Start-Process -FilePath $env:PARKETER_EXE";
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            script,
        ])
        .env("PARKETER_PID", std::process::id().to_string())
        .env("PARKETER_MSI", msi)
        .env("PARKETER_EXE", exe)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn run_msi(_: &Path, _: &Path) -> Result<(), String> {
    Err("msiexec is Windows only".into())
}

// ----- texts and the button -------------------------------------------------

/// The hint on the right of "Check for updates" in the settings menu.
pub fn menu_hint(phase: &Phase, lang: Lang) -> String {
    match phase {
        Phase::Idle => String::new(),
        Phase::Checking => t(T::UpdChecking).into(),
        Phase::UpToDate => t(T::UpdLatest).into(),
        Phase::Available(r) | Phase::Downloading { release: r, .. } => match lang {
            Lang::Ru => format!("есть {}", r.version),
            Lang::En => format!("{} available", r.version),
        },
        Phase::Ready { .. } => t(T::UpdReadyShort).into(),
        Phase::Failed { .. } => t(T::UpdCheckFailed).into(),
    }
}

/// The button next to the gear while there is something to do about an
/// update; nothing otherwise.
pub fn button(id: &'static str, cx: &App) -> Option<AnyElement> {
    let state = cx.try_global::<UpdateState>()?;
    let lang = i18n::lang();
    let manual = state.method == Method::Manual;
    let on_click = |_: &gpui_kit::ClickEvent, _: &mut gpui_kit::Window, cx: &mut App| act(cx);
    let button = match &state.phase {
        Phase::Available(r) => Button::new(id)
            .outline()
            .icon(IconName::CircleArrowUp)
            .label(match lang {
                Lang::Ru => format!("Обновить до {}", r.version),
                Lang::En => format!("Update to {}", r.version),
            })
            .tooltip(if manual {
                t(T::UpdOpenPageTip)
            } else {
                t(T::UpdInstallTip)
            }),
        Phase::Downloading { release, done } => {
            let p = (*done * 100).checked_div(release.size).unwrap_or(0) as u32;
            Button::new(id).outline().loading(true).label(format!(
                "{} {}",
                t(T::UpdDownloading),
                i18n::percent(p.min(100), lang)
            ))
        }
        Phase::Ready { .. } => Button::new(id).primary().label(t(T::UpdRestart)).tooltip(
            if matches!(state.method, Method::Msi { .. }) {
                t(T::UpdRestartMsiTip)
            } else {
                t(T::UpdRestartTip)
            },
        ),
        Phase::Failed {
            installing: true, ..
        } => Button::new(id)
            .outline()
            .icon(IconName::TriangleAlert)
            .label(t(T::UpdFailed))
            .tooltip(t(T::UpdFailedTip)),
        _ => return None,
    };
    Some(
        gpui_kit::div()
            .debug_selector(move || id.into())
            .child(button.on_click(on_click))
            .into_any_element(),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn versions() {
        assert_eq!(Version::parse("1.3.0"), Some(Version(1, 3, 0)));
        assert_eq!(Version::parse("v10.0.2"), Some(Version(10, 0, 2)));
        assert_eq!(Version::parse("1.3"), None);
        assert_eq!(Version::parse("1.3.0.1"), None);
        assert_eq!(Version::parse("1.3.0-beta"), None);
        assert!(Version(1, 10, 0) > Version(1, 9, 9));
        assert_eq!(Version(1, 4, 0).to_string(), "1.4.0");
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    pub(crate) fn release() -> Release {
        pick(ANSWER, "-linux-x86_64.AppImage").unwrap().unwrap()
    }

    const ANSWER: &str = r#"{
        "tag_name": "v1.4.0",
        "html_url": "https://github.com/orenvadi/parketer/releases/tag/v1.4.0",
        "draft": false,
        "prerelease": false,
        "assets": [
            {"name": "parketer-1.4.0-linux-x86_64.AppImage", "size": 19954168,
             "browser_download_url": "https://example.com/a.AppImage",
             "digest": "sha256:B01A6D"},
            {"name": "parketer-1.4.0-macos-arm64.dmg", "size": 14804967,
             "browser_download_url": "https://example.com/a.dmg"},
            {"name": "parketer-1.4.0-windows-x86_64.msi", "size": 12578816,
             "browser_download_url": "https://example.com/a.msi", "digest": null}
        ]
    }"#;

    #[test]
    fn picks_this_platforms_file() {
        let r = pick(ANSWER, "-linux-x86_64.AppImage").unwrap().unwrap();
        assert_eq!(r.version, Version(1, 4, 0));
        assert_eq!(r.file_name, "parketer-1.4.0-linux-x86_64.AppImage");
        assert_eq!(r.url, "https://example.com/a.AppImage");
        assert_eq!(r.size, 19954168);
        assert_eq!(r.sha256.as_deref(), Some("b01a6d"));
        assert_eq!(
            r.page,
            "https://github.com/orenvadi/parketer/releases/tag/v1.4.0"
        );

        let r = pick(ANSWER, "-macos-arm64.dmg").unwrap().unwrap();
        assert_eq!(r.sha256, None);
        let r = pick(ANSWER, "-windows-x86_64.msi").unwrap().unwrap();
        assert_eq!(r.url, "https://example.com/a.msi");
        assert_eq!(pick(ANSWER, "-linux-aarch64.AppImage").unwrap(), None);
    }

    #[test]
    fn the_version_comes_from_the_file_name() {
        // v1.3.1 was published with 1.3.0 files: nothing newer to install.
        let json = ANSWER.replace("1.4.0-linux", "1.3.0-linux");
        let r = pick(&json, "-linux-x86_64.AppImage").unwrap().unwrap();
        assert_eq!(r.version, Version(1, 3, 0));
    }

    #[test]
    fn skips_drafts_and_broken_answers() {
        let json = ANSWER.replace(r#""prerelease": false"#, r#""prerelease": true"#);
        assert_eq!(pick(&json, "-linux-x86_64.AppImage").unwrap(), None);
        assert!(pick("{ not json", "-linux-x86_64.AppImage").is_err());
        assert!(pick(r#"{"message": "Not Found"}"#, "-linux-x86_64.AppImage").is_err());
    }

    #[test]
    fn hex_digest() {
        assert_eq!(
            hex(&Sha256::digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn hints() {
        let r = pick(ANSWER, "-linux-x86_64.AppImage").unwrap().unwrap();
        assert_eq!(
            menu_hint(&Phase::Available(r.clone()), Lang::Ru),
            "есть 1.4.0"
        );
        assert_eq!(menu_hint(&Phase::Available(r), Lang::En), "1.4.0 available");
        assert_eq!(menu_hint(&Phase::Idle, Lang::Ru), "");
    }
}
