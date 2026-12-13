//! Windows Desktop Runtime prerequisite for the bundled work-screen helper.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command};

pub(crate) const DOWNLOAD_PAGE: &str = "https://dotnet.microsoft.com/download/dotnet/10.0/runtime";
const FEED: &str = "https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json";
const MAX_INSTALLER: usize = 150 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Setup {
    Ready,
    Driver,
    Missing,
    Downloading,
    Installing,
    DownloadFailed,
    Unverified,
    Cancelled,
    InstallFailed,
    Restart,
}

impl Setup {
    pub(crate) fn detect() -> Self {
        if installed() {
            Self::Ready
        } else {
            Self::Missing
        }
    }
    pub(crate) fn ready(self) -> bool {
        matches!(self, Self::Ready | Self::Driver)
    }
    pub(crate) fn busy(self) -> bool {
        matches!(self, Self::Driver | Self::Downloading | Self::Installing)
    }
}

fn version(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let mut v = [0; 3];
    for n in &mut v {
        let part = parts.next()?;
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        *n = part.parse().ok()?;
    }
    parts.next().is_none().then_some(v)
}

fn has_desktop(root: &Path) -> bool {
    let shared = root.join("shared");
    shared
        .join("Microsoft.WindowsDesktop.App")
        .read_dir()
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            let name = e.file_name();
            version(&name.to_string_lossy()).is_some_and(|v| v[0] >= 8)
                && e.path().join("System.Windows.Forms.dll").is_file()
                && shared
                    .join("Microsoft.NETCore.App")
                    .join(name)
                    .join("coreclr.dll")
                    .is_file()
        })
}

pub(crate) fn installed() -> bool {
    use winreg::{
        RegKey,
        enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY},
    };
    let registered = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            r"SOFTWARE\dotnet\Setup\InstalledVersions\x64",
            KEY_READ | KEY_WOW64_32KEY,
        )
        .and_then(|key| key.get_value::<String, _>("InstallLocation"))
        .ok()
        .map(PathBuf::from);
    let default = std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(|p| PathBuf::from(p).join("dotnet"));
    registered
        .into_iter()
        .chain(default)
        .any(|root| has_desktop(&root))
}

// Only the latest stable Desktop installer from the selected LTS channel.
fn package(feed: &Value) -> Option<(String, String)> {
    let latest = feed["latest-release"].as_str()?;
    let [10, 0, _] = version(latest)? else {
        return None;
    };
    let desktop = &feed["releases"]
        .as_array()?
        .iter()
        .find(|r| r["release-version"] == latest)?["windowsdesktop"];
    let url = format!(
        "https://builds.dotnet.microsoft.com/dotnet/WindowsDesktop/{latest}/windowsdesktop-runtime-{latest}-win-x64.exe"
    );
    let file = desktop["files"]
        .as_array()?
        .iter()
        .find(|f| f["rid"] == "win-x64" && f["url"] == url)?;
    let hash = file["hash"].as_str()?;
    (hash.len() == 128 && hash.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| (url, hash.to_owned()))
}

pub(crate) struct Installer {
    dir: tempfile::TempDir,
    hash: String,
}

async fn get(client: &reqwest::Client, url: &str) -> Result<reqwest::Response> {
    let response = client.get(url).send().await?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "HTTP {}",
        response.status()
    );
    Ok(response)
}

pub(crate) async fn download() -> Result<Installer> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(45))
        .timeout(Duration::from_secs(600))
        .build()?;
    let mut feed = get(&client, FEED).await?;
    let mut bytes = Vec::new();
    while let Some(chunk) = feed.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 8 * 1024 * 1024,
            "oversize release feed"
        );
        bytes.extend_from_slice(&chunk);
    }
    let (url, hash) =
        package(&serde_json::from_slice(&bytes)?).context("Desktop Runtime unavailable")?;
    let dir = tempfile::Builder::new().prefix("Lite-DotNet-").tempdir()?;
    let mut response = get(&client, &url).await?;
    let mut out = tokio::fs::File::create_new(dir.path().join("desktop.exe")).await?;
    let mut size = 0;
    while let Some(chunk) = response.chunk().await? {
        size += chunk.len();
        ensure!(size <= MAX_INSTALLER, "oversize installer");
        out.write_all(&chunk).await?;
    }
    out.flush().await?;
    Ok(Installer { dir, hash })
}

// Keep the file read-locked through verification and elevation. Only the signed
// installer requests elevation. Paths are data, never part of the script.
const VERIFY: &str = r#"
$ErrorActionPreference = 'Stop'
$env:PSModulePath = [IO.Path]::Combine($PSHOME,'Modules')
$file = $env:LITE_INSTALLER
$lock = [System.IO.File]::OpenRead($file)
try {
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA512).Hash -ne $env:LITE_SHA512) { exit 11 }
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '^CN=(\.NET|Microsoft Corporation), O=Microsoft Corporation(,|$)') { exit 11 }
    if ($env:LITE_VERIFY_ONLY -eq '1') { exit 0 }
    try {
        $proc = Start-Process -FilePath $file -ArgumentList '/install','/passive','/norestart' -Verb RunAs -Wait -PassThru
        exit $proc.ExitCode
    } catch {
        if ($_.Exception.GetBaseException().NativeErrorCode -eq 1223) { exit 1223 }
        exit 12
    }
} finally { $lock.Dispose() }
"#;

impl Installer {
    async fn run(&self, verify_only: bool) -> Result<i32> {
        let exe = PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot")?)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let result = Command::new(exe)
            .current_dir(self.dir.path())
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                VERIFY,
            ])
            .env("LITE_INSTALLER", self.dir.path().join("desktop.exe"))
            .env("LITE_SHA512", &self.hash)
            .env("LITE_VERIFY_ONLY", if verify_only { "1" } else { "0" })
            .creation_flags(0x0800_0000)
            .stdin(std::process::Stdio::null())
            .status()
            .await?;
        result.code().context("installer stopped")
    }

    pub(crate) async fn install(self) -> Setup {
        if installed() {
            return Setup::Ready;
        }
        let result = self.run(false).await;
        outcome(result.ok(), installed())
    }
}

fn outcome(code: Option<i32>, present: bool) -> Setup {
    match code {
        Some(11) => Setup::Unverified,
        Some(3010 | 1641) => Setup::Restart,
        _ if present => Setup::Ready,
        Some(1223 | 1602 | -2147023294 | -2147023673) => Setup::Cancelled,
        _ => Setup::InstallFailed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_complete_stable_desktop_runtime_qualifies() {
        let root = tempfile::tempdir().unwrap();
        let shared = root.path().join("shared");
        for v in ["6.0.35", "10.0.0-preview.1", "8.0.1"] {
            let desktop = shared.join("Microsoft.WindowsDesktop.App").join(v);
            let core = shared.join("Microsoft.NETCore.App").join(v);
            std::fs::create_dir_all(&desktop).unwrap();
            std::fs::create_dir_all(&core).unwrap();
            std::fs::write(core.join("coreclr.dll"), []).unwrap();
            assert!(!has_desktop(root.path()));
            std::fs::write(desktop.join("System.Windows.Forms.dll"), []).unwrap();
        }
        assert!(has_desktop(root.path()));
    }

    #[test]
    fn installer_must_match_microsoft_x64_release() {
        let url = "https://builds.dotnet.microsoft.com/dotnet/WindowsDesktop/10.0.5/windowsdesktop-runtime-10.0.5-win-x64.exe";
        let mut feed = json!({"latest-release":"10.0.5","releases":[{"release-version":"10.0.5",
            "windowsdesktop":{"files":[{"rid":"win-x64","url":url,"hash":"a".repeat(128)}]}}]});
        assert_eq!(package(&feed).unwrap().0, url);
        feed["releases"][0]["windowsdesktop"]["files"][0]["url"] =
            json!("https://example.org/setup.exe");
        assert!(package(&feed).is_none());
        assert_eq!(outcome(Some(0), false), Setup::InstallFailed);
        assert_eq!(outcome(Some(0), true), Setup::Ready);
        assert_eq!(outcome(Some(3010), false), Setup::Restart);
        assert_eq!(outcome(Some(1223), false), Setup::Cancelled);
    }

    #[tokio::test]
    #[ignore = "downloads the current Microsoft installer without running it"]
    async fn verify_live_installer_without_elevating() {
        let mut installer = download().await.unwrap();
        assert_eq!(installer.run(true).await.unwrap(), 0);
        installer.hash = "0".repeat(128);
        assert_eq!(installer.run(true).await.unwrap(), 11);
        use sha2::{Digest, Sha512};
        let altered = b"unsigned test fixture";
        std::fs::write(installer.dir.path().join("desktop.exe"), altered).unwrap();
        installer.hash = Sha512::digest(altered)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(installer.run(true).await.unwrap(), 11);
    }
}
