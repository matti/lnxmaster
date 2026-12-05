//! Real firewalld backend using `firewall-cmd` and `systemctl`.
//!
//! Ensures `firewalld` is enabled and active and sets its default zone (e.g. `drop`) so
//! Fedora Workstation's default `FedoraWorkstation` zone does not expose ports 1025-65535
//! and SSH on Wi-Fi or public-IP cellular interfaces. Reads need no root; writes fall back
//! to `sudo` when authorization is required, then read back to verify.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::FIREWALL_SCHEMA;
use crate::value::Value;
use std::borrow::Cow;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug)]
pub struct Firewall {
    firewall_cmd_bin: PathBuf,
    systemctl_bin: PathBuf,
    allow_sudo: bool,
}

impl Default for Firewall {
    fn default() -> Self {
        Self::new()
    }
}

impl Firewall {
    pub fn new() -> Self {
        Self {
            firewall_cmd_bin: PathBuf::from("firewall-cmd"),
            systemctl_bin: PathBuf::from("systemctl"),
            allow_sudo: true,
        }
    }

    /// Creates a backend invoking mock `firewall-cmd` and `systemctl` binaries without ever
    /// invoking `sudo`, for isolated tests.
    pub fn with_bins(
        firewall_cmd_bin: impl Into<PathBuf>,
        systemctl_bin: impl Into<PathBuf>,
    ) -> Self {
        Self {
            firewall_cmd_bin: firewall_cmd_bin.into(),
            systemctl_bin: systemctl_bin.into(),
            allow_sudo: false,
        }
    }

    fn is_installed(&self) -> bool {
        binary_exists(&self.firewall_cmd_bin, "--version")
            && binary_exists(&self.systemctl_bin, "--version")
    }

    fn service_query(&self, subcmd: &str) -> Result<String> {
        let output = Command::new(&self.systemctl_bin)
            .args([subcmd, "firewalld"])
            .output()
            .map_err(|err| Error(format!("failed to run systemctl: {err}")))?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    fn run_modify(&self, bin: &Path, label: &str, args: &[&str]) -> Result<()> {
        let output = Command::new(bin).args(args).output().map_err(|err| {
            if err.kind() == ErrorKind::NotFound {
                Error(format!("{label} command not found"))
            } else {
                Error(format!("failed to run {label}: {err}"))
            }
        })?;

        if output.status.success() {
            return Ok(());
        }

        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            return self.run_modify_with_sudo(bin, label, args);
        }

        if stderr.is_empty() {
            Err(Error(format!("{label} exited with {}", output.status)))
        } else {
            Err(Error(stderr))
        }
    }

    fn run_modify_with_sudo(&self, bin: &Path, label: &str, args: &[&str]) -> Result<()> {
        let status = Command::new("sudo")
            .arg("--")
            .arg(bin)
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error(format!(
                        "sudo command not found (run as root to run {label})"
                    ))
                } else {
                    Error(format!("failed to run sudo: {err}"))
                }
            })?;

        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo {label} exited with {status}")))
        }
    }
}

fn binary_exists(bin: &Path, probe_arg: &str) -> bool {
    match Command::new(bin).arg(probe_arg).output() {
        Ok(_) => true,
        Err(err) if err.kind() == ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

impl Prefs for Firewall {
    fn skip_reason(&self, schema: &str, _key: &str) -> Option<String> {
        if schema != FIREWALL_SCHEMA {
            return None;
        }
        if !self.is_installed() {
            return Some("firewalld not installed".into());
        }
        None
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != FIREWALL_SCHEMA {
            return Err(Error(format!("unsupported firewall schema: {schema}")));
        }
        match key {
            "enabled" => {
                let enabled = self.service_query("is-enabled")? == "enabled";
                let active = self.service_query("is-active")? == "active";
                Ok(Some(Value::Bool(enabled && active)))
            }
            "default-zone" => {
                let output = Command::new(&self.firewall_cmd_bin)
                    .arg("--get-default-zone")
                    .output()
                    .map_err(|err| Error(format!("failed to run firewall-cmd: {err}")))?;
                if output.status.success() {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    Ok(parse_default_zone(&stdout).map(|z| Value::Str(Cow::Owned(z))))
                } else {
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                    if looks_like_not_running(&stderr) {
                        Ok(None)
                    } else if stderr.is_empty() {
                        Err(Error(format!("firewall-cmd exited with {}", output.status)))
                    } else {
                        Err(Error(stderr))
                    }
                }
            }
            other => Err(Error(format!("unsupported firewall key: {other}"))),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != FIREWALL_SCHEMA {
            return Err(Error(format!("unsupported firewall schema: {schema}")));
        }
        match (key, value) {
            ("enabled", Value::Bool(true)) => self.run_modify(
                &self.systemctl_bin,
                "systemctl",
                &["enable", "--now", "firewalld"],
            ),
            ("enabled", Value::Bool(false)) => self.run_modify(
                &self.systemctl_bin,
                "systemctl",
                &["disable", "--now", "firewalld"],
            ),
            ("default-zone", Value::Str(zone)) => {
                let arg = format!("--set-default-zone={zone}");
                self.run_modify(&self.firewall_cmd_bin, "firewall-cmd", &[&arg])
            }
            (other, val) => Err(Error(format!("unsupported firewall write {other} = {val}"))),
        }
    }
}

pub fn parse_default_zone(stdout: &str) -> Option<String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn looks_like_not_running(stderr: &str) -> bool {
    stderr.to_ascii_lowercase().contains("not running")
}

fn looks_like_permission_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("authorization failed")
        || lower.contains("not authorized")
        || lower.contains("not_authorized")
        || lower.contains("permission denied")
        || lower.contains("access denied")
        || lower.contains("operation not permitted")
        || lower.contains("interactive authentication required")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_zone_output() {
        assert_eq!(
            parse_default_zone("FedoraWorkstation\n"),
            Some("FedoraWorkstation".into())
        );
        assert_eq!(parse_default_zone("drop\n"), Some("drop".into()));
        assert_eq!(parse_default_zone("   \n"), None);
    }

    #[test]
    fn recognizes_not_running_and_permission_errors() {
        assert!(looks_like_not_running("FirewallD is not running"));
        assert!(!looks_like_not_running("INVALID_ZONE: nope"));

        assert!(looks_like_permission_error("Authorization failed."));
        assert!(looks_like_permission_error("Error: NOT_AUTHORIZED"));
        assert!(looks_like_permission_error(
            "Failed to enable unit: Interactive authentication required."
        ));
        assert!(!looks_like_permission_error("Error: INVALID_ZONE: foo"));
    }
}
