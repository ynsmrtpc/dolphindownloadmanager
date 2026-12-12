//! Native Messaging Host manifest generation, OS path resolution, and install/uninstall logic.

use anyhow::{Context, Result};
use ddm_ipc::NATIVE_HOST_ID;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Default unpacked Chromium extension ID placeholder (override with `--chrome-id`).
pub const DEFAULT_CHROME_EXTENSION_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// Default Firefox add-on ID matching `extensions/browser-extension/manifests/firefox.json`.
pub const DEFAULT_FIREFOX_EXTENSION_ID: &str = "dolphin-download-manager@dolphin.dev";

/// Supported browsers for Native Messaging manifest installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowserKind {
    Chrome,
    Chromium,
    Brave,
    Edge,
    Firefox,
}

impl BrowserKind {
    /// Returns all supported browsers in canonical order.
    pub fn all() -> &'static [BrowserKind] {
        &[
            Self::Chrome,
            Self::Chromium,
            Self::Brave,
            Self::Edge,
            Self::Firefox,
        ]
    }

    /// Parses a browser name case-insensitively.
    pub fn from_str_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "chrome" | "google-chrome" => Some(Self::Chrome),
            "chromium" => Some(Self::Chromium),
            "brave" | "brave-browser" => Some(Self::Brave),
            "edge" | "microsoft-edge" | "msedge" => Some(Self::Edge),
            "firefox" | "mozilla" => Some(Self::Firefox),
            _ => None,
        }
    }

    /// Canonical lowercase identifier.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Chromium => "chromium",
            Self::Brave => "brave",
            Self::Edge => "edge",
            Self::Firefox => "firefox",
        }
    }

    /// Returns `true` for Gecko/Firefox manifests (uses `allowed_extensions`).
    pub fn is_firefox(&self) -> bool {
        matches!(self, Self::Firefox)
    }
}

/// Target operating system for manifest path generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOs {
    MacOs,
    Linux,
    Windows,
}

impl TargetOs {
    /// Returns the compile-time host OS.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Native Messaging host manifest JSON structure for Chromium and Firefox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NativeHostManifest {
    Chromium {
        name: String,
        description: String,
        path: String,
        #[serde(rename = "type")]
        host_type: String,
        allowed_origins: Vec<String>,
    },
    Firefox {
        name: String,
        description: String,
        path: String,
        #[serde(rename = "type")]
        host_type: String,
        allowed_extensions: Vec<String>,
    },
}

/// Builds a [`NativeHostManifest`] for `browser` pointing to `binary_path`.
pub fn build_manifest(
    browser: BrowserKind,
    binary_path: &Path,
    chrome_ids: &[String],
    firefox_ids: &[String],
) -> NativeHostManifest {
    let path = binary_path.to_string_lossy().into_owned();
    let description = "Dolphin Download Manager Native Messaging Host".to_string();
    let host_type = "stdio".to_string();

    if browser.is_firefox() {
        let allowed_extensions = if firefox_ids.is_empty() {
            vec![DEFAULT_FIREFOX_EXTENSION_ID.to_string()]
        } else {
            firefox_ids.to_vec()
        };
        NativeHostManifest::Firefox {
            name: NATIVE_HOST_ID.to_string(),
            description,
            path,
            host_type,
            allowed_extensions,
        }
    } else {
        let ids = if chrome_ids.is_empty() {
            vec![DEFAULT_CHROME_EXTENSION_ID.to_string()]
        } else {
            chrome_ids.to_vec()
        };
        let allowed_origins = ids
            .into_iter()
            .map(|id| {
                let trimmed = id.trim();
                if trimmed.starts_with("chrome-extension://") {
                    if trimmed.ends_with('/') {
                        trimmed.to_string()
                    } else {
                        format!("{trimmed}/")
                    }
                } else {
                    format!("chrome-extension://{trimmed}/")
                }
            })
            .collect();

        NativeHostManifest::Chromium {
            name: NATIVE_HOST_ID.to_string(),
            description,
            path,
            host_type,
            allowed_origins,
        }
    }
}

/// Computes the exact OS-specific Native Messaging manifest file path for `browser`.
pub fn manifest_path_for(
    os: TargetOs,
    browser: BrowserKind,
    home_dir: &Path,
    local_app_data: Option<&Path>,
) -> PathBuf {
    let filename = format!("{NATIVE_HOST_ID}.json");
    match os {
        TargetOs::MacOs => {
            let app_support = home_dir.join("Library").join("Application Support");
            let browser_dir = match browser {
                BrowserKind::Chrome => app_support.join("Google").join("Chrome"),
                BrowserKind::Chromium => app_support.join("Chromium"),
                BrowserKind::Brave => app_support.join("BraveSoftware").join("Brave-Browser"),
                BrowserKind::Edge => app_support.join("Microsoft Edge"),
                BrowserKind::Firefox => app_support.join("Mozilla"),
            };
            browser_dir.join("NativeMessagingHosts").join(filename)
        }
        TargetOs::Linux => match browser {
            BrowserKind::Chrome => home_dir
                .join(".config")
                .join("google-chrome")
                .join("NativeMessagingHosts")
                .join(filename),
            BrowserKind::Chromium => home_dir
                .join(".config")
                .join("chromium")
                .join("NativeMessagingHosts")
                .join(filename),
            BrowserKind::Brave => home_dir
                .join(".config")
                .join("BraveSoftware")
                .join("Brave-Browser")
                .join("NativeMessagingHosts")
                .join(filename),
            BrowserKind::Edge => home_dir
                .join(".config")
                .join("microsoft-edge")
                .join("NativeMessagingHosts")
                .join(filename),
            BrowserKind::Firefox => home_dir
                .join(".mozilla")
                .join("native-messaging-hosts")
                .join(filename),
        },
        TargetOs::Windows => {
            let base = local_app_data
                .map(Path::to_path_buf)
                .unwrap_or_else(|| home_dir.join("AppData").join("Local"));
            base.join("DolphinDownloadManager")
                .join("NativeMessagingHosts")
                .join(format!("{NATIVE_HOST_ID}.{}.json", browser.as_str()))
        }
    }
}

/// Returns the Windows `HKCU` registry key path for `browser`.
pub fn windows_registry_key(browser: BrowserKind) -> &'static str {
    match browser {
        BrowserKind::Chrome => {
            r"HKEY_CURRENT_USER\Software\Google\Chrome\NativeMessagingHosts\com.dolphin.downloadmanager"
        }
        BrowserKind::Chromium => {
            r"HKEY_CURRENT_USER\Software\Chromium\NativeMessagingHosts\com.dolphin.downloadmanager"
        }
        BrowserKind::Brave => {
            r"HKEY_CURRENT_USER\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.dolphin.downloadmanager"
        }
        BrowserKind::Edge => {
            r"HKEY_CURRENT_USER\Software\Microsoft\Edge\NativeMessagingHosts\com.dolphin.downloadmanager"
        }
        BrowserKind::Firefox => {
            r"HKEY_CURRENT_USER\Software\Mozilla\NativeMessagingHosts\com.dolphin.downloadmanager"
        }
    }
}

/// Generates a Windows `.reg` file payload registering each browser's manifest path.
pub fn windows_reg_file_content(entries: &[(BrowserKind, PathBuf)]) -> String {
    let mut out = String::from("Windows Registry Editor Version 5.00\r\n\r\n");
    for (browser, manifest_path) in entries {
        let key = windows_registry_key(*browser);
        let escaped_path = manifest_path.to_string_lossy().replace('\\', "\\\\");
        out.push_str(&format!("[{key}]\r\n@=\"{escaped_path}\"\r\n\r\n"));
    }
    out
}

/// Options for [`install_manifests`] and [`uninstall_manifests`].
#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub browsers: Vec<BrowserKind>,
    pub binary_path: PathBuf,
    pub chrome_ids: Vec<String>,
    pub firefox_ids: Vec<String>,
}

/// Result record for a single installed manifest.
#[derive(Debug, Clone)]
pub struct InstalledManifest {
    pub browser: BrowserKind,
    pub path: PathBuf,
}

/// Writes Native Messaging host manifests for all requested browsers (and updates Windows registry on Windows).
pub fn install_manifests(opts: &InstallOptions) -> Result<Vec<InstalledManifest>> {
    let home_dir = dirs::home_dir().context("could not resolve user home directory")?;
    let local_app_data = dirs::data_local_dir();
    let os = TargetOs::current();

    let browsers = if opts.browsers.is_empty() {
        BrowserKind::all().to_vec()
    } else {
        opts.browsers.clone()
    };

    let mut installed = Vec::with_capacity(browsers.len());
    let mut reg_entries = Vec::with_capacity(browsers.len());

    for browser in browsers {
        let path = manifest_path_for(os, browser, &home_dir, local_app_data.as_deref());
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("failed to create manifest directory {}", parent.display())
            })?;
        }
        let manifest = build_manifest(
            browser,
            &opts.binary_path,
            &opts.chrome_ids,
            &opts.firefox_ids,
        );
        let json = serde_json::to_string_pretty(&manifest)?;
        std::fs::write(&path, format!("{json}\n"))
            .with_context(|| format!("failed to write manifest {}", path.display()))?;

        reg_entries.push((browser, path.clone()));
        installed.push(InstalledManifest { browser, path });
    }

    if os == TargetOs::Windows {
        let reg_dir = local_app_data
            .unwrap_or_else(|| home_dir.join("AppData").join("Local"))
            .join("DolphinDownloadManager")
            .join("NativeMessagingHosts");
        std::fs::create_dir_all(&reg_dir)?;
        let reg_path = reg_dir.join("install-native-host.reg");
        std::fs::write(&reg_path, windows_reg_file_content(&reg_entries))?;
        apply_windows_registry(&reg_entries)?;
    }

    Ok(installed)
}

/// Removes Native Messaging host manifests (and Windows registry keys on Windows).
pub fn uninstall_manifests(browsers: &[BrowserKind]) -> Result<Vec<PathBuf>> {
    let home_dir = dirs::home_dir().context("could not resolve user home directory")?;
    let local_app_data = dirs::data_local_dir();
    let os = TargetOs::current();

    let targets = if browsers.is_empty() {
        BrowserKind::all().to_vec()
    } else {
        browsers.to_vec()
    };

    let mut removed = Vec::new();
    for browser in &targets {
        let path = manifest_path_for(os, *browser, &home_dir, local_app_data.as_deref());
        if path.exists() {
            std::fs::remove_file(&path)
                .with_context(|| format!("failed to remove manifest {}", path.display()))?;
            removed.push(path);
        }
    }

    if os == TargetOs::Windows {
        remove_windows_registry(&targets)?;
    }

    Ok(removed)
}

#[cfg(windows)]
fn apply_windows_registry(entries: &[(BrowserKind, PathBuf)]) -> Result<()> {
    for (browser, manifest_path) in entries {
        let key = windows_registry_key(*browser).replace("HKEY_CURRENT_USER", "HKCU");
        let status = std::process::Command::new("reg")
            .args([
                "add",
                &key,
                "/ve",
                "/t",
                "REG_SZ",
                "/d",
                &manifest_path.to_string_lossy(),
                "/f",
            ])
            .status()
            .context("failed to execute reg.exe")?;
        if !status.success() {
            anyhow::bail!("reg add failed for {key} with status {status}");
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn apply_windows_registry(_entries: &[(BrowserKind, PathBuf)]) -> Result<()> {
    Ok(())
}

#[cfg(windows)]
fn remove_windows_registry(browsers: &[BrowserKind]) -> Result<()> {
    for browser in browsers {
        let key = windows_registry_key(*browser).replace("HKEY_CURRENT_USER", "HKCU");
        let _ = std::process::Command::new("reg")
            .args(["delete", &key, "/f"])
            .status();
    }
    Ok(())
}

#[cfg(not(windows))]
fn remove_windows_registry(_browsers: &[BrowserKind]) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_chromium_and_firefox_manifests() {
        let bin = Path::new("/usr/local/bin/ddm-native-host");
        let chrome_manifest = build_manifest(
            BrowserKind::Chrome,
            bin,
            &["abcdefghijklmnopabcdefghijklmnop".to_string()],
            &[],
        );
        match chrome_manifest {
            NativeHostManifest::Chromium {
                name,
                path,
                host_type,
                allowed_origins,
                ..
            } => {
                assert_eq!(name, NATIVE_HOST_ID);
                assert_eq!(path, "/usr/local/bin/ddm-native-host");
                assert_eq!(host_type, "stdio");
                assert_eq!(
                    allowed_origins,
                    vec!["chrome-extension://abcdefghijklmnopabcdefghijklmnop/"]
                );
            }
            other => panic!("expected Chromium manifest, got {other:?}"),
        }

        let ff_manifest = build_manifest(BrowserKind::Firefox, bin, &[], &[]);
        match ff_manifest {
            NativeHostManifest::Firefox {
                name,
                allowed_extensions,
                ..
            } => {
                assert_eq!(name, NATIVE_HOST_ID);
                assert_eq!(allowed_extensions, vec![DEFAULT_FIREFOX_EXTENSION_ID]);
            }
            other => panic!("expected Firefox manifest, got {other:?}"),
        }
    }

    #[test]
    fn resolves_os_specific_manifest_paths() {
        let home = Path::new("/home/tester");

        assert_eq!(
            manifest_path_for(TargetOs::MacOs, BrowserKind::Chrome, home, None),
            PathBuf::from(
                "/home/tester/Library/Application Support/Google/Chrome/NativeMessagingHosts/com.dolphin.downloadmanager.json"
            )
        );
        assert_eq!(
            manifest_path_for(TargetOs::MacOs, BrowserKind::Firefox, home, None),
            PathBuf::from(
                "/home/tester/Library/Application Support/Mozilla/NativeMessagingHosts/com.dolphin.downloadmanager.json"
            )
        );
        assert_eq!(
            manifest_path_for(TargetOs::Linux, BrowserKind::Brave, home, None),
            PathBuf::from(
                "/home/tester/.config/BraveSoftware/Brave-Browser/NativeMessagingHosts/com.dolphin.downloadmanager.json"
            )
        );
        assert_eq!(
            manifest_path_for(TargetOs::Linux, BrowserKind::Firefox, home, None),
            PathBuf::from(
                "/home/tester/.mozilla/native-messaging-hosts/com.dolphin.downloadmanager.json"
            )
        );

        let local_app_data = Path::new(r"C:\Users\Tester\AppData\Local");
        let win_path = manifest_path_for(
            TargetOs::Windows,
            BrowserKind::Edge,
            home,
            Some(local_app_data),
        );
        assert!(win_path
            .to_string_lossy()
            .ends_with("com.dolphin.downloadmanager.edge.json"));

        let reg = windows_reg_file_content(&[(BrowserKind::Chrome, win_path)]);
        assert!(reg.contains("Windows Registry Editor Version 5.00"));
        assert!(reg.contains(
            r"[HKEY_CURRENT_USER\Software\Google\Chrome\NativeMessagingHosts\com.dolphin.downloadmanager]"
        ));
    }
}
