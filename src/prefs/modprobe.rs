//! Real Linux kernel module parameter backend: reads live values from
//! `/sys/module/<module>/parameters/<param>` and persisted config from
//! `/etc/modprobe.d/99-lnxmaster.conf` (no root required), and persists changes to
//! `/etc/modprobe.d/99-lnxmaster.conf` while applying them live to `/sys/module/...`
//! (elevating with `sudo` when needed). Each write is read back to verify.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::MODPROBE_SCHEMA;
use crate::value::Value;
use std::borrow::Cow;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_SYS_MODULE: &str = "/sys/module";
const DEFAULT_MODPROBE_D: &str = "/etc/modprobe.d";
const DEFAULT_CONF_NAME: &str = "99-lnxmaster.conf";
const CONF_HEADER: &str = "# Managed by lnxmaster";

#[derive(Debug)]
pub struct Modprobe {
    sys_module_dir: PathBuf,
    modprobe_d_dir: PathBuf,
    conf_name: String,
    allow_sudo: bool,
}

impl Default for Modprobe {
    fn default() -> Self {
        Self::new()
    }
}

impl Modprobe {
    pub fn new() -> Self {
        Self {
            sys_module_dir: PathBuf::from(DEFAULT_SYS_MODULE),
            modprobe_d_dir: PathBuf::from(DEFAULT_MODPROBE_D),
            conf_name: DEFAULT_CONF_NAME.to_owned(),
            allow_sudo: true,
        }
    }

    /// Creates a backend isolated to `sys_module_dir` and `modprobe_d_dir`, never touching
    /// `/sys/module` or `/etc/modprobe.d` and never invoking `sudo`.
    pub fn with_dirs(
        sys_module_dir: impl Into<PathBuf>,
        modprobe_d_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            sys_module_dir: sys_module_dir.into(),
            modprobe_d_dir: modprobe_d_dir.into(),
            conf_name: DEFAULT_CONF_NAME.to_owned(),
            allow_sudo: false,
        }
    }

    pub fn conf_path(&self) -> PathBuf {
        self.modprobe_d_dir.join(&self.conf_name)
    }

    fn param_path(&self, module: &str, param: &str) -> PathBuf {
        self.sys_module_dir
            .join(module)
            .join("parameters")
            .join(param)
    }

    fn write_direct(
        &self,
        param_path: &Path,
        conf_path: &Path,
        formatted: &str,
        conf_contents: &str,
    ) -> std::io::Result<()> {
        fs::create_dir_all(&self.modprobe_d_dir)?;
        fs::write(conf_path, conf_contents)?;
        fs::write(param_path, format!("{formatted}\n"))?;
        Ok(())
    }

    fn write_with_sudo(
        &self,
        param_path: &Path,
        conf_path: &Path,
        formatted: &str,
        conf_contents: &str,
    ) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$5\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && printf '%s\\n' \"$3\" > \"$4\"",
                "_",
            ])
            .arg(&self.modprobe_d_dir)
            .arg(conf_path)
            .arg(formatted)
            .arg(param_path)
            .arg(conf_contents)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error(
                        "sudo command not found (run as root to update modprobe settings)".into(),
                    )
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

impl Prefs for Modprobe {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != MODPROBE_SCHEMA {
            return None;
        }
        let Ok((module, param)) = split_modprobe_key(key) else {
            return None;
        };
        let path = self.param_path(module, param);
        if !path.exists() {
            return Some(format!("kernel module parameter {key} not present"));
        }
        None
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != MODPROBE_SCHEMA {
            return Err(Error(format!("unsupported modprobe schema: {schema}")));
        }
        let (module, param) = split_modprobe_key(key)?;
        let path = self.param_path(module, param);
        let raw = fs::read_to_string(&path)
            .map_err(|err| Error(format!("failed to read {}: {err}", path.display())))?;
        let live = parse_sysfs_param_value(&raw)?;

        let conf_path = self.conf_path();
        let conf_text = match fs::read_to_string(&conf_path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(Error(format!(
                    "failed to read {}: {err}",
                    conf_path.display()
                )));
            }
        };

        let Some(persisted_raw) = read_conf_option(&conf_text, module, param) else {
            // Live value may be set temporarily, but it is not persisted across reboots yet.
            return Ok(None);
        };
        let persisted = parse_conf_option_value(persisted_raw, &live)?;
        if persisted.satisfies(&live) {
            Ok(Some(live))
        } else {
            // Live value and persisted config disagree; report the persisted value so apply syncs both.
            Ok(Some(persisted))
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != MODPROBE_SCHEMA {
            return Err(Error(format!("unsupported modprobe schema: {schema}")));
        }
        let (module, param) = split_modprobe_key(key)?;
        let param_path = self.param_path(module, param);
        let conf_path = self.conf_path();
        let conf_formatted = format_modprobe_value(value)?;
        let sysfs_formatted = format_sysfs_param_value(value)?;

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
        let updated = upsert_modprobe_conf(&existing, module, param, &conf_formatted);

        match self.write_direct(&param_path, &conf_path, &sysfs_formatted, &updated) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.write_with_sudo(&param_path, &conf_path, &sysfs_formatted, &updated)?;
            }
            Err(err) => {
                return Err(Error(format!("failed to write modprobe {key}: {err}")));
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

/// Split `<module>.<param>` (for example `kvm.ignore_msrs`) and validate both segments.
pub fn split_modprobe_key(key: &str) -> Result<(&str, &str)> {
    let Some((module, param)) = key.split_once('.') else {
        return Err(Error(format!(
            "invalid modprobe key '{key}': expected '<module>.<param>'"
        )));
    };
    if param.contains('.') || !is_safe_segment(module) || !is_safe_segment(param) {
        return Err(Error(format!("invalid modprobe key: {key}")));
    }
    Ok((module, param))
}

fn is_safe_segment(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && !part.contains(['/', '\\', '\0'])
        && !part.chars().any(char::is_whitespace)
}

/// Parse a live parameter value from `/sys/module/<module>/parameters/<param>`.
/// Linux boolean module parameters render as `Y` / `N`.
pub fn parse_sysfs_param_value(raw: &str) -> Result<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error("empty kernel module parameter value".into()));
    }
    match trimmed {
        "Y" | "y" => Ok(Value::Bool(true)),
        "N" | "n" => Ok(Value::Bool(false)),
        _ => {
            if let Ok(u) = trimmed.parse::<u64>() {
                Ok(Value::Uint(u))
            } else if let Ok(i) = trimmed.parse::<i64>() {
                Ok(Value::Int(i))
            } else {
                Ok(Value::Str(Cow::Owned(trimmed.to_owned())))
            }
        }
    }
}

fn parse_conf_option_value(raw: &str, live_hint: &Value) -> Result<Value> {
    let trimmed = raw.trim();
    if matches!(live_hint, Value::Bool(_)) {
        return match trimmed {
            "1" | "Y" | "y" | "true" => Ok(Value::Bool(true)),
            "0" | "N" | "n" | "false" => Ok(Value::Bool(false)),
            other => Err(Error(format!(
                "invalid boolean modprobe option value: {other}"
            ))),
        };
    }
    parse_sysfs_param_value(trimmed)
}

/// Format a value for `/etc/modprobe.d/*.conf`.
pub fn format_modprobe_value(value: &Value) -> Result<String> {
    match value {
        Value::Bool(b) => Ok(if *b { "1" } else { "0" }.into()),
        Value::Uint(u) => Ok(u.to_string()),
        Value::Int(i) => Ok(i.to_string()),
        Value::Str(s) => {
            if s.contains(['\n', '\r', '\0']) || s.chars().any(char::is_whitespace) {
                return Err(Error(
                    "modprobe string value cannot contain whitespace or newlines".into(),
                ));
            }
            Ok(s.to_string())
        }
        Value::Float(_) | Value::StrArray(_) | Value::Unsupported(_) => Err(Error(format!(
            "cannot write {} to modprobe",
            value.type_name()
        ))),
    }
}

/// Format a value for live writes to `/sys/module/<module>/parameters/<param>`.
/// Uses `Y`/`N` for booleans (accepted by Linux `param_set_bool` and matching sysfs readback).
pub fn format_sysfs_param_value(value: &Value) -> Result<String> {
    match value {
        Value::Bool(b) => Ok(if *b { "Y" } else { "N" }.into()),
        _ => format_modprobe_value(value),
    }
}

/// Reads the last configured value for `options <module> ... <param>=<val>` in a modprobe.d file.
pub fn read_conf_option<'a>(text: &'a str, module: &str, param: &str) -> Option<&'a str> {
    let mut found = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if parts.next() != Some("options") || parts.next() != Some(module) {
            continue;
        }
        for tok in parts {
            if let Some((k, v)) = tok.split_once('=')
                && k == param
            {
                found = Some(v);
            }
        }
    }
    found
}

/// Update `options <module> <param>=<value>` in a modprobe.d file, preserving comments and
/// other module options.
pub fn upsert_modprobe_conf(existing: &str, module: &str, param: &str, value: &str) -> String {
    let assignment = format!("options {module} {param}={value}");
    if existing.trim().is_empty() {
        return format!("{CONF_HEADER}\n{assignment}\n");
    }

    let mut out = Vec::new();
    let mut replaced = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        let matches_single_option = !trimmed.starts_with('#') && {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            parts.len() == 3
                && parts[0] == "options"
                && parts[1] == module
                && parts[2].split_once('=').is_some_and(|(k, _)| k == param)
        };
        if matches_single_option {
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
    let mut text = out.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_validates_modprobe_keys() {
        assert_eq!(
            split_modprobe_key("kvm.ignore_msrs").unwrap(),
            ("kvm", "ignore_msrs")
        );
        assert!(split_modprobe_key("kvm").is_err());
        assert!(split_modprobe_key("kvm.a.b").is_err());
        assert!(split_modprobe_key("../etc.passwd").is_err());
        assert!(split_modprobe_key("kvm.bad param").is_err());
    }

    #[test]
    fn parses_sysfs_booleans_and_numbers() {
        assert_eq!(parse_sysfs_param_value("Y\n").unwrap(), Value::Bool(true));
        assert_eq!(parse_sysfs_param_value("N\n").unwrap(), Value::Bool(false));
        assert_eq!(parse_sysfs_param_value("42\n").unwrap(), Value::Uint(42));
        assert_eq!(parse_sysfs_param_value("-1\n").unwrap(), Value::Int(-1));
    }

    #[test]
    fn upserts_and_reads_modprobe_conf() {
        let created = upsert_modprobe_conf("", "kvm", "ignore_msrs", "1");
        assert_eq!(
            created,
            "# Managed by lnxmaster\noptions kvm ignore_msrs=1\n"
        );
        assert_eq!(read_conf_option(&created, "kvm", "ignore_msrs"), Some("1"));

        let added = upsert_modprobe_conf(&created, "kvm", "report_ignored_msrs", "0");
        assert_eq!(
            added,
            "# Managed by lnxmaster\noptions kvm ignore_msrs=1\noptions kvm report_ignored_msrs=0\n"
        );
        assert_eq!(read_conf_option(&added, "kvm", "ignore_msrs"), Some("1"));
        assert_eq!(
            read_conf_option(&added, "kvm", "report_ignored_msrs"),
            Some("0")
        );

        let updated = upsert_modprobe_conf(&added, "kvm", "ignore_msrs", "0");
        assert_eq!(
            updated,
            "# Managed by lnxmaster\noptions kvm ignore_msrs=0\noptions kvm report_ignored_msrs=0\n"
        );
        assert_eq!(read_conf_option(&updated, "kvm", "ignore_msrs"), Some("0"));
    }
}
