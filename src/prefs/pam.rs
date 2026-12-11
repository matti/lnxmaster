//! Real PAM backend: configures `/etc/pam.d/sudo` so successful fingerprint authentication via
//! `pam_fprintd.so` prints `ok` to the user terminal before running the command, while failed or
//! unavailable fingerprint verification falls back to `password-auth`. Reads need no root; writes
//! fall back to `sudo` when permission is required.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::PAM_SCHEMA;
use crate::value::Value;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

const DEFAULT_PAM_DIR: &str = "/etc/pam.d";
const DEFAULT_SECURITY_DIRS: &[&str] = &[
    "/usr/lib64/security",
    "/lib64/security",
    "/usr/lib/security",
    "/lib/security",
    "/lib/x86_64-linux-gnu/security",
    "/lib/aarch64-linux-gnu/security",
];
const DEFAULT_ECHO_BIN: &str = "/usr/bin/echo";
const REQUIRED_PAM_MODULES: &[&str] = &["pam_fprintd.so", "pam_exec.so", "pam_permit.so"];
const KEY_SUDO_FINGERPRINT_OK: &str = "sudo-fingerprint-ok";

#[derive(Debug)]
pub struct Pam {
    pam_dir: PathBuf,
    security_dirs: Vec<PathBuf>,
    echo_bin: PathBuf,
    allow_sudo: bool,
}

impl Default for Pam {
    fn default() -> Self {
        Self::new()
    }
}

impl Pam {
    pub fn new() -> Self {
        Self {
            pam_dir: PathBuf::from(DEFAULT_PAM_DIR),
            security_dirs: DEFAULT_SECURITY_DIRS.iter().map(PathBuf::from).collect(),
            echo_bin: PathBuf::from(DEFAULT_ECHO_BIN),
            allow_sudo: true,
        }
    }

    /// Creates a backend isolated to synthetic PAM config, security module, and `echo` paths,
    /// never touching host `/etc/pam.d` or invoking `sudo`.
    pub fn with_test_env(
        pam_dir: impl Into<PathBuf>,
        security_dirs: Vec<PathBuf>,
        echo_bin: impl Into<PathBuf>,
    ) -> Self {
        Self {
            pam_dir: pam_dir.into(),
            security_dirs,
            echo_bin: echo_bin.into(),
            allow_sudo: false,
        }
    }

    fn has_module(&self, module: &str) -> bool {
        self.security_dirs
            .iter()
            .any(|dir| dir.join(module).is_file())
    }

    fn echo_bin_str(&self) -> Result<&str> {
        let s = self
            .echo_bin
            .to_str()
            .ok_or_else(|| Error("echo binary path is not valid UTF-8".into()))?;
        validate_echo_path(s)?;
        Ok(s)
    }

    fn write_sudo_config(&self, sudo_path: &Path, contents: &str) -> Result<()> {
        match write_file_atomic(sudo_path, contents) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.write_with_sudo(sudo_path, contents)
            }
            Err(err) => Err(Error(format!(
                "failed to write {}: {err}",
                sudo_path.display()
            ))),
        }
    }

    fn write_with_sudo(&self, sudo_path: &Path, contents: &str) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "umask 022 && tmp=$(mktemp \"$1.XXXXXX\") && trap 'rm -f \"$tmp\"' EXIT && printf '%s' \"$2\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$1\" && trap - EXIT && (restorecon \"$1\" 2>/dev/null || true)",
                "_",
            ])
            .arg(sudo_path)
            .arg(contents)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("sudo command not found (run as root to update PAM sudo config)".into())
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

impl Prefs for Pam {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != PAM_SCHEMA || key != KEY_SUDO_FINGERPRINT_OK {
            return None;
        }
        let sudo_path = self.pam_dir.join("sudo");
        if !sudo_path.is_file() {
            return Some("PAM sudo config not found".into());
        }
        if !self.pam_dir.join("password-auth").is_file() {
            return Some("PAM password-auth stack not found".into());
        }
        for module in REQUIRED_PAM_MODULES {
            if !self.has_module(module) {
                return Some(format!("{module} not installed"));
            }
        }
        if !self.echo_bin.is_file() {
            return Some("echo binary not found".into());
        }
        let Ok(echo_bin) = self.echo_bin_str() else {
            return Some("echo binary path is invalid".into());
        };
        if let Ok(sudo_contents) = fs::read_to_string(&sudo_path) {
            let enabled = has_sudo_fingerprint_ok(&sudo_contents, echo_bin);
            if !enabled {
                let sys_auth = fs::read_to_string(self.pam_dir.join("system-auth"))
                    .ok()
                    .is_some_and(|text| system_auth_uses_fprintd(&text));
                if !sys_auth {
                    return Some("fingerprint authentication not enabled in PAM".into());
                }
                if !is_default_sudo_auth_stack(&sudo_contents) {
                    return Some("PAM sudo config has custom auth rules".into());
                }
            }
        }
        None
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != PAM_SCHEMA {
            return Err(Error(format!("unsupported pam schema: {schema}")));
        }
        if key != KEY_SUDO_FINGERPRINT_OK {
            return Err(Error(format!("unsupported pam key: {key}")));
        }
        let echo_bin = self.echo_bin_str()?;
        let sudo_path = self.pam_dir.join("sudo");
        let contents = fs::read_to_string(&sudo_path)
            .map_err(|err| Error(format!("failed to read {}: {err}", sudo_path.display())))?;
        Ok(Some(Value::Bool(has_sudo_fingerprint_ok(
            &contents, echo_bin,
        ))))
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != PAM_SCHEMA {
            return Err(Error(format!("unsupported pam schema: {schema}")));
        }
        let enable = match (key, value) {
            (KEY_SUDO_FINGERPRINT_OK, Value::Bool(enable)) => *enable,
            (other, val) => {
                return Err(Error(format!("unsupported pam write {other} = {val}")));
            }
        };
        let echo_bin = self.echo_bin_str()?.to_owned();
        let sudo_path = self.pam_dir.join("sudo");
        let existing = fs::read_to_string(&sudo_path)
            .map_err(|err| Error(format!("failed to read {}: {err}", sudo_path.display())))?;
        let updated = if enable {
            enable_sudo_fingerprint_ok(&existing, &echo_bin)?
        } else {
            disable_sudo_fingerprint_ok(&existing, &echo_bin)?
        };
        if updated != existing {
            self.write_sudo_config(&sudo_path, &updated)?;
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

fn validate_echo_path(path: &str) -> Result<()> {
    if path.is_empty()
        || path
            .chars()
            .any(|c| c.is_ascii_whitespace() || c.is_ascii_control())
    {
        return Err(Error(format!("invalid echo binary path: {path:?}")));
    }
    Ok(())
}

fn write_file_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(ErrorKind::InvalidInput, "PAM sudo path has no parent")
    })?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("sudo");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{name}.lnxmaster.{}.{}", std::process::id(), seq));
    if let Err(err) = fs::write(&tmp_path, contents) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn is_auth_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }
    matches!(
        trimmed.split_ascii_whitespace().next(),
        Some("auth" | "-auth")
    )
}

/// Returns true when any active `auth`/`-auth` rule in `contents` invokes `pam_fprintd.so`.
pub fn system_auth_uses_fprintd(contents: &str) -> bool {
    contents.lines().any(|line| {
        if !is_auth_line(line) {
            return false;
        }
        line.split_ascii_whitespace()
            .any(|tok| tok == "pam_fprintd.so" || tok.ends_with("/pam_fprintd.so"))
    })
}

/// Extracts tokenized `auth` / `-auth` lines from a PAM stack file.
pub fn auth_lines(contents: &str) -> Vec<Vec<&str>> {
    contents
        .lines()
        .filter(|line| is_auth_line(line))
        .map(|line| line.split_ascii_whitespace().collect())
        .collect()
}

/// Returns true when `contents` already has the exact managed `sudo` fingerprint-ok `auth` stack.
pub fn has_sudo_fingerprint_ok(contents: &str, echo_bin: &str) -> bool {
    let lines = auth_lines(contents);
    lines.len() == 6
        && lines[0] == ["auth", "required", "pam_env.so"]
        && lines[1] == ["auth", "required", "pam_faildelay.so", "delay=2000000"]
        && lines[2] == ["-auth", "[success=ok", "default=2]", "pam_fprintd.so"]
        && lines[3]
            == [
                "auth",
                "optional",
                "pam_exec.so",
                "quiet",
                "stdout",
                echo_bin,
                "ok",
            ]
        && lines[4] == ["auth", "sufficient", "pam_permit.so"]
        && lines[5] == ["auth", "include", "password-auth"]
}

/// Returns true when `contents` has Fedora's default single-line `auth include system-auth` stack.
pub fn is_default_sudo_auth_stack(contents: &str) -> bool {
    let lines = auth_lines(contents);
    lines.len() == 1 && lines[0] == ["auth", "include", "system-auth"]
}

/// Rewrites Fedora's default `auth include system-auth` stack in `/etc/pam.d/sudo` to print `ok`
/// after successful `pam_fprintd.so` verification, falling back to `password-auth` on failure.
pub fn enable_sudo_fingerprint_ok(contents: &str, echo_bin: &str) -> Result<String> {
    validate_echo_path(echo_bin)?;
    if has_sudo_fingerprint_ok(contents, echo_bin) {
        return Ok(contents.to_owned());
    }
    if !is_default_sudo_auth_stack(contents) {
        return Err(Error("PAM sudo config has an unexpected auth stack".into()));
    }

    let replacement = [
        "auth       required               pam_env.so".to_owned(),
        "auth       required               pam_faildelay.so delay=2000000".to_owned(),
        "-auth      [success=ok default=2] pam_fprintd.so".to_owned(),
        format!("auth       optional               pam_exec.so quiet stdout {echo_bin} ok"),
        "auth       sufficient             pam_permit.so".to_owned(),
        "auth       include                password-auth".to_owned(),
    ];

    let mut out = Vec::new();
    let mut inserted = false;
    for line in contents.lines() {
        if is_auth_line(line) {
            if !inserted {
                out.extend(replacement.iter().cloned());
                inserted = true;
            }
            continue;
        }
        out.push(line.to_owned());
    }

    let mut result = out.join("\n");
    result.push('\n');
    Ok(result)
}

/// Restores `/etc/pam.d/sudo` from the managed fingerprint-ok `auth` stack back to
/// `auth       include      system-auth`.
pub fn disable_sudo_fingerprint_ok(contents: &str, echo_bin: &str) -> Result<String> {
    validate_echo_path(echo_bin)?;
    if is_default_sudo_auth_stack(contents) {
        return Ok(contents.to_owned());
    }
    if !has_sudo_fingerprint_ok(contents, echo_bin) {
        return Err(Error("PAM sudo config has an unexpected auth stack".into()));
    }

    let mut out = Vec::new();
    let mut inserted = false;
    for line in contents.lines() {
        if is_auth_line(line) {
            if !inserted {
                out.push("auth       include      system-auth".to_owned());
                inserted = true;
            }
            continue;
        }
        out.push(line.to_owned());
    }

    let mut result = out.join("\n");
    result.push('\n');
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT_SUDO: &str = "\
#%PAM-1.0
auth       include      system-auth
account    include      system-auth
password   include      system-auth
session    optional     pam_keyinit.so revoke
session    required     pam_limits.so
session    include      system-auth
";

    #[test]
    fn system_auth_detects_fprintd() {
        assert!(system_auth_uses_fprintd(
            "# comment\nauth sufficient pam_fprintd.so\nauth sufficient pam_unix.so\n"
        ));
        assert!(system_auth_uses_fprintd(
            "-auth required /usr/lib64/security/pam_fprintd.so\n"
        ));
        assert!(!system_auth_uses_fprintd(
            "# auth sufficient pam_fprintd.so\nauth sufficient pam_unix.so\n"
        ));
    }

    #[test]
    fn enable_and_disable_round_trip_and_idempotency() {
        assert!(is_default_sudo_auth_stack(DEFAULT_SUDO));
        assert!(!has_sudo_fingerprint_ok(DEFAULT_SUDO, "/usr/bin/echo"));

        let enabled = enable_sudo_fingerprint_ok(DEFAULT_SUDO, "/usr/bin/echo").unwrap();
        assert!(has_sudo_fingerprint_ok(&enabled, "/usr/bin/echo"));
        assert!(!is_default_sudo_auth_stack(&enabled));
        assert_eq!(
            enabled,
            "\
#%PAM-1.0
auth       required               pam_env.so
auth       required               pam_faildelay.so delay=2000000
-auth      [success=ok default=2] pam_fprintd.so
auth       optional               pam_exec.so quiet stdout /usr/bin/echo ok
auth       sufficient             pam_permit.so
auth       include                password-auth
account    include      system-auth
password   include      system-auth
session    optional     pam_keyinit.so revoke
session    required     pam_limits.so
session    include      system-auth
"
        );

        let enabled_again = enable_sudo_fingerprint_ok(&enabled, "/usr/bin/echo").unwrap();
        assert_eq!(enabled_again, enabled);

        let disabled = disable_sudo_fingerprint_ok(&enabled, "/usr/bin/echo").unwrap();
        assert_eq!(disabled, DEFAULT_SUDO);
        assert!(is_default_sudo_auth_stack(&disabled));

        let disabled_again = disable_sudo_fingerprint_ok(&disabled, "/usr/bin/echo").unwrap();
        assert_eq!(disabled_again, DEFAULT_SUDO);
    }

    #[test]
    fn rejects_unexpected_custom_auth_stack() {
        let custom = "\
#%PAM-1.0
auth       sufficient   pam_u2f.so
auth       include      system-auth
account    include      system-auth
";
        assert!(!is_default_sudo_auth_stack(custom));
        assert!(!has_sudo_fingerprint_ok(custom, "/usr/bin/echo"));
        assert!(enable_sudo_fingerprint_ok(custom, "/usr/bin/echo").is_err());
        assert!(disable_sudo_fingerprint_ok(custom, "/usr/bin/echo").is_err());
    }
}
