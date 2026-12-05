//! Real Flatpak backend using the `flatpak` CLI.
//!
//! Manages system Flatpak remotes (ensuring unfiltered Flathub is enabled and Fedora's
//! codec-stripped Flatpak remote is disabled). Reads need no root; writes use polkit or
//! fall back to `sudo` when needed, then read back to verify.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::FLATPAK_SCHEMA;
use crate::value::Value;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const FLATHUB_REPO_URL: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatpakRemote {
    pub name: String,
    pub enabled: bool,
    pub filtered: bool,
}

#[derive(Debug)]
pub struct Flatpak {
    flatpak_bin: PathBuf,
    allow_sudo: bool,
}

impl Default for Flatpak {
    fn default() -> Self {
        Self::new()
    }
}

impl Flatpak {
    pub fn new() -> Self {
        Self {
            flatpak_bin: PathBuf::from("flatpak"),
            allow_sudo: true,
        }
    }

    /// Creates a backend invoking `flatpak_bin` without ever invoking `sudo`, for tests.
    pub fn with_bin(flatpak_bin: impl Into<PathBuf>) -> Self {
        Self {
            flatpak_bin: flatpak_bin.into(),
            allow_sudo: false,
        }
    }

    fn list_remotes(&self) -> std::result::Result<Vec<FlatpakRemote>, ListError> {
        let output = Command::new(&self.flatpak_bin)
            .args([
                "remotes",
                "--system",
                "--show-disabled",
                "--columns=name,options",
            ])
            .output()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    ListError::NotInstalled
                } else {
                    ListError::Other(Error(format!("failed to run flatpak: {err}")))
                }
            })?;

        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            Ok(parse_remotes(&stdout))
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            let msg = if stderr.is_empty() {
                format!("flatpak exited with {}", output.status)
            } else {
                stderr
            };
            Err(ListError::Other(Error(msg)))
        }
    }

    fn run_modify(&self, args: &[&str]) -> Result<()> {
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
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            return self.run_modify_with_sudo(args);
        }

        if stderr.is_empty() {
            Err(Error(format!("flatpak exited with {}", output.status)))
        } else {
            Err(Error(stderr))
        }
    }

    fn run_modify_with_sudo(&self, args: &[&str]) -> Result<()> {
        let status = Command::new("sudo")
            .arg("--")
            .arg(&self.flatpak_bin)
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("sudo command not found (run as root to update flatpak remotes)".into())
                } else {
                    Error(format!("failed to run sudo: {err}"))
                }
            })?;

        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo flatpak exited with {status}")))
        }
    }
}

enum ListError {
    NotInstalled,
    Other(Error),
}

impl Prefs for Flatpak {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != FLATPAK_SCHEMA {
            return None;
        }
        match self.list_remotes() {
            Err(ListError::NotInstalled) => Some("flatpak not installed".into()),
            Err(ListError::Other(_)) => None,
            Ok(remotes) => {
                if key == "fedora-remote" && !remotes.iter().any(|r| r.name == "fedora") {
                    Some("fedora remote not configured".into())
                } else {
                    None
                }
            }
        }
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != FLATPAK_SCHEMA {
            return Err(Error(format!("unsupported flatpak schema: {schema}")));
        }
        let remotes = self.list_remotes().map_err(|err| match err {
            ListError::NotInstalled => Error("flatpak command not found".into()),
            ListError::Other(e) => e,
        })?;

        match key {
            "flathub" => {
                let active = remotes
                    .iter()
                    .any(|r| r.name == "flathub" && r.enabled && !r.filtered);
                Ok(Some(Value::Bool(active)))
            }
            "fedora-remote" => {
                let enabled = remotes.iter().any(|r| r.name == "fedora" && r.enabled);
                Ok(Some(Value::Bool(enabled)))
            }
            _ => Err(Error(format!("unknown flatpak setting: {key}"))),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != FLATPAK_SCHEMA {
            return Err(Error(format!("unsupported flatpak schema: {schema}")));
        }
        let Value::Bool(desired) = value else {
            return Err(Error(format!(
                "flatpak setting {key} requires a boolean value"
            )));
        };

        match (key, *desired) {
            ("flathub", true) => {
                let remotes = self.list_remotes().map_err(|err| match err {
                    ListError::NotInstalled => Error("flatpak command not found".into()),
                    ListError::Other(e) => e,
                })?;
                if !remotes.iter().any(|r| r.name == "flathub") {
                    self.run_modify(&[
                        "remote-add",
                        "--system",
                        "--if-not-exists",
                        "flathub",
                        FLATHUB_REPO_URL,
                    ])?;
                }
                self.run_modify(&[
                    "remote-modify",
                    "--system",
                    "--enable",
                    "--no-filter",
                    "flathub",
                ])?;
            }
            ("flathub", false) => {
                self.run_modify(&["remote-modify", "--system", "--disable", "flathub"])?;
            }
            ("fedora-remote", false) => {
                self.run_modify(&["remote-modify", "--system", "--disable", "fedora"])?;
            }
            ("fedora-remote", true) => {
                self.run_modify(&["remote-modify", "--system", "--enable", "fedora"])?;
            }
            _ => return Err(Error(format!("unknown flatpak setting: {key}"))),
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

/// Parse the output of `flatpak remotes --system --show-disabled --columns=name,options`.
pub fn parse_remotes(output: &str) -> Vec<FlatpakRemote> {
    let mut remotes = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (name, opts_raw) = match line.split_once('\t') {
            Some((n, o)) => (n.trim(), o.trim()),
            None => (trimmed, ""),
        };
        if name.is_empty() {
            continue;
        }
        let mut enabled = true;
        let mut filtered = false;
        for opt in opts_raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match opt {
                "disabled" => enabled = false,
                "filtered" => filtered = true,
                _ => {}
            }
        }
        remotes.push(FlatpakRemote {
            name: name.to_owned(),
            enabled,
            filtered,
        });
    }
    remotes
}

fn looks_like_permission_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("permission denied")
        || lower.contains("not authorized")
        || lower.contains("not allowed")
        || lower.contains("polkit")
        || lower.contains("authentication")
        || lower.contains("must be root")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fedora_and_flathub_remotes() {
        let raw = "fedora\tdisabled,oci\nfedora-testing\tdisabled,oci\nflathub\n";
        assert_eq!(
            parse_remotes(raw),
            vec![
                FlatpakRemote {
                    name: "fedora".into(),
                    enabled: false,
                    filtered: false,
                },
                FlatpakRemote {
                    name: "fedora-testing".into(),
                    enabled: false,
                    filtered: false,
                },
                FlatpakRemote {
                    name: "flathub".into(),
                    enabled: true,
                    filtered: false,
                },
            ]
        );
    }

    #[test]
    fn parses_filtered_and_enabled_remotes() {
        let raw = "fedora\toci\nflathub\tfiltered\n\n";
        assert_eq!(
            parse_remotes(raw),
            vec![
                FlatpakRemote {
                    name: "fedora".into(),
                    enabled: true,
                    filtered: false,
                },
                FlatpakRemote {
                    name: "flathub".into(),
                    enabled: true,
                    filtered: true,
                },
            ]
        );
    }

    #[test]
    fn detects_permission_errors() {
        assert!(looks_like_permission_error("error: Permission denied"));
        assert!(looks_like_permission_error(
            "error: Flatpak system operation ConfigureRemote not allowed for user"
        ));
        assert!(looks_like_permission_error("User is not authorized"));
        assert!(looks_like_permission_error("Polkit authentication failed"));
        assert!(!looks_like_permission_error(
            "error: Remote \"foo\" not found"
        ));
    }
}
