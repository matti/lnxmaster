//! Real Linux sysctl backend: reads live values from `/proc/sys` (no root required) and
//! persists changes to `/etc/sysctl.d/99-lnxmaster.conf` while applying them live to
//! `/proc/sys` (elevating with `sudo` when needed). Each write is read back to verify.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::SYSCTL_SCHEMA;
use crate::value::Value;
use std::borrow::Cow;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_PROC_SYS: &str = "/proc/sys";
const DEFAULT_SYSCTL_D: &str = "/etc/sysctl.d";
const DEFAULT_CONF_NAME: &str = "99-lnxmaster.conf";
const CONF_HEADER: &str = "# Managed by lnxmaster";

#[derive(Debug)]
pub struct Sysctl {
    proc_sys_dir: PathBuf,
    sysctl_d_dir: PathBuf,
    conf_name: String,
    allow_sudo: bool,
}

impl Default for Sysctl {
    fn default() -> Self {
        Self::new()
    }
}

impl Sysctl {
    pub fn new() -> Self {
        Self {
            proc_sys_dir: PathBuf::from(DEFAULT_PROC_SYS),
            sysctl_d_dir: PathBuf::from(DEFAULT_SYSCTL_D),
            conf_name: DEFAULT_CONF_NAME.to_owned(),
            allow_sudo: true,
        }
    }

    /// Creates a backend isolated to `proc_sys_dir` and `sysctl_d_dir`, never touching the
    /// host kernel or `/etc/sysctl.d` and never invoking `sudo`.
    pub fn with_dirs(proc_sys_dir: impl Into<PathBuf>, sysctl_d_dir: impl Into<PathBuf>) -> Self {
        Self {
            proc_sys_dir: proc_sys_dir.into(),
            sysctl_d_dir: sysctl_d_dir.into(),
            conf_name: DEFAULT_CONF_NAME.to_owned(),
            allow_sudo: false,
        }
    }

    pub fn conf_path(&self) -> PathBuf {
        self.sysctl_d_dir.join(&self.conf_name)
    }

    fn proc_path(&self, key: &str) -> Result<PathBuf> {
        Ok(self.proc_sys_dir.join(key_to_rel_path(key)?))
    }

    fn write_direct(
        &self,
        proc_path: &Path,
        conf_path: &Path,
        formatted: &str,
        conf_contents: &str,
    ) -> std::io::Result<()> {
        fs::create_dir_all(&self.sysctl_d_dir)?;
        fs::write(conf_path, conf_contents)?;
        fs::write(proc_path, format!("{formatted}\n"))?;
        Ok(())
    }

    fn write_with_sudo(
        &self,
        proc_path: &Path,
        conf_path: &Path,
        formatted: &str,
        conf_contents: &str,
    ) -> Result<()> {
        // Leave stdin/stdout/stderr inherited so sudo can prompt interactively if needed.
        // Pass values as positional arguments to avoid any shell-quoting issues.
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$5\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && printf '%s\\n' \"$3\" > \"$4\"",
                "_",
            ])
            .arg(&self.sysctl_d_dir)
            .arg(conf_path)
            .arg(formatted)
            .arg(proc_path)
            .arg(conf_contents)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("sudo command not found (run as root to update sysctl settings)".into())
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

impl Prefs for Sysctl {
    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != SYSCTL_SCHEMA {
            return Err(Error(format!("unsupported sysctl schema: {schema}")));
        }
        let path = self.proc_path(key)?;
        let raw = fs::read_to_string(&path)
            .map_err(|err| Error(format!("failed to read {}: {err}", path.display())))?;
        Ok(Some(parse_sysctl_value(&raw)?))
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != SYSCTL_SCHEMA {
            return Err(Error(format!("unsupported sysctl schema: {schema}")));
        }
        let proc_path = self.proc_path(key)?;
        let conf_path = self.conf_path();
        let formatted = format_sysctl_value(value)?;

        let existing = match fs::read_to_string(&conf_path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
            Err(err) => {
                return Err(Error(format!(
                    "failed to read {}: {err}",
                    conf_path.display()
                )));
            }
        };
        let updated = upsert_sysctl_conf(&existing, key, &formatted);

        match self.write_direct(&proc_path, &conf_path, &formatted, &updated) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.write_with_sudo(&proc_path, &conf_path, &formatted, &updated)?;
            }
            Err(err) => {
                return Err(Error(format!("failed to write sysctl {key}: {err}")));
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

/// Convert a dotted sysctl key (e.g. `fs.inotify.max_user_instances`) to a relative path
/// under `/proc/sys`, rejecting invalid or traversal segments.
pub fn key_to_rel_path(key: &str) -> Result<PathBuf> {
    if key.is_empty() {
        return Err(Error("sysctl key cannot be empty".into()));
    }
    let mut path = PathBuf::new();
    for part in key.split('.') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.contains(['/', '\\', '\0'])
            || part.chars().any(char::is_whitespace)
        {
            return Err(Error(format!("invalid sysctl key: {key}")));
        }
        path.push(part);
    }
    Ok(path)
}

/// Parse a value read from `/proc/sys/...`.
pub fn parse_sysctl_value(raw: &str) -> Result<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error("empty sysctl value".into()));
    }
    if let Ok(u) = trimmed.parse::<u64>() {
        return Ok(Value::Uint(u));
    }
    if let Ok(i) = trimmed.parse::<i64>() {
        return Ok(Value::Int(i));
    }
    Ok(Value::Str(Cow::Owned(trimmed.to_owned())))
}

/// Format a value for `/proc/sys` and `/etc/sysctl.d/*.conf`.
pub fn format_sysctl_value(value: &Value) -> Result<String> {
    match value {
        Value::Uint(u) => Ok(u.to_string()),
        Value::Int(i) => Ok(i.to_string()),
        Value::Bool(b) => Ok(if *b { "1" } else { "0" }.into()),
        Value::Str(s) => {
            if s.contains(['\n', '\r', '\0']) {
                return Err(Error("sysctl string value cannot contain newlines".into()));
            }
            Ok(s.to_string())
        }
        Value::Float(_) | Value::StrArray(_) | Value::Unsupported(_) => Err(Error(format!(
            "cannot write {} to sysctl",
            value.type_name()
        ))),
    }
}

/// Update `key = value` in a sysctl.d configuration file's text, preserving comments and other keys.
pub fn upsert_sysctl_conf(existing: &str, key: &str, value: &str) -> String {
    let assignment = format!("{key} = {value}");
    if existing.trim().is_empty() {
        return format!("{CONF_HEADER}\n{assignment}\n");
    }

    let mut out = Vec::new();
    let mut replaced = false;
    for line in existing.lines() {
        let trimmed = line.trim_start();
        let is_match = !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == key);
        if is_match {
            if !replaced {
                out.push(assignment.clone());
                replaced = true;
            }
        } else {
            out.push(line.to_owned());
        }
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
    fn key_to_rel_path_validates_segments() {
        assert_eq!(
            key_to_rel_path("fs.inotify.max_user_instances").unwrap(),
            PathBuf::from("fs/inotify/max_user_instances")
        );
        for bad in ["", ".foo", "foo.", "foo..bar", "fs/inotify", "fs.a b"] {
            assert!(key_to_rel_path(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn parses_and_formats_sysctl_values() {
        assert_eq!(parse_sysctl_value("128\n").unwrap(), Value::Uint(128));
        assert_eq!(parse_sysctl_value("-1\n").unwrap(), Value::Int(-1));
        assert_eq!(
            parse_sysctl_value("cubic\n").unwrap(),
            Value::Str(Cow::Owned("cubic".into()))
        );
        assert!(parse_sysctl_value("   \n").is_err());

        assert_eq!(format_sysctl_value(&Value::Uint(1024)).unwrap(), "1024");
        assert_eq!(format_sysctl_value(&Value::Int(-5)).unwrap(), "-5");
        assert_eq!(format_sysctl_value(&Value::Bool(true)).unwrap(), "1");
        assert_eq!(format_sysctl_value(&Value::Bool(false)).unwrap(), "0");
        assert!(format_sysctl_value(&Value::Float(1.5)).is_err());
    }

    #[test]
    fn upsert_creates_updates_and_preserves_other_lines() {
        let created = upsert_sysctl_conf("", "fs.inotify.max_user_instances", "1024");
        assert_eq!(
            created,
            "# Managed by lnxmaster\nfs.inotify.max_user_instances = 1024\n"
        );

        let appended = upsert_sysctl_conf(&created, "fs.inotify.max_user_watches", "524288");
        assert_eq!(
            appended,
            "# Managed by lnxmaster\nfs.inotify.max_user_instances = 1024\nfs.inotify.max_user_watches = 524288\n"
        );

        let updated = upsert_sysctl_conf(&appended, "fs.inotify.max_user_instances", "2048");
        assert_eq!(
            updated,
            "# Managed by lnxmaster\nfs.inotify.max_user_instances = 2048\nfs.inotify.max_user_watches = 524288\n"
        );

        // Commented lines with the same key are kept untouched.
        let with_comment = "# fs.inotify.max_user_instances = 128\n";
        assert_eq!(
            upsert_sysctl_conf(with_comment, "fs.inotify.max_user_instances", "1024"),
            "# fs.inotify.max_user_instances = 128\nfs.inotify.max_user_instances = 1024\n"
        );
    }
}
