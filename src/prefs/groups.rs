//! Real user-group backend: manages supplementary Linux group membership via `/etc/group`
//! (read-only) and `usermod -aG` (falling back to `sudo` when root is required).

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::{GROUPS_SCHEMA, SETTINGS};
use crate::value::Value;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_GROUP_FILE: &str = "/etc/group";
const USERMOD_FALLBACK: &str = "/usr/sbin/usermod";

#[derive(Debug)]
pub struct Groups {
    group_file: PathBuf,
    username: Option<String>,
    usermod_bin: PathBuf,
    allow_sudo: bool,
}

impl Default for Groups {
    fn default() -> Self {
        Self::new()
    }
}

impl Groups {
    pub fn new() -> Self {
        let usermod_bin = resolve_usermod_bin();
        Self {
            group_file: PathBuf::from(DEFAULT_GROUP_FILE),
            username: detect_current_user(),
            usermod_bin,
            allow_sudo: true,
        }
    }

    /// Creates a backend isolated to a synthetic `/etc/group` file, username, and mock `usermod`
    /// binary, never touching host `/etc/group` or invoking `sudo`.
    pub fn with_test_env(
        group_file: impl Into<PathBuf>,
        username: impl Into<String>,
        usermod_bin: impl Into<PathBuf>,
    ) -> Self {
        let user = username.into();
        Self {
            group_file: group_file.into(),
            username: if user.is_empty() { None } else { Some(user) },
            usermod_bin: usermod_bin.into(),
            allow_sudo: false,
        }
    }

    pub fn group_file(&self) -> &Path {
        &self.group_file
    }

    fn has_usermod(&self) -> bool {
        binary_exists(&self.usermod_bin, "--help")
    }

    fn active_user(&self) -> Option<&str> {
        self.username
            .as_deref()
            .filter(|u| !u.is_empty() && *u != "root")
    }

    fn read_group_file(&self) -> Result<String> {
        fs::read_to_string(&self.group_file).map_err(|err| {
            Error(format!(
                "failed to read {}: {err}",
                self.group_file.display()
            ))
        })
    }

    fn add_user_to_group(&self, group: &str, user: &str) -> Result<()> {
        let output = Command::new(&self.usermod_bin)
            .args(["-aG", group, user])
            .output()
            .map_err(|err| {
                Error(format!(
                    "failed to run {}: {err}",
                    self.usermod_bin.display()
                ))
            })?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            let status = Command::new("sudo")
                .arg("--")
                .arg(&self.usermod_bin)
                .args(["-aG", group, user])
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| {
                    if err.kind() == ErrorKind::NotFound {
                        Error(format!(
                            "sudo command not found (run as root to add {user} to group {group})"
                        ))
                    } else {
                        Error(format!("failed to run sudo usermod: {err}"))
                    }
                })?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!(
                "sudo usermod -aG {group} {user} exited with {status}"
            )));
        }
        if stderr.is_empty() {
            Err(Error(format!(
                "usermod -aG {group} {user} exited with {}",
                output.status
            )))
        } else {
            Err(Error(stderr))
        }
    }
}

impl Prefs for Groups {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != GROUPS_SCHEMA {
            return None;
        }
        if !is_known_group_key(key) {
            return None;
        }
        if self.active_user().is_none() {
            return Some("skipped for root or unknown user".into());
        }
        if !self.has_usermod() {
            return Some("usermod is not installed".into());
        }
        match self.read_group_file() {
            Ok(contents) => {
                if parse_group_members(&contents, key).is_none() {
                    return Some(format!(
                        "group '{key}' does not exist in {}",
                        self.group_file.display()
                    ));
                }
            }
            Err(_) => {
                return Some(format!("{} is not readable", self.group_file.display()));
            }
        }
        None
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != GROUPS_SCHEMA {
            return Err(Error(format!("unsupported groups schema: {schema}")));
        }
        if !is_known_group_key(key) {
            return Err(Error(format!("unsupported groups key: {key}")));
        }
        let user = self
            .active_user()
            .ok_or_else(|| Error("cannot determine non-root username".into()))?;
        let contents = self.read_group_file()?;
        match parse_group_members(&contents, key) {
            Some(members) => Ok(Some(Value::Bool(members.contains(&user)))),
            None => Ok(None),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != GROUPS_SCHEMA {
            return Err(Error(format!("unsupported groups schema: {schema}")));
        }
        if !is_known_group_key(key) {
            return Err(Error(format!("unsupported groups key: {key}")));
        }
        let Value::Bool(true) = value else {
            return Err(Error(format!(
                "groups {key} only supports Bool(true), got {value}"
            )));
        };
        let user = self
            .active_user()
            .ok_or_else(|| Error("cannot determine non-root username".into()))?
            .to_owned();
        self.add_user_to_group(key, &user)
    }
}

fn is_known_group_key(key: &str) -> bool {
    SETTINGS
        .iter()
        .any(|s| s.schema == GROUPS_SCHEMA && s.key == key)
}

fn resolve_usermod_bin() -> PathBuf {
    let default = PathBuf::from("usermod");
    if binary_exists(&default, "--help") {
        return default;
    }
    let fallback = PathBuf::from(USERMOD_FALLBACK);
    if binary_exists(&fallback, "--help") {
        return fallback;
    }
    default
}

fn detect_current_user() -> Option<String> {
    if let Ok(sudo_user) = env::var("SUDO_USER")
        && !sudo_user.is_empty()
        && sudo_user != "root"
    {
        return Some(sudo_user);
    }
    if let Ok(user) = env::var("USER")
        && !user.is_empty()
    {
        return Some(user);
    }
    let out = Command::new("id").arg("-un").output().ok()?;
    if out.status.success() {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

fn binary_exists(bin: &Path, arg: &str) -> bool {
    Command::new(bin)
        .arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

fn looks_like_permission_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("permission denied")
        || lower.contains("cannot lock")
        || lower.contains("must be root")
        || lower.contains("only root")
        || lower.contains("not authorized")
}

/// Parses an `/etc/group` file and returns the member list for `group`, or `None` if absent.
pub(crate) fn parse_group_members<'a>(contents: &'a str, group: &str) -> Option<Vec<&'a str>> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut fields = trimmed.splitn(4, ':');
        let name = fields.next()?;
        let _pass = fields.next()?;
        let _gid = fields.next()?;
        let members_str = fields.next().unwrap_or("");
        if name == group {
            let members = members_str
                .split(',')
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .collect();
            return Some(members);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_GROUP: &str = "\
root:x:0:
wheel:x:10:mpa
audio:x:63:alice,mpa
video:x:39:
";

    #[test]
    fn parses_group_members_present_empty_and_missing() {
        assert_eq!(
            parse_group_members(SAMPLE_GROUP, "audio"),
            Some(vec!["alice", "mpa"])
        );
        assert_eq!(parse_group_members(SAMPLE_GROUP, "video"), Some(vec![]));
        assert_eq!(parse_group_members(SAMPLE_GROUP, "nonexistent"), None);
    }

    #[test]
    fn permission_error_detector_matches_usermod_messages() {
        assert!(looks_like_permission_error(
            "usermod: Permission denied.\nusermod: cannot lock /etc/passwd; try again later."
        ));
        assert!(looks_like_permission_error(
            "usermod: only root can run this"
        ));
        assert!(!looks_like_permission_error(
            "usermod: group 'foo' does not exist"
        ));
    }
}
