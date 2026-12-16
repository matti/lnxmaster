//! Fedora multimedia codec backend using `rpm` (read-only checks) and `dnf` (install/swap).
//!
//! Fedora omits patent-encumbered video/audio codecs (H.264, H.265/HEVC, hardware VA-API
//! decode) from its default repositories. This backend enables RPM Fusion Free/Nonfree,
//! swaps `ffmpeg-free` to full `ffmpeg`, installs GStreamer codec plugins, and swaps the
//! matching Intel or AMD VA-API driver for full hardware decoding.
//!
//! Non-Fedora systems, immutable rpm-ostree systems, and non-matching GPU vendors are
//! reported as skipped rather than failing.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::FEDORA_CODECS_SCHEMA;
use crate::value::Value;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_OS_RELEASE: &str = "/etc/os-release";
const DEFAULT_OSTREE_MARKER: &str = "/run/ostree-booted";
const DEFAULT_PCI_DEVICES: &str = "/sys/bus/pci/devices";
const DEFAULT_YUM_REPOS_DIR: &str = "/etc/yum.repos.d";

const NM_FIX_KEY: &str = "networkmanager-secrets-fix";
const NM_FIX_REPO_FILENAME: &str = "lnxmaster-networkmanager.repo";
const NM_FIX_RELEASE_MARKER: &str = ".lnxmaster";
const NM_FIX_SUPPORTED_VERSIONS: &[&str] = &["45"];
const NM_FIX_REPO_CONTENT: &str = "\
[lnxmaster-networkmanager]
name=lnxmaster patched NetworkManager (Fedora $releasever - $basearch)
baseurl=https://matti.github.io/NetworkManager/fedora/$releasever/$basearch/
enabled=1
gpgcheck=0
";

const GSTREAMER_PACKAGES: &[&str] = &[
    "gstreamer1-plugins-bad-freeworld",
    "gstreamer1-plugins-ugly",
    "gstreamer1-plugin-libav",
];

const RPMFUSION_PACKAGES: &[&str] = &["rpmfusion-free-release", "rpmfusion-nonfree-release"];
const GAMESCOPE_STEAM_PACKAGES: &[&str] = &["gamescope", "steam"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OsRelease {
    pub id: Option<String>,
    pub version_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuVendors {
    pub intel: bool,
    pub amd: bool,
}

#[derive(Debug)]
pub struct FedoraCodecs {
    os_release_path: PathBuf,
    ostree_marker_path: PathBuf,
    pci_devices_dir: PathBuf,
    yum_repos_dir: PathBuf,
    gstreamer_cache_dir: Option<PathBuf>,
    rpm_bin: PathBuf,
    dnf_bin: PathBuf,
    allow_sudo: bool,
}

impl Default for FedoraCodecs {
    fn default() -> Self {
        Self::new()
    }
}

impl FedoraCodecs {
    pub fn new() -> Self {
        Self {
            os_release_path: PathBuf::from(DEFAULT_OS_RELEASE),
            ostree_marker_path: PathBuf::from(DEFAULT_OSTREE_MARKER),
            pci_devices_dir: PathBuf::from(DEFAULT_PCI_DEVICES),
            yum_repos_dir: PathBuf::from(DEFAULT_YUM_REPOS_DIR),
            gstreamer_cache_dir: default_gstreamer_cache_dir(),
            rpm_bin: PathBuf::from("rpm"),
            dnf_bin: PathBuf::from("dnf"),
            allow_sudo: true,
        }
    }

    /// Creates an isolated backend pointing to synthetic paths and mock binaries, never
    /// touching the host OS or invoking `sudo`.
    pub fn with_test_env(
        os_release_path: impl Into<PathBuf>,
        ostree_marker_path: impl Into<PathBuf>,
        pci_devices_dir: impl Into<PathBuf>,
        rpm_bin: impl Into<PathBuf>,
        dnf_bin: impl Into<PathBuf>,
    ) -> Self {
        let os_release_path = os_release_path.into();
        let yum_repos_dir = os_release_path
            .parent()
            .unwrap_or_else(|| Path::new("/tmp"))
            .join("yum.repos.d");
        Self {
            os_release_path,
            ostree_marker_path: ostree_marker_path.into(),
            pci_devices_dir: pci_devices_dir.into(),
            yum_repos_dir,
            gstreamer_cache_dir: None,
            rpm_bin: rpm_bin.into(),
            dnf_bin: dnf_bin.into(),
            allow_sudo: false,
        }
    }

    /// Override `/etc/yum.repos.d` for isolated tests.
    pub fn with_yum_repos_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.yum_repos_dir = dir.into();
        self
    }

    /// Override the GStreamer registry cache directory invalidated after codec updates (for tests).
    pub fn with_gstreamer_cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.gstreamer_cache_dir = Some(dir.into());
        self
    }

    fn clear_gstreamer_cache(&self) {
        if let Some(dir) = &self.gstreamer_cache_dir {
            let _ = fs::remove_dir_all(dir);
        }
    }

    fn read_os_release(&self) -> Option<OsRelease> {
        let content = fs::read_to_string(&self.os_release_path).ok()?;
        Some(parse_os_release(&content))
    }

    fn rpm_installed(&self, packages: &[&str]) -> Result<bool> {
        let output = Command::new(&self.rpm_bin)
            .arg("-q")
            .args(packages)
            .output()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("rpm command not found".into())
                } else {
                    Error(format!("failed to run rpm: {err}"))
                }
            })?;
        Ok(output.status.success())
    }

    fn rpm_release(&self, pkg: &str) -> Result<Option<String>> {
        let output = Command::new(&self.rpm_bin)
            .args(["-q", "--qf", "%{RELEASE}", pkg])
            .output()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("rpm command not found".into())
                } else {
                    Error(format!("failed to run rpm: {err}"))
                }
            })?;
        if !output.status.success() {
            return Ok(None);
        }
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ))
    }

    fn write_repo_file(&self, path: &Path, content: &str) -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| Error(format!("repo path {} has no parent", path.display())))?;
        if self.allow_sudo && !is_running_as_root() {
            // Inherit stdio so sudo can prompt interactively if needed.
            let status = Command::new("sudo")
                .args([
                    "--",
                    "sh",
                    "-c",
                    "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\"",
                    "_",
                ])
                .arg(parent)
                .arg(path)
                .arg(content)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| {
                    if err.kind() == ErrorKind::NotFound {
                        Error("sudo command not found (run as root to write repo file)".into())
                    } else {
                        Error(format!("failed to run sudo: {err}"))
                    }
                })?;
            if status.success() {
                Ok(())
            } else {
                Err(Error(format!("sudo exited with {status}")))
            }
        } else {
            fs::create_dir_all(parent).map_err(|err| {
                Error(format!(
                    "failed to create repo dir {}: {err}",
                    parent.display()
                ))
            })?;
            fs::write(path, content).map_err(|err| {
                Error(format!(
                    "failed to write repo file {}: {err}",
                    path.display()
                ))
            })
        }
    }

    fn run_dnf(&self, args: &[&str]) -> Result<()> {
        let use_sudo = self.allow_sudo && !is_running_as_root();
        let status = if use_sudo {
            Command::new("sudo")
                .arg("--")
                .arg(&self.dnf_bin)
                .args(args)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| {
                    if err.kind() == ErrorKind::NotFound {
                        Error("sudo command not found (run as root to install codecs)".into())
                    } else {
                        Error(format!("failed to run sudo: {err}"))
                    }
                })?
        } else {
            Command::new(&self.dnf_bin)
                .args(args)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| {
                    if err.kind() == ErrorKind::NotFound {
                        Error("dnf command not found".into())
                    } else {
                        Error(format!("failed to run dnf: {err}"))
                    }
                })?
        };

        if status.success() {
            Ok(())
        } else if use_sudo {
            Err(Error(format!("sudo dnf exited with {status}")))
        } else {
            Err(Error(format!("dnf exited with {status}")))
        }
    }

    fn swap_or_install(&self, old_pkg: &str, new_pkg: &str) -> Result<()> {
        if self.rpm_installed(&[old_pkg])? {
            self.run_dnf(&["swap", "-y", old_pkg, new_pkg, "--allowerasing"])
        } else {
            self.run_dnf(&["install", "-y", new_pkg, "--allowerasing"])
        }
    }
}

impl Prefs for FedoraCodecs {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != FEDORA_CODECS_SCHEMA {
            return None;
        }
        let os = self.read_os_release();
        if os.as_ref().and_then(|o| o.id.as_deref()) != Some("fedora") {
            return Some("not Fedora".into());
        }
        if self.ostree_marker_path.exists() {
            return Some("immutable Fedora (rpm-ostree) not supported".into());
        }
        if !command_exists(&self.dnf_bin) {
            return Some("dnf not found".into());
        }
        match key {
            "vaapi-intel" => {
                if !detect_gpu_vendors_in(&self.pci_devices_dir).intel {
                    Some("no Intel GPU detected".into())
                } else {
                    None
                }
            }
            "vaapi-amd" => {
                if !detect_gpu_vendors_in(&self.pci_devices_dir).amd {
                    Some("no AMD GPU detected".into())
                } else {
                    None
                }
            }
            NM_FIX_KEY => {
                if std::env::consts::ARCH != "x86_64" {
                    Some("patched NetworkManager repo only supports x86_64".into())
                } else if !os
                    .as_ref()
                    .and_then(|o| o.version_id.as_deref())
                    .is_some_and(|v| NM_FIX_SUPPORTED_VERSIONS.contains(&v))
                {
                    Some("patched NetworkManager repo only targets Fedora 45".into())
                } else if !self.rpm_installed(&["NetworkManager"]).unwrap_or(false) {
                    Some("NetworkManager not installed".into())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != FEDORA_CODECS_SCHEMA {
            return Err(Error(format!("unsupported fedora-codecs schema: {schema}")));
        }
        let installed = match key {
            "rpmfusion" => self.rpm_installed(RPMFUSION_PACKAGES)?,
            "ffmpeg" => self.rpm_installed(&["ffmpeg"])?,
            "gstreamer" => self.rpm_installed(GSTREAMER_PACKAGES)?,
            "vaapi-intel" => self.rpm_installed(&["intel-media-driver"])?,
            "vaapi-amd" => self.rpm_installed(&["mesa-va-drivers-freeworld"])?,
            "gamescope-steam" => self.rpm_installed(GAMESCOPE_STEAM_PACKAGES)?,
            NM_FIX_KEY => {
                let repo_ok = fs::read_to_string(self.yum_repos_dir.join(NM_FIX_REPO_FILENAME))
                    .ok()
                    .as_deref()
                    == Some(NM_FIX_REPO_CONTENT);
                let release_ok = self
                    .rpm_release("NetworkManager")?
                    .is_some_and(|r| r.contains(NM_FIX_RELEASE_MARKER));
                repo_ok && release_ok
            }
            _ => return Err(Error(format!("unknown fedora-codecs setting: {key}"))),
        };
        Ok(Some(Value::Bool(installed)))
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != FEDORA_CODECS_SCHEMA {
            return Err(Error(format!("unsupported fedora-codecs schema: {schema}")));
        }
        if *value != Value::Bool(true) {
            return Err(Error(format!(
                "fedora-codecs setting {key} only supports true"
            )));
        }

        match key {
            "rpmfusion" => {
                let version_id = self
                    .read_os_release()
                    .and_then(|o| o.version_id)
                    .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric()))
                    .ok_or_else(|| {
                        Error(format!(
                            "could not determine Fedora VERSION_ID from {}",
                            self.os_release_path.display()
                        ))
                    })?;
                let (free_url, nonfree_url) = rpmfusion_release_urls(&version_id);
                self.run_dnf(&["install", "-y", &free_url, &nonfree_url])?;
            }
            "ffmpeg" => {
                self.swap_or_install("ffmpeg-free", "ffmpeg")?;
                // GStreamer caches plugin metadata keyed on libgstlibav.so mtime, not libavcodec.so;
                // clearing the user cache ensures avdec_h264/avdec_h265 are discovered immediately.
                self.clear_gstreamer_cache();
            }
            "gstreamer" => {
                let mut args = vec!["install", "-y"];
                args.extend_from_slice(GSTREAMER_PACKAGES);
                self.run_dnf(&args)?;
                self.clear_gstreamer_cache();
            }
            "vaapi-intel" => {
                self.swap_or_install("libva-intel-media-driver", "intel-media-driver")?;
                self.clear_gstreamer_cache();
            }
            "vaapi-amd" => {
                self.swap_or_install("mesa-va-drivers", "mesa-va-drivers-freeworld")?;
                self.clear_gstreamer_cache();
            }
            "gamescope-steam" => {
                let mut args = vec!["install", "-y"];
                args.extend_from_slice(GAMESCOPE_STEAM_PACKAGES);
                self.run_dnf(&args)?;
            }
            NM_FIX_KEY => {
                let repo_path = self.yum_repos_dir.join(NM_FIX_REPO_FILENAME);
                self.write_repo_file(&repo_path, NM_FIX_REPO_CONTENT)?;
                self.run_dnf(&[
                    "upgrade",
                    "-y",
                    "--setopt=lnxmaster-networkmanager.metadata_expire=0",
                    "--best",
                    "NetworkManager",
                    "NetworkManager-*",
                ])?;
            }
            _ => return Err(Error(format!("unknown fedora-codecs setting: {key}"))),
        }

        match self.read(schema, key)? {
            Some(actual) if actual.satisfies(value) => Ok(()),
            Some(actual) => Err(Error(format!(
                "write did not take effect (read back: {actual})"
            ))),
            None => Err(Error("write did not take effect (value missing)".into())),
        }
    }
}

/// Parse `ID` and `VERSION_ID` from `/etc/os-release` content.
pub fn parse_os_release(content: &str) -> OsRelease {
    let mut out = OsRelease::default();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        let val = unquote_os_release(raw_val.trim());
        match key.trim() {
            "ID" => out.id = Some(val.to_owned()),
            "VERSION_ID" => out.version_id = Some(val.to_owned()),
            _ => {}
        }
    }
    out
}

fn unquote_os_release(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// Build the official RPM Fusion Free and Nonfree release RPM URLs for a Fedora version.
pub fn rpmfusion_release_urls(version_id: &str) -> (String, String) {
    (
        format!(
            "https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-{version_id}.noarch.rpm"
        ),
        format!(
            "https://mirrors.rpmfusion.org/nonfree/fedora/rpmfusion-nonfree-release-{version_id}.noarch.rpm"
        ),
    )
}

/// Detect Intel (`0x8086`) and AMD (`0x1002`) display controllers under `/sys/bus/pci/devices`.
pub fn detect_gpu_vendors_in(pci_dir: &Path) -> GpuVendors {
    let mut vendors = GpuVendors::default();
    let Ok(entries) = fs::read_dir(pci_dir) else {
        return vendors;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(class) = fs::read_to_string(path.join("class")) else {
            continue;
        };
        if !class.trim().to_ascii_lowercase().starts_with("0x03") {
            continue;
        }
        let Ok(vendor) = fs::read_to_string(path.join("vendor")) else {
            continue;
        };
        match vendor.trim().to_ascii_lowercase().as_str() {
            "0x8086" => vendors.intel = true,
            "0x1002" => vendors.amd = true,
            _ => {}
        }
    }
    vendors
}

/// Parse `/proc/self/status` to check whether effective UID is 0.
pub fn is_root_from_status(proc_status: &str) -> bool {
    proc_status.lines().any(|line| {
        line.strip_prefix("Uid:")
            .and_then(|rest| rest.split_whitespace().nth(1))
            .is_some_and(|euid| euid == "0")
    })
}

fn is_running_as_root() -> bool {
    fs::read_to_string("/proc/self/status")
        .map(|s| is_root_from_status(&s))
        .unwrap_or(false)
}

fn default_gstreamer_cache_dir() -> Option<PathBuf> {
    if let Some(xdg) = env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("gstreamer-1.0"));
    }
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(".cache/gstreamer-1.0"))
}

pub(crate) fn command_exists(bin: &Path) -> bool {
    if bin.components().count() > 1 {
        return bin.is_file();
    }
    env::var_os("PATH").is_some_and(|paths| {
        env::split_paths(&paths).any(|dir| {
            let candidate = dir.join(bin);
            candidate.is_file()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "lnxmaster-codecs-unit-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_fedora_and_ubuntu_os_release() {
        let fedora = r#"
NAME="Fedora Linux"
ID=fedora
VERSION_ID=45
"#;
        assert_eq!(
            parse_os_release(fedora),
            OsRelease {
                id: Some("fedora".into()),
                version_id: Some("45".into()),
            }
        );

        let ubuntu = "ID=ubuntu\nVERSION_ID=\"24.04\"\n";
        assert_eq!(
            parse_os_release(ubuntu),
            OsRelease {
                id: Some("ubuntu".into()),
                version_id: Some("24.04".into()),
            }
        );
    }

    #[test]
    fn builds_rpmfusion_urls() {
        let (free, nonfree) = rpmfusion_release_urls("45");
        assert_eq!(
            free,
            "https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-45.noarch.rpm"
        );
        assert_eq!(
            nonfree,
            "https://mirrors.rpmfusion.org/nonfree/fedora/rpmfusion-nonfree-release-45.noarch.rpm"
        );
    }

    #[test]
    fn detects_gpu_vendors_from_sysfs() {
        let dir = temp_dir("pci");
        let intel = dir.join("0000:00:02.0");
        let nic = dir.join("0000:00:14.3");
        fs::create_dir_all(&intel).unwrap();
        fs::create_dir_all(&nic).unwrap();
        fs::write(intel.join("class"), "0x030000\n").unwrap();
        fs::write(intel.join("vendor"), "0x8086\n").unwrap();
        // Non-display Intel device must not trigger Intel GPU on its own.
        fs::write(nic.join("class"), "0x028000\n").unwrap();
        fs::write(nic.join("vendor"), "0x8086\n").unwrap();

        assert_eq!(
            detect_gpu_vendors_in(&dir),
            GpuVendors {
                intel: true,
                amd: false,
            }
        );

        let amd = dir.join("0000:03:00.0");
        fs::create_dir_all(&amd).unwrap();
        fs::write(amd.join("class"), "0x030000\n").unwrap();
        fs::write(amd.join("vendor"), "0x1002\n").unwrap();
        assert_eq!(
            detect_gpu_vendors_in(&dir),
            GpuVendors {
                intel: true,
                amd: true,
            }
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_root_euid_from_proc_status() {
        assert!(is_root_from_status("Name:\tlnxmaster\nUid:\t0\t0\t0\t0\n"));
        assert!(!is_root_from_status(
            "Name:\tlnxmaster\nUid:\t1000\t1000\t1000\t1000\n"
        ));
    }
}
