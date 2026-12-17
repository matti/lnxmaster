//! 3D model viewer backend (`3d-viewer`).
//!
//! Manages three complementary 3D viewing layers on Fedora/GNOME:
//! - `f3d`: native Fedora `f3d` CLI/GUI viewer and GNOME Files 3D thumbnailers.
//! - `exhibit`: Flathub `io.github.nokse22.Exhibit` user Flatpak, `~/.local/bin/exhibit`
//!   forwarding wrapper, and 3D MIME default associations.
//! - `sushi-plugin`: WebGL 2.0 + `f3d` fallback preview plugin for GNOME Sushi (`Space` in Files).

use super::Prefs;
use super::fedora_codecs::{command_exists, is_root_from_status, parse_os_release};
use super::local_mail::write_file_atomic;
use crate::error::{Error, Result};
use crate::settings::VIEWER_3D_SCHEMA;
use crate::value::Value;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_OS_RELEASE: &str = "/etc/os-release";
const DEFAULT_OSTREE_MARKER: &str = "/run/ostree-booted";
const DEFAULT_SUSHI_PREVIEWER: &str = "/usr/libexec/org.gnome.NautilusPreviewer";

const KEY_F3D: &str = "f3d";
const KEY_EXHIBIT: &str = "exhibit";
const KEY_SUSHI_PLUGIN: &str = "sushi-plugin";

pub const EXHIBIT_APP_ID: &str = "io.github.nokse22.Exhibit";
pub const EXHIBIT_DESKTOP_ID: &str = "io.github.nokse22.Exhibit.desktop";
pub const FLATHUB_REPO_URL: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";

pub const SUSHI_PLUGIN_JS: &str = include_str!("../../sushi-3d-plugin/f3d.js");
pub const SUSHI_VIEWER_HTML: &str = include_str!("../../sushi-3d-plugin/assets/viewer.html");

pub const EXHIBIT_WRAPPER_SCRIPT: &str = include_str!("../../exhibit-wrapper/exhibit");

pub fn render_exhibit_desktop_entry(wrapper_path: &Path) -> String {
    let raw_exec = wrapper_path.display().to_string();
    let exec_path = if raw_exec.chars().any(char::is_whitespace) {
        format!("\"{}\"", raw_exec.replace('"', "\\\""))
    } else {
        raw_exec
    };
    let mime_list = EXHIBIT_MIME_TYPES.join(";");
    format!(
        "[Desktop Entry]\n\
         Name=Exhibit\n\
         GenericName=3D Model Viewer\n\
         Exec={exec_path} %U\n\
         Icon={EXHIBIT_APP_ID}\n\
         MimeType={mime_list};\n\
         Terminal=false\n\
         Type=Application\n\
         Categories=GTK;Graphics;Science;3DGraphics;Viewer;GNOME;\n\
         Keywords=fbx;step;stl;3mf;dcm;ex2;gml;obj;3ds;gltf;pbr;rendering;3d-model;3d-viewer;\n\
         StartupNotify=true\n\
         StartupWMClass={EXHIBIT_APP_ID}\n\
         X-Flatpak={EXHIBIT_APP_ID}\n"
    )
}

pub const CORE_3D_MIME_TYPES: &[&str] = &[
    "model/stl",
    "model/3mf",
    "model/step",
    "model/iges",
    "model/obj",
    "model/ply",
    "model/gltf-binary",
    "application/sla",
];

pub const EXHIBIT_MIME_TYPES: &[&str] = &[
    "application/gml+xml",
    "application/prs.wavefront-obj",
    "application/vnd.3ds",
    "application/vnd.abc",
    "application/vnd.brep",
    "application/vnd.dae",
    "application/vnd.drc",
    "application/vnd.exodus",
    "application/vnd.fbx",
    "application/vnd.ms-3mfdocument",
    "application/vnd.ms-package.3dmanufacturing-3dmodel+xml",
    "application/vnd.off",
    "application/vnd.ply",
    "application/vnd.pts",
    "application/vnd.splat",
    "application/vnd.step",
    "application/vnd.usd",
    "application/vnd.usdc",
    "application/vnd.vdb",
    "application/vnd.vti",
    "application/vnd.vtk",
    "application/vnd.vtm",
    "application/vnd.vtp",
    "application/vnd.vtr",
    "application/vnd.vts",
    "application/vnd.vtu",
    "application/vnd.x",
    "application/sla",
    "image/vnd.dxf",
    "image/x-3ds",
    "model/3mf",
    "model/gltf+json",
    "model/gltf-binary",
    "model/gltf-json",
    "model/iges",
    "model/obj",
    "model/ply",
    "model/step",
    "model/stl",
    "model/vnd.usda",
    "model/vnd.usdz+zip",
];

#[derive(Debug)]
pub struct Viewer3d {
    os_release_path: PathBuf,
    ostree_marker_path: PathBuf,
    rpm_bin: PathBuf,
    dnf_bin: PathBuf,
    flatpak_bin: PathBuf,
    xdg_mime_bin: PathBuf,
    update_desktop_database_bin: PathBuf,
    exhibit_wrapper_path: PathBuf,
    exhibit_desktop_path: PathBuf,
    sushi_previewer_path: PathBuf,
    sushi_plugins_dir: PathBuf,
    allow_sudo: bool,
}

impl Default for Viewer3d {
    fn default() -> Self {
        Self::new()
    }
}

impl Viewer3d {
    pub fn new() -> Self {
        Self {
            os_release_path: PathBuf::from(DEFAULT_OS_RELEASE),
            ostree_marker_path: PathBuf::from(DEFAULT_OSTREE_MARKER),
            rpm_bin: PathBuf::from("rpm"),
            dnf_bin: PathBuf::from("dnf"),
            flatpak_bin: PathBuf::from("flatpak"),
            xdg_mime_bin: PathBuf::from("xdg-mime"),
            update_desktop_database_bin: PathBuf::from("update-desktop-database"),
            exhibit_wrapper_path: default_exhibit_wrapper_path(),
            exhibit_desktop_path: default_exhibit_desktop_path(),
            sushi_previewer_path: PathBuf::from(DEFAULT_SUSHI_PREVIEWER),
            sushi_plugins_dir: default_sushi_plugins_dir(),
            allow_sudo: true,
        }
    }

    /// Creates an isolated backend pointing to synthetic paths and mock binaries, never
    /// touching the host OS or invoking `sudo`.
    #[allow(clippy::too_many_arguments)]
    pub fn with_test_env(
        os_release_path: impl Into<PathBuf>,
        ostree_marker_path: impl Into<PathBuf>,
        rpm_bin: impl Into<PathBuf>,
        dnf_bin: impl Into<PathBuf>,
        flatpak_bin: impl Into<PathBuf>,
        xdg_mime_bin: impl Into<PathBuf>,
        update_desktop_database_bin: impl Into<PathBuf>,
        exhibit_wrapper_path: impl Into<PathBuf>,
        exhibit_desktop_path: impl Into<PathBuf>,
        sushi_previewer_path: impl Into<PathBuf>,
        sushi_plugins_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            os_release_path: os_release_path.into(),
            ostree_marker_path: ostree_marker_path.into(),
            rpm_bin: rpm_bin.into(),
            dnf_bin: dnf_bin.into(),
            flatpak_bin: flatpak_bin.into(),
            xdg_mime_bin: xdg_mime_bin.into(),
            update_desktop_database_bin: update_desktop_database_bin.into(),
            exhibit_wrapper_path: exhibit_wrapper_path.into(),
            exhibit_desktop_path: exhibit_desktop_path.into(),
            sushi_previewer_path: sushi_previewer_path.into(),
            sushi_plugins_dir: sushi_plugins_dir.into(),
            allow_sudo: false,
        }
    }

    fn rpm_installed(&self, pkg: &str) -> Result<bool> {
        let output = Command::new(&self.rpm_bin)
            .args(["-q", pkg])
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
                        Error("sudo command not found (run as root to install f3d)".into())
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

    fn flatpak_info_ok(&self, args: &[&str]) -> Result<bool> {
        let output = Command::new(&self.flatpak_bin)
            .args(args)
            .output()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("flatpak command not found".into())
                } else {
                    Error(format!("failed to run flatpak: {err}"))
                }
            })?;
        Ok(output.status.success())
    }

    fn exhibit_app_installed(&self) -> Result<bool> {
        if self.flatpak_info_ok(&["info", "--user", EXHIBIT_APP_ID])? {
            return Ok(true);
        }
        self.flatpak_info_ok(&["info", "--system", EXHIBIT_APP_ID])
    }

    fn run_flatpak(&self, args: &[&str]) -> Result<()> {
        let output = Command::new(&self.flatpak_bin)
            .args(args)
            .output()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("flatpak command not found".into())
                } else {
                    Error(format!("failed to run flatpak: {err}"))
                }
            })?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if stderr.is_empty() {
            Err(Error(format!("flatpak exited with {}", output.status)))
        } else {
            Err(Error(stderr))
        }
    }

    fn exhibit_wrapper_ok(&self) -> bool {
        let contents_ok = fs::read_to_string(&self.exhibit_wrapper_path)
            .is_ok_and(|s| s == EXHIBIT_WRAPPER_SCRIPT);
        if !contents_ok {
            return false;
        }
        fs::metadata(&self.exhibit_wrapper_path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }

    fn exhibit_desktop_ok(&self) -> bool {
        let expected = render_exhibit_desktop_entry(&self.exhibit_wrapper_path);
        fs::read_to_string(&self.exhibit_desktop_path).is_ok_and(|s| s == expected)
    }

    fn exhibit_mimes_ok(&self) -> Result<bool> {
        if !command_exists(&self.xdg_mime_bin) {
            return Ok(true);
        }
        for mime in CORE_3D_MIME_TYPES {
            let output = Command::new(&self.xdg_mime_bin)
                .args(["query", "default", mime])
                .output()
                .map_err(|err| Error(format!("failed to run xdg-mime: {err}")))?;
            if !output.status.success() {
                return Ok(false);
            }
            let actual = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if actual != EXHIBIT_DESKTOP_ID {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn set_exhibit_mimes(&self) -> Result<()> {
        if !command_exists(&self.xdg_mime_bin) {
            return Ok(());
        }
        let output = Command::new(&self.xdg_mime_bin)
            .arg("default")
            .arg(EXHIBIT_DESKTOP_ID)
            .args(EXHIBIT_MIME_TYPES)
            .output()
            .map_err(|err| Error(format!("failed to run xdg-mime: {err}")))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if stderr.is_empty() {
            Err(Error(format!("xdg-mime exited with {}", output.status)))
        } else {
            Err(Error(stderr))
        }
    }

    fn write_exhibit_wrapper(&self) -> Result<()> {
        if let Some(parent) = self.exhibit_wrapper_path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                Error(format!(
                    "failed to create directory {}: {err}",
                    parent.display()
                ))
            })?;
        }
        write_file_atomic(&self.exhibit_wrapper_path, EXHIBIT_WRAPPER_SCRIPT).map_err(|err| {
            Error(format!(
                "failed to write {}: {err}",
                self.exhibit_wrapper_path.display()
            ))
        })?;
        fs::set_permissions(
            &self.exhibit_wrapper_path,
            fs::Permissions::from_mode(0o755),
        )
        .map_err(|err| {
            Error(format!(
                "failed to chmod {}: {err}",
                self.exhibit_wrapper_path.display()
            ))
        })?;
        Ok(())
    }

    fn write_exhibit_desktop(&self) -> Result<()> {
        let Some(parent) = self.exhibit_desktop_path.parent() else {
            return Err(Error(format!(
                "desktop entry path {} has no parent directory",
                self.exhibit_desktop_path.display()
            )));
        };
        fs::create_dir_all(parent).map_err(|err| {
            Error(format!(
                "failed to create directory {}: {err}",
                parent.display()
            ))
        })?;
        let contents = render_exhibit_desktop_entry(&self.exhibit_wrapper_path);
        write_file_atomic(&self.exhibit_desktop_path, &contents).map_err(|err| {
            Error(format!(
                "failed to write {}: {err}",
                self.exhibit_desktop_path.display()
            ))
        })?;
        fs::set_permissions(
            &self.exhibit_desktop_path,
            fs::Permissions::from_mode(0o644),
        )
        .map_err(|err| {
            Error(format!(
                "failed to chmod {}: {err}",
                self.exhibit_desktop_path.display()
            ))
        })?;
        if command_exists(&self.update_desktop_database_bin) {
            let output = Command::new(&self.update_desktop_database_bin)
                .arg(parent)
                .output()
                .map_err(|err| Error(format!("failed to run update-desktop-database: {err}")))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                if stderr.is_empty() {
                    return Err(Error(format!(
                        "update-desktop-database exited with {}",
                        output.status
                    )));
                }
                return Err(Error(stderr));
            }
        }
        Ok(())
    }

    fn sushi_plugin_ok(&self) -> bool {
        let js_ok = fs::read_to_string(self.sushi_plugins_dir.join("f3d.js"))
            .is_ok_and(|s| s == SUSHI_PLUGIN_JS);
        let html_ok = fs::read_to_string(self.sushi_plugins_dir.join("assets").join("viewer.html"))
            .is_ok_and(|s| s == SUSHI_VIEWER_HTML);
        js_ok && html_ok
    }

    fn write_sushi_plugin(&self) -> Result<()> {
        let assets_dir = self.sushi_plugins_dir.join("assets");
        fs::create_dir_all(&assets_dir)
            .map_err(|err| Error(format!("failed to create {}: {err}", assets_dir.display())))?;
        let js_path = self.sushi_plugins_dir.join("f3d.js");
        write_file_atomic(&js_path, SUSHI_PLUGIN_JS)
            .map_err(|err| Error(format!("failed to write {}: {err}", js_path.display())))?;
        let html_path = assets_dir.join("viewer.html");
        write_file_atomic(&html_path, SUSHI_VIEWER_HTML)
            .map_err(|err| Error(format!("failed to write {}: {err}", html_path.display())))?;
        Ok(())
    }
}

impl Prefs for Viewer3d {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != VIEWER_3D_SCHEMA {
            return None;
        }
        match key {
            KEY_F3D => {
                let os = fs::read_to_string(&self.os_release_path)
                    .ok()
                    .map(|c| parse_os_release(&c));
                if os.as_ref().and_then(|o| o.id.as_deref()) != Some("fedora") {
                    return Some("not Fedora".into());
                }
                if self.ostree_marker_path.exists() {
                    return Some("immutable Fedora (rpm-ostree) not supported".into());
                }
                if !command_exists(&self.dnf_bin) {
                    return Some("dnf not found".into());
                }
                None
            }
            KEY_EXHIBIT => {
                if !command_exists(&self.flatpak_bin) {
                    Some("flatpak not installed".into())
                } else {
                    None
                }
            }
            KEY_SUSHI_PLUGIN => {
                if !self.sushi_previewer_path.exists() {
                    Some("GNOME Sushi not installed".into())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != VIEWER_3D_SCHEMA {
            return Err(Error(format!("unsupported 3d-viewer schema: {schema}")));
        }
        let ok = match key {
            KEY_F3D => self.rpm_installed("f3d")?,
            KEY_EXHIBIT => {
                self.exhibit_app_installed()?
                    && self.exhibit_wrapper_ok()
                    && self.exhibit_desktop_ok()
                    && self.exhibit_mimes_ok()?
            }
            KEY_SUSHI_PLUGIN => self.sushi_plugin_ok(),
            _ => return Err(Error(format!("unknown 3d-viewer setting: {key}"))),
        };
        Ok(Some(Value::Bool(ok)))
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != VIEWER_3D_SCHEMA {
            return Err(Error(format!("unsupported 3d-viewer schema: {schema}")));
        }
        if *value != Value::Bool(true) {
            return Err(Error(format!("3d-viewer setting {key} only supports true")));
        }

        match key {
            KEY_F3D => {
                self.run_dnf(&["install", "-y", "f3d"])?;
            }
            KEY_EXHIBIT => {
                if !self.exhibit_app_installed()? {
                    self.run_flatpak(&[
                        "remote-add",
                        "--user",
                        "--if-not-exists",
                        "flathub",
                        FLATHUB_REPO_URL,
                    ])?;
                    self.run_flatpak(&["install", "--user", "-y", "flathub", EXHIBIT_APP_ID])?;
                }
                if !self.exhibit_wrapper_ok() {
                    self.write_exhibit_wrapper()?;
                }
                if !self.exhibit_desktop_ok() {
                    self.write_exhibit_desktop()?;
                }
                if !self.exhibit_mimes_ok()? {
                    self.set_exhibit_mimes()?;
                }
            }
            KEY_SUSHI_PLUGIN => {
                self.write_sushi_plugin()?;
            }
            _ => return Err(Error(format!("unknown 3d-viewer setting: {key}"))),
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

fn default_exhibit_wrapper_path() -> PathBuf {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(".local/bin/exhibit")
}

fn default_exhibit_desktop_path() -> PathBuf {
    if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg)
            .join("applications")
            .join(EXHIBIT_DESKTOP_ID);
    }
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(".local/share/applications")
        .join(EXHIBIT_DESKTOP_ID)
}

fn default_sushi_plugins_dir() -> PathBuf {
    if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("sushi/plugins-1");
    }
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(".local/share/sushi/plugins-1")
}

fn is_running_as_root() -> bool {
    fs::read_to_string("/proc/self/status")
        .map(|s| is_root_from_status(&s))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_sushi_assets_are_non_empty_and_well_formed() {
        assert!(SUSHI_PLUGIN_JS.contains("F3DRenderer"));
        assert!(SUSHI_PLUGIN_JS.contains("sushi3d://app/viewer.html"));
        assert!(SUSHI_VIEWER_HTML.contains("window.viewerApi"));
        assert!(SUSHI_VIEWER_HTML.contains("webgl2"));
        assert!(!SUSHI_PLUGIN_JS.contains('\u{2013}') && !SUSHI_PLUGIN_JS.contains('\u{2014}'));
        assert!(!SUSHI_VIEWER_HTML.contains('\u{2013}') && !SUSHI_VIEWER_HTML.contains('\u{2014}'));
    }

    #[test]
    fn exhibit_mime_lists_include_core_3d_types_and_exclude_text_plain() {
        for mime in CORE_3D_MIME_TYPES {
            assert!(
                EXHIBIT_MIME_TYPES.contains(mime),
                "core 3D MIME {mime} missing from EXHIBIT_MIME_TYPES"
            );
        }
        assert!(!EXHIBIT_MIME_TYPES.contains(&"text/plain"));
    }

    #[test]
    fn exhibit_wrapper_starts_with_python_shebang_and_file_forwarding() {
        assert!(EXHIBIT_WRAPPER_SCRIPT.starts_with("#!/usr/bin/env python3\n"));
        assert!(EXHIBIT_WRAPPER_SCRIPT.contains("\"--file-forwarding\""));
        assert!(EXHIBIT_WRAPPER_SCRIPT.ends_with('\n'));
        assert!(
            !EXHIBIT_WRAPPER_SCRIPT.contains('\u{2013}')
                && !EXHIBIT_WRAPPER_SCRIPT.contains('\u{2014}')
        );
    }

    #[test]
    fn exhibit_desktop_entry_points_to_wrapper_and_excludes_text_plain() {
        let entry = render_exhibit_desktop_entry(Path::new("/home/test/.local/bin/exhibit"));
        assert!(entry.contains("Exec=/home/test/.local/bin/exhibit %U\n"));
        assert!(entry.contains("MimeType="));
        assert!(entry.contains("model/3mf;"));
        assert!(!entry.contains("text/plain"));
        assert!(!entry.contains('\u{2013}') && !entry.contains('\u{2014}'));

        let spaced = render_exhibit_desktop_entry(Path::new("/tmp/my bin/exhibit"));
        assert!(spaced.contains("Exec=\"/tmp/my bin/exhibit\" %U\n"));
    }
}
