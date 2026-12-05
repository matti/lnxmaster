//! Real virtual console backend: manages `/etc/vconsole.conf` (for example `FONT="latarcyrheb-sun32"`)
//! and restarts `systemd-vconsole-setup.service` so kernel `fbcon` consoles pick up the change
//! immediately. Reads need no root; writes fall back to `sudo` when permission is required.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::{SETTINGS, VCONSOLE_SCHEMA};
use crate::value::Value;
use std::borrow::Cow;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_VCONSOLE_CONF: &str = "/etc/vconsole.conf";
const DEFAULT_FONT_DIRS: &[&str] = &[
    "/usr/lib/kbd/consolefonts",
    "/usr/share/kbd/consolefonts",
    "/usr/share/consolefonts",
];
const VCONSOLE_SETUP_UNIT: &str = "systemd-vconsole-setup.service";
const FONT_EXTENSIONS: &[&str] = &[
    "", ".psfu.gz", ".psf.gz", ".psfu", ".psf", ".fnt.gz", ".fnt",
];

#[derive(Debug)]
pub struct Vconsole {
    conf_path: PathBuf,
    font_dirs: Vec<PathBuf>,
    systemctl_bin: PathBuf,
    allow_sudo: bool,
}

impl Default for Vconsole {
    fn default() -> Self {
        Self::new()
    }
}

impl Vconsole {
    pub fn new() -> Self {
        Self {
            conf_path: PathBuf::from(DEFAULT_VCONSOLE_CONF),
            font_dirs: DEFAULT_FONT_DIRS.iter().map(PathBuf::from).collect(),
            systemctl_bin: PathBuf::from("systemctl"),
            allow_sudo: true,
        }
    }

    /// Creates a backend isolated to a synthetic `vconsole.conf`, font directories, and a mock
    /// `systemctl` binary, never touching host `/etc/vconsole.conf` or invoking `sudo`.
    pub fn with_test_env(
        conf_path: impl Into<PathBuf>,
        font_dirs: Vec<PathBuf>,
        systemctl_bin: impl Into<PathBuf>,
    ) -> Self {
        Self {
            conf_path: conf_path.into(),
            font_dirs,
            systemctl_bin: systemctl_bin.into(),
            allow_sudo: false,
        }
    }

    pub fn conf_path(&self) -> &Path {
        &self.conf_path
    }

    fn is_installed(&self) -> bool {
        binary_exists(&self.systemctl_bin, "--version") && self.unit_installed(VCONSOLE_SETUP_UNIT)
    }

    fn unit_installed(&self, unit: &str) -> bool {
        match Command::new(&self.systemctl_bin)
            .args(["list-unit-files", "--no-legend", unit])
            .output()
        {
            Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|line| line.split_whitespace().next() == Some(unit)),
            _ => false,
        }
    }

    fn has_font(&self, font: &str) -> bool {
        font_exists(&self.font_dirs, font)
    }

    fn write_conf_and_restart(&self, contents: &str) -> Result<()> {
        let dir = self.conf_path.parent().ok_or_else(|| {
            Error(format!(
                "invalid vconsole path: {}",
                self.conf_path.display()
            ))
        })?;

        match write_file_direct(dir, &self.conf_path, contents) {
            Ok(()) => self.restart_vconsole_setup(),
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.write_and_restart_with_sudo(dir, contents)
            }
            Err(err) => Err(Error(format!(
                "failed to write {}: {err}",
                self.conf_path.display()
            ))),
        }
    }

    fn restart_vconsole_setup(&self) -> Result<()> {
        let output = Command::new(&self.systemctl_bin)
            .args(["restart", VCONSOLE_SETUP_UNIT])
            .output()
            .map_err(|err| Error(format!("failed to run systemctl restart: {err}")))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            let status = Command::new("sudo")
                .arg("--")
                .arg(&self.systemctl_bin)
                .args(["restart", VCONSOLE_SETUP_UNIT])
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| Error(format!("failed to run sudo systemctl: {err}")))?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!(
                "sudo systemctl restart {VCONSOLE_SETUP_UNIT} exited with {status}"
            )));
        }
        if stderr.is_empty() {
            Err(Error(format!(
                "systemctl restart {VCONSOLE_SETUP_UNIT} exited with {}",
                output.status
            )))
        } else {
            Err(Error(stderr))
        }
    }

    fn write_and_restart_with_sudo(&self, dir: &Path, contents: &str) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && \"$4\" restart \"$5\"",
                "_",
            ])
            .arg(dir)
            .arg(&self.conf_path)
            .arg(contents)
            .arg(&self.systemctl_bin)
            .arg(VCONSOLE_SETUP_UNIT)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("sudo command not found (run as root to update vconsole config)".into())
                } else {
                    Error(format!("failed to run sudo: {err}"))
                }
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }
}

impl Prefs for Vconsole {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != VCONSOLE_SCHEMA {
            return None;
        }
        if !self.is_installed() {
            return Some("systemd-vconsole-setup not installed".into());
        }
        if key == "font"
            && let Some(font) = desired_setting_str(key)
            && !self.has_font(font)
        {
            return Some(format!("console font {font} not installed"));
        }
        None
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != VCONSOLE_SCHEMA {
            return Err(Error(format!("unsupported vconsole schema: {schema}")));
        }
        match key {
            "font" => {
                let existing = read_optional_file(&self.conf_path)?;
                Ok(parse_vconsole_key(&existing, "FONT").map(|v| Value::Str(Cow::Owned(v))))
            }
            other => Err(Error(format!("unsupported vconsole key: {other}"))),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != VCONSOLE_SCHEMA {
            return Err(Error(format!("unsupported vconsole schema: {schema}")));
        }
        match (key, value) {
            ("font", Value::Str(font)) => {
                validate_font_name(font)?;
                if !self.has_font(font) {
                    return Err(Error(format!("console font {font} is not installed")));
                }
                let existing = read_optional_file(&self.conf_path)?;
                let updated = upsert_vconsole_key(&existing, "FONT", font);
                self.write_conf_and_restart(&updated)?;
            }
            (other, val) => {
                return Err(Error(format!("unsupported vconsole write {other} = {val}")));
            }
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

fn desired_setting_str(key: &str) -> Option<&'static str> {
    SETTINGS
        .iter()
        .find(|s| s.schema == VCONSOLE_SCHEMA && s.key == key)
        .and_then(|s| match &s.value {
            Value::Str(Cow::Borrowed(val)) => Some(*val),
            _ => None,
        })
}

fn write_file_direct(dir: &Path, path: &Path, contents: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(path, contents)
}

fn read_optional_file(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(Error(format!("failed to read {}: {err}", path.display()))),
    }
}

fn binary_exists(bin: &Path, probe_arg: &str) -> bool {
    match Command::new(bin).arg(probe_arg).output() {
        Ok(_) => true,
        Err(err) if err.kind() == ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

fn looks_like_permission_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("permission denied")
        || lower.contains("access denied")
        || lower.contains("interactive authentication required")
        || lower.contains("not authorized")
}

/// Validates a kbd console font name (no path separators, whitespace, quotes, or `..`).
pub fn validate_font_name(font: &str) -> Result<()> {
    if font.is_empty()
        || font.contains("..")
        || !font
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(Error(format!("invalid vconsole font name: {font:?}")));
    }
    Ok(())
}

/// Returns true when `font` exists in any of `font_dirs` under a standard kbd font extension.
pub fn font_exists(font_dirs: &[PathBuf], font: &str) -> bool {
    if validate_font_name(font).is_err() {
        return false;
    }
    font_dirs.iter().any(|dir| {
        FONT_EXTENSIONS
            .iter()
            .any(|ext| dir.join(format!("{font}{ext}")).is_file())
    })
}

/// Reads the last assigned value for `key` from `vconsole.conf(5)` text, stripping matching quotes.
pub fn parse_vconsole_key(contents: &str, key: &str) -> Option<String> {
    let mut found = None;
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        if k.trim() != key {
            continue;
        }
        let val = unquote(raw_val.trim());
        found = if val.is_empty() {
            None
        } else {
            Some(val.to_owned())
        };
    }
    found
}

fn unquote(val: &str) -> &str {
    if val.len() >= 2
        && ((val.starts_with('"') && val.ends_with('"'))
            || (val.starts_with('\'') && val.ends_with('\'')))
    {
        &val[1..val.len() - 1]
    } else {
        val
    }
}

/// Updates or appends `KEY="value"` in `vconsole.conf(5)` text while preserving comments and
/// unrelated assignments (such as `KEYMAP="fi"`).
pub fn upsert_vconsole_key(existing: &str, key: &str, value: &str) -> String {
    let assignment = format!("{key}=\"{value}\"");
    if existing.trim().is_empty() {
        return format!("{assignment}\n");
    }

    let mut out = Vec::new();
    let mut replaced = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == key)
        {
            if !replaced {
                out.push(assignment.clone());
                replaced = true;
            }
            continue;
        }
        out.push(line.to_owned());
    }
    if !replaced {
        out.push(assignment);
    }

    let mut result = out.join("\n");
    result.push('\n');
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_handles_quoted_unquoted_comments_and_last_wins() {
        let conf = "# comment\nKEYMAP=\"fi\"\nFONT=eurlatgr\nFONT=\"latarcyrheb-sun32\"\n";
        assert_eq!(parse_vconsole_key(conf, "KEYMAP").as_deref(), Some("fi"));
        assert_eq!(
            parse_vconsole_key(conf, "FONT").as_deref(),
            Some("latarcyrheb-sun32")
        );
        assert_eq!(parse_vconsole_key(conf, "FONT_MAP"), None);
        assert_eq!(
            parse_vconsole_key("FONT='sun12x22'\n", "FONT").as_deref(),
            Some("sun12x22")
        );
        assert_eq!(parse_vconsole_key("FONT=\"\"\n", "FONT"), None);
    }

    #[test]
    fn upsert_preserves_keymap_and_replaces_or_appends_font() {
        let updated = upsert_vconsole_key(
            "KEYMAP=\"fi\"\nFONT=\"eurlatgr\"\n",
            "FONT",
            "latarcyrheb-sun32",
        );
        assert_eq!(updated, "KEYMAP=\"fi\"\nFONT=\"latarcyrheb-sun32\"\n");

        let appended = upsert_vconsole_key("KEYMAP=\"fi\"\n", "FONT", "latarcyrheb-sun32");
        assert_eq!(appended, "KEYMAP=\"fi\"\nFONT=\"latarcyrheb-sun32\"\n");

        let created = upsert_vconsole_key("", "FONT", "latarcyrheb-sun32");
        assert_eq!(created, "FONT=\"latarcyrheb-sun32\"\n");

        let deduped = upsert_vconsole_key(
            "# top\nFONT=old1\nKEYMAP=\"fi\"\nFONT=\"old2\"\n",
            "FONT",
            "latarcyrheb-sun32",
        );
        assert_eq!(
            deduped,
            "# top\nFONT=\"latarcyrheb-sun32\"\nKEYMAP=\"fi\"\n"
        );
    }

    #[test]
    fn validate_font_name_rejects_unsafe_values() {
        assert!(validate_font_name("latarcyrheb-sun32").is_ok());
        assert!(validate_font_name("ter-v32n").is_ok());
        assert!(validate_font_name("").is_err());
        assert!(validate_font_name("../evil").is_err());
        assert!(validate_font_name("foo/bar").is_err());
        assert!(validate_font_name("font with space").is_err());
        assert!(validate_font_name("font\"quote").is_err());
    }
}
