//! Real systemd backend: manages reboot-reliability drop-ins in `/etc/systemd/system.conf.d/`
//! and `/etc/systemd/system/ModemManager.service.d/`, reloads systemd with `systemctl daemon-reload`,
//! and verifies live effective properties via `systemctl show`. Reads need no root; writes fall
//! back to `sudo` when permission is required.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::SYSTEMD_SCHEMA;
use crate::value::Value;
use std::borrow::Cow;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_SYSTEMD_ETC: &str = "/etc/systemd";
const DROPIN_NAME: &str = "99-lnxmaster.conf";
const CONF_HEADER: &str = "# Managed by lnxmaster";
const MODEMMANAGER_UNIT: &str = "ModemManager.service";
const MODEMMANAGER_TIMEOUT: &str = "10s";
const MODEMMANAGER_FAILURE_MODE: &str = "terminate";

#[derive(Debug)]
pub struct Systemd {
    systemd_etc_dir: PathBuf,
    systemctl_bin: PathBuf,
    allow_sudo: bool,
}

impl Default for Systemd {
    fn default() -> Self {
        Self::new()
    }
}

impl Systemd {
    pub fn new() -> Self {
        Self {
            systemd_etc_dir: PathBuf::from(DEFAULT_SYSTEMD_ETC),
            systemctl_bin: PathBuf::from("systemctl"),
            allow_sudo: true,
        }
    }

    /// Creates a backend isolated to `systemd_etc_dir` and a mock `systemctl` binary, never
    /// touching host `/etc/systemd` or invoking `sudo`.
    pub fn with_test_env(
        systemd_etc_dir: impl Into<PathBuf>,
        systemctl_bin: impl Into<PathBuf>,
    ) -> Self {
        Self {
            systemd_etc_dir: systemd_etc_dir.into(),
            systemctl_bin: systemctl_bin.into(),
            allow_sudo: false,
        }
    }

    pub fn system_conf_dropin(&self) -> PathBuf {
        self.systemd_etc_dir.join("system.conf.d").join(DROPIN_NAME)
    }

    pub fn modemmanager_dropin(&self) -> PathBuf {
        self.systemd_etc_dir
            .join("system")
            .join("ModemManager.service.d")
            .join(DROPIN_NAME)
    }

    fn is_installed(&self) -> bool {
        binary_exists(&self.systemctl_bin, "--version")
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

    fn show_property(&self, unit: Option<&str>, property: &str) -> Result<Option<String>> {
        let mut cmd = Command::new(&self.systemctl_bin);
        cmd.arg("show");
        if let Some(u) = unit {
            cmd.arg(u);
        }
        cmd.arg(format!("--property={property}")).arg("--value");
        let output = cmd
            .output()
            .map_err(|err| Error(format!("failed to run systemctl: {err}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if stderr.is_empty() {
                return Err(Error(format!(
                    "systemctl show exited with {}",
                    output.status
                )));
            }
            return Err(Error(stderr));
        }
        let val = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if val.is_empty() {
            Ok(None)
        } else {
            Ok(Some(val))
        }
    }

    fn write_dropin_and_reload(&self, path: &Path, contents: &str) -> Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| Error(format!("invalid drop-in path: {}", path.display())))?;

        match write_file_direct(dir, path, contents) {
            Ok(()) => self.daemon_reload(),
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.write_and_reload_with_sudo(dir, path, contents)
            }
            Err(err) => Err(Error(format!("failed to write {}: {err}", path.display()))),
        }
    }

    fn remove_dropin_and_reload(&self, path: &Path) -> Result<()> {
        match fs::remove_file(path) {
            Ok(()) => self.daemon_reload(),
            Err(err) if err.kind() == ErrorKind::NotFound => self.daemon_reload(),
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.remove_and_reload_with_sudo(path)
            }
            Err(err) => Err(Error(format!("failed to remove {}: {err}", path.display()))),
        }
    }

    fn daemon_reload(&self) -> Result<()> {
        let output = Command::new(&self.systemctl_bin)
            .arg("daemon-reload")
            .output()
            .map_err(|err| Error(format!("failed to run systemctl daemon-reload: {err}")))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            let status = Command::new("sudo")
                .arg("--")
                .arg(&self.systemctl_bin)
                .arg("daemon-reload")
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| Error(format!("failed to run sudo systemctl: {err}")))?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!(
                "sudo systemctl daemon-reload exited with {status}"
            )));
        }
        if stderr.is_empty() {
            Err(Error(format!(
                "systemctl daemon-reload exited with {}",
                output.status
            )))
        } else {
            Err(Error(stderr))
        }
    }

    fn write_and_reload_with_sudo(&self, dir: &Path, path: &Path, contents: &str) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && \"$4\" daemon-reload",
                "_",
            ])
            .arg(dir)
            .arg(path)
            .arg(contents)
            .arg(&self.systemctl_bin)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("sudo command not found (run as root to update systemd config)".into())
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

    fn remove_and_reload_with_sudo(&self, path: &Path) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "rm -f -- \"$1\" && \"$2\" daemon-reload",
                "_",
            ])
            .arg(path)
            .arg(&self.systemctl_bin)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to run sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }
}

impl Prefs for Systemd {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != SYSTEMD_SCHEMA {
            return None;
        }
        if !self.is_installed() {
            return Some("systemd not installed".into());
        }
        if key == "modemmanager-fast-stop" && !self.unit_installed(MODEMMANAGER_UNIT) {
            return Some("ModemManager not installed".into());
        }
        None
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != SYSTEMD_SCHEMA {
            return Err(Error(format!("unsupported systemd schema: {schema}")));
        }
        match key {
            "default-timeout-stop" => Ok(self
                .show_property(None, "DefaultTimeoutStopUSec")?
                .map(|v| Value::Str(Cow::Owned(v)))),
            "reboot-watchdog" => Ok(self
                .show_property(None, "RebootWatchdogUSec")?
                .map(|v| Value::Str(Cow::Owned(v)))),
            "kexec-watchdog" => Ok(self
                .show_property(None, "KExecWatchdogUSec")?
                .map(|v| Value::Str(Cow::Owned(v)))),
            "modemmanager-fast-stop" => {
                let timeout = self.show_property(Some(MODEMMANAGER_UNIT), "TimeoutStopUSec")?;
                let mode = self.show_property(Some(MODEMMANAGER_UNIT), "TimeoutStopFailureMode")?;
                let active = timeout.as_deref() == Some(MODEMMANAGER_TIMEOUT)
                    && mode.as_deref() == Some(MODEMMANAGER_FAILURE_MODE);
                Ok(Some(Value::Bool(active)))
            }
            other => Err(Error(format!("unsupported systemd key: {other}"))),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != SYSTEMD_SCHEMA {
            return Err(Error(format!("unsupported systemd schema: {schema}")));
        }
        match (key, value) {
            ("default-timeout-stop" | "reboot-watchdog" | "kexec-watchdog", Value::Str(dur)) => {
                validate_duration(dur)?;
                let ini_key = match key {
                    "default-timeout-stop" => "DefaultTimeoutStopSec",
                    "reboot-watchdog" => "RebootWatchdogSec",
                    "kexec-watchdog" => "KExecWatchdogSec",
                    _ => unreachable!(),
                };
                let path = self.system_conf_dropin();
                let existing = read_optional_file(&path)?;
                let updated = upsert_ini_key(&existing, "Manager", ini_key, dur);
                self.write_dropin_and_reload(&path, &updated)?;
            }
            ("modemmanager-fast-stop", Value::Bool(true)) => {
                let path = self.modemmanager_dropin();
                let contents = format!(
                    "{CONF_HEADER}\n[Service]\nTimeoutStopSec={MODEMMANAGER_TIMEOUT}\nTimeoutStopFailureMode={MODEMMANAGER_FAILURE_MODE}\n"
                );
                self.write_dropin_and_reload(&path, &contents)?;
            }
            ("modemmanager-fast-stop", Value::Bool(false)) => {
                let path = self.modemmanager_dropin();
                self.remove_dropin_and_reload(&path)?;
            }
            (other, val) => {
                return Err(Error(format!("unsupported systemd write {other} = {val}")));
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

fn validate_duration(s: &str) -> Result<()> {
    if s.is_empty() || s.contains(['\n', '\r', '\0']) || s.chars().any(char::is_whitespace) {
        return Err(Error(format!("invalid systemd duration: {s:?}")));
    }
    Ok(())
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

/// Update `key=value` inside `[section]` of a systemd INI drop-in, preserving comments and
/// other keys/sections.
pub fn upsert_ini_key(existing: &str, section: &str, key: &str, value: &str) -> String {
    let section_header = format!("[{section}]");
    let assignment = format!("{key}={value}");
    if existing.trim().is_empty() {
        return format!("{CONF_HEADER}\n{section_header}\n{assignment}\n");
    }

    let mut out = Vec::new();
    let mut in_section = false;
    let mut section_found = false;
    let mut replaced = false;

    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_section && !replaced {
                out.push(assignment.clone());
                replaced = true;
            }
            in_section = trimmed == section_header;
            if in_section {
                section_found = true;
            }
            out.push(line.to_owned());
            continue;
        }

        if in_section
            && !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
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
        if !section_found {
            out.push(section_header);
        }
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
    fn upsert_ini_creates_appends_and_updates_keys() {
        let created = upsert_ini_key("", "Manager", "DefaultTimeoutStopSec", "15s");
        assert_eq!(
            created,
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=15s\n"
        );

        let appended = upsert_ini_key(&created, "Manager", "RebootWatchdogSec", "30s");
        assert_eq!(
            appended,
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=15s\nRebootWatchdogSec=30s\n"
        );

        let updated = upsert_ini_key(&appended, "Manager", "DefaultTimeoutStopSec", "10s");
        assert_eq!(
            updated,
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=10s\nRebootWatchdogSec=30s\n"
        );
    }

    #[test]
    fn upsert_ini_inserts_before_following_section() {
        let existing =
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=15s\n[Other]\nFoo=bar\n";
        let updated = upsert_ini_key(existing, "Manager", "RebootWatchdogSec", "30s");
        assert_eq!(
            updated,
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=15s\nRebootWatchdogSec=30s\n[Other]\nFoo=bar\n"
        );
    }
}
