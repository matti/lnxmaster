//! Local Unix mail backend: installs `s-nail` (`mail`) and `opensmtpd`, configures socket-only
//! local delivery to `~/Maildir/INBOX` without opening any network listening ports, aliases
//! `root` mail to the active user in `/etc/aliases`, and installs an Oh My Zsh custom script that
//! prints inbox headers when opening an interactive terminal.

use super::Prefs;
use super::fedora_codecs::{is_root_from_status, parse_os_release};
use crate::error::{Error, Result};
use crate::settings::LOCAL_MAIL_SCHEMA;
use crate::value::Value;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

const DEFAULT_OS_RELEASE: &str = "/etc/os-release";
const DEFAULT_OSTREE_MARKER: &str = "/run/ostree-booted";
const DEFAULT_SMTPD_CONF: &str = "/etc/opensmtpd/smtpd.conf";
const DEFAULT_OPENSMTPD_DROPIN: &str = "/etc/systemd/system/opensmtpd.service.d/99-lnxmaster.conf";
const DEFAULT_ALIASES_PATH: &str = "/etc/aliases";
const SMTPD_FALLBACK: &str = "/usr/sbin/smtpd";
const OPENSMTPD_UNIT: &str = "opensmtpd.service";
const ZSH_MAIL_FILE: &str = "99-lnxmaster-mail.zsh";

const KEY_PACKAGES: &str = "packages";
const KEY_OPENSMTPD_LOCAL_ONLY: &str = "opensmtpd-local-only";
const KEY_ZSH_INBOX_BANNER: &str = "zsh-inbox-banner";

const LOCAL_MAIL_PACKAGES: &[&str] = &["s-nail", "opensmtpd"];

pub const SMTPD_CONF_CONTENTS: &str = "\
# Managed by lnxmaster
table aliases file:/etc/aliases

action \"local\" maildir \"~/Maildir/INBOX\" alias <aliases>

match from local for local action \"local\"
";

pub const OPENSMTPD_DROPIN_CONTENTS: &str = "\
# Managed by lnxmaster
[Service]
ProtectHome=false
ReadWritePaths=-/home
";

pub const ZSH_INBOX_BANNER_CONTENTS: &str = "\
# Managed by lnxmaster
export MAIL=\"$HOME/Maildir/INBOX\"
if [[ -o interactive && -d \"$MAIL\" ]] && (( $+commands[mail] )); then
  () {
    local -a msgs=(\"$MAIL\"/{new,cur}/*(N.[1]))
    (( $#msgs )) && mail -H 2>/dev/null
  }
fi
";

#[derive(Debug)]
pub struct LocalMail {
    os_release_path: PathBuf,
    ostree_marker_path: PathBuf,
    rpm_bin: PathBuf,
    dnf_bin: PathBuf,
    smtpd_bin: PathBuf,
    systemctl_bin: PathBuf,
    smtpd_conf_path: PathBuf,
    opensmtpd_dropin_path: PathBuf,
    aliases_path: PathBuf,
    zsh_custom_dir: PathBuf,
    maildir_inbox_path: PathBuf,
    username: Option<String>,
    allow_sudo: bool,
}

impl Default for LocalMail {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalMail {
    pub fn new() -> Self {
        Self {
            os_release_path: PathBuf::from(DEFAULT_OS_RELEASE),
            ostree_marker_path: PathBuf::from(DEFAULT_OSTREE_MARKER),
            rpm_bin: PathBuf::from("rpm"),
            dnf_bin: PathBuf::from("dnf"),
            smtpd_bin: resolve_smtpd_bin(),
            systemctl_bin: PathBuf::from("systemctl"),
            smtpd_conf_path: PathBuf::from(DEFAULT_SMTPD_CONF),
            opensmtpd_dropin_path: PathBuf::from(DEFAULT_OPENSMTPD_DROPIN),
            aliases_path: PathBuf::from(DEFAULT_ALIASES_PATH),
            zsh_custom_dir: detect_zsh_custom_dir(),
            maildir_inbox_path: detect_maildir_inbox_path(),
            username: detect_current_user(),
            allow_sudo: true,
        }
    }

    /// Creates an isolated backend pointing to synthetic paths, directories, and mock binaries,
    /// never touching the host OS or invoking `sudo`.
    #[allow(clippy::too_many_arguments)]
    pub fn with_test_env(
        os_release_path: impl Into<PathBuf>,
        ostree_marker_path: impl Into<PathBuf>,
        rpm_bin: impl Into<PathBuf>,
        dnf_bin: impl Into<PathBuf>,
        smtpd_bin: impl Into<PathBuf>,
        systemctl_bin: impl Into<PathBuf>,
        smtpd_conf_path: impl Into<PathBuf>,
        aliases_path: impl Into<PathBuf>,
        zsh_custom_dir: impl Into<PathBuf>,
        maildir_inbox_path: impl Into<PathBuf>,
        username: impl Into<String>,
    ) -> Self {
        let user = username.into();
        let smtpd_conf_path = smtpd_conf_path.into();
        let opensmtpd_dropin_path = smtpd_conf_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("opensmtpd.service.d/99-lnxmaster.conf");
        Self {
            os_release_path: os_release_path.into(),
            ostree_marker_path: ostree_marker_path.into(),
            rpm_bin: rpm_bin.into(),
            dnf_bin: dnf_bin.into(),
            smtpd_bin: smtpd_bin.into(),
            systemctl_bin: systemctl_bin.into(),
            smtpd_conf_path,
            opensmtpd_dropin_path,
            aliases_path: aliases_path.into(),
            zsh_custom_dir: zsh_custom_dir.into(),
            maildir_inbox_path: maildir_inbox_path.into(),
            username: if user.is_empty() { None } else { Some(user) },
            allow_sudo: false,
        }
    }

    pub fn smtpd_conf_path(&self) -> &Path {
        &self.smtpd_conf_path
    }

    pub fn opensmtpd_dropin_path(&self) -> &Path {
        &self.opensmtpd_dropin_path
    }

    pub fn aliases_path(&self) -> &Path {
        &self.aliases_path
    }

    pub fn zsh_banner_path(&self) -> PathBuf {
        self.zsh_custom_dir.join(ZSH_MAIL_FILE)
    }

    pub fn maildir_inbox_path(&self) -> &Path {
        &self.maildir_inbox_path
    }

    fn active_user(&self) -> Option<&str> {
        self.username.as_deref().filter(|u| is_valid_username(u))
    }

    fn read_os_release(&self) -> Option<super::fedora_codecs::OsRelease> {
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
                        Error("sudo command not found (run as root to install local mail)".into())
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

    fn service_query(&self, subcmd: &str) -> Result<String> {
        let output = Command::new(&self.systemctl_bin)
            .args([subcmd, OPENSMTPD_UNIT])
            .output()
            .map_err(|err| Error(format!("failed to run systemctl: {err}")))?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    fn validate_smtpd_conf(&self) -> Result<()> {
        let output = Command::new(&self.smtpd_bin)
            .arg("-n")
            .arg("-f")
            .arg(&self.smtpd_conf_path)
            .output()
            .map_err(|err| Error(format!("failed to run {}: {err}", self.smtpd_bin.display())))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if stderr.is_empty() {
            Err(Error(format!("smtpd -n exited with {}", output.status)))
        } else {
            Err(Error(stderr))
        }
    }

    fn run_systemctl_modify(&self, args: &[&str]) -> Result<()> {
        let output = Command::new(&self.systemctl_bin)
            .args(args)
            .output()
            .map_err(|err| Error(format!("failed to run systemctl: {err}")))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            let status = Command::new("sudo")
                .arg("--")
                .arg(&self.systemctl_bin)
                .args(args)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| {
                    if err.kind() == ErrorKind::NotFound {
                        Error("sudo command not found (run as root to manage opensmtpd)".into())
                    } else {
                        Error(format!("failed to run sudo systemctl: {err}"))
                    }
                })?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!("sudo systemctl exited with {status}")));
        }
        if stderr.is_empty() {
            Err(Error(format!(
                "systemctl {} exited with {}",
                args.join(" "),
                output.status
            )))
        } else {
            Err(Error(stderr))
        }
    }

    fn write_opensmtpd_and_restart(&self, aliases_contents: &str) -> Result<()> {
        match self.write_opensmtpd_direct(aliases_contents) {
            Ok(()) => {
                self.validate_smtpd_conf()?;
                self.run_systemctl_modify(&["daemon-reload"])?;
                self.run_systemctl_modify(&["enable", OPENSMTPD_UNIT])?;
                self.run_systemctl_modify(&["restart", OPENSMTPD_UNIT])
            }
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.write_opensmtpd_with_sudo(aliases_contents)
            }
            Err(err) => Err(Error(format!("failed to write opensmtpd config: {err}"))),
        }
    }

    fn write_opensmtpd_direct(&self, aliases_contents: &str) -> std::io::Result<()> {
        if let Some(parent) = self.smtpd_conf_path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_file_atomic(&self.smtpd_conf_path, SMTPD_CONF_CONTENTS)?;
        if let Some(parent) = self.opensmtpd_dropin_path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_file_atomic(&self.opensmtpd_dropin_path, OPENSMTPD_DROPIN_CONTENTS)?;
        if let Some(parent) = self.aliases_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let existing_aliases = match fs::read_to_string(&self.aliases_path) {
            Ok(s) => Some(s),
            Err(err) if err.kind() == ErrorKind::NotFound => None,
            Err(err) => return Err(err),
        };
        if existing_aliases.as_deref() != Some(aliases_contents) {
            write_file_atomic(&self.aliases_path, aliases_contents)?;
        }
        Ok(())
    }

    fn write_opensmtpd_with_sudo(&self, aliases_contents: &str) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                concat!(
                    "set -eu\n",
                    "conf=$1\n",
                    "aliases=$2\n",
                    "smtpd_bin=$3\n",
                    "systemctl_bin=$4\n",
                    "conf_body=$5\n",
                    "aliases_body=$6\n",
                    "unit=$7\n",
                    "dropin=$8\n",
                    "dropin_body=$9\n",
                    "umask 022\n",
                    "mkdir -p -- \"$(dirname -- \"$conf\")\" \"$(dirname -- \"$aliases\")\" \"$(dirname -- \"$dropin\")\"\n",
                    "tmp_conf=$(mktemp \"$conf.XXXXXX\")\n",
                    "tmp_aliases=\"\"\n",
                    "tmp_dropin=\"\"\n",
                    "cleanup() { rm -f -- \"$tmp_conf\" ${tmp_aliases:+\"$tmp_aliases\"} ${tmp_dropin:+\"$tmp_dropin\"}; }\n",
                    "trap cleanup EXIT\n",
                    "printf '%s' \"$conf_body\" > \"$tmp_conf\"\n",
                    "chmod 0644 \"$tmp_conf\"\n",
                    "mv -- \"$tmp_conf\" \"$conf\"\n",
                    "tmp_conf=\"\"\n",
                    "restorecon \"$conf\" 2>/dev/null || true\n",
                    "tmp_aliases=$(mktemp \"$aliases.XXXXXX\")\n",
                    "printf '%s' \"$aliases_body\" > \"$tmp_aliases\"\n",
                    "chmod 0644 \"$tmp_aliases\"\n",
                    "mv -- \"$tmp_aliases\" \"$aliases\"\n",
                    "tmp_aliases=\"\"\n",
                    "restorecon \"$aliases\" 2>/dev/null || true\n",
                    "tmp_dropin=$(mktemp \"$dropin.XXXXXX\")\n",
                    "printf '%s' \"$dropin_body\" > \"$tmp_dropin\"\n",
                    "chmod 0644 \"$tmp_dropin\"\n",
                    "mv -- \"$tmp_dropin\" \"$dropin\"\n",
                    "tmp_dropin=\"\"\n",
                    "restorecon \"$dropin\" 2>/dev/null || true\n",
                    "trap - EXIT\n",
                    "\"$smtpd_bin\" -n -f \"$conf\"\n",
                    "\"$systemctl_bin\" daemon-reload\n",
                    "\"$systemctl_bin\" enable \"$unit\"\n",
                    "\"$systemctl_bin\" restart \"$unit\"\n",
                ),
                "_",
            ])
            .arg(&self.smtpd_conf_path)
            .arg(&self.aliases_path)
            .arg(&self.smtpd_bin)
            .arg(&self.systemctl_bin)
            .arg(SMTPD_CONF_CONTENTS)
            .arg(aliases_contents)
            .arg(OPENSMTPD_UNIT)
            .arg(&self.opensmtpd_dropin_path)
            .arg(OPENSMTPD_DROPIN_CONTENTS)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("sudo command not found (run as root to configure opensmtpd)".into())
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

impl Prefs for LocalMail {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != LOCAL_MAIL_SCHEMA {
            return None;
        }
        match key {
            KEY_PACKAGES => {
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
                None
            }
            KEY_OPENSMTPD_LOCAL_ONLY => {
                if self.active_user().is_none() {
                    return Some("skipped for root or unknown user".into());
                }
                if !command_exists(&self.smtpd_bin) {
                    return Some("opensmtpd not installed".into());
                }
                if !command_exists(&self.systemctl_bin) || !self.unit_installed(OPENSMTPD_UNIT) {
                    return Some("opensmtpd.service not installed".into());
                }
                None
            }
            KEY_ZSH_INBOX_BANNER => {
                if !self.zsh_custom_dir.is_dir() {
                    return Some("Oh My Zsh custom directory not found".into());
                }
                None
            }
            _ => None,
        }
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != LOCAL_MAIL_SCHEMA {
            return Err(Error(format!("unsupported local-mail schema: {schema}")));
        }
        match key {
            KEY_PACKAGES => {
                let installed = self.rpm_installed(LOCAL_MAIL_PACKAGES)?;
                Ok(Some(Value::Bool(installed)))
            }
            KEY_OPENSMTPD_LOCAL_ONLY => {
                let user = self
                    .active_user()
                    .ok_or_else(|| Error("cannot determine non-root username".into()))?;
                let conf_ok = fs::read_to_string(&self.smtpd_conf_path).ok().as_deref()
                    == Some(SMTPD_CONF_CONTENTS);
                let dropin_ok = fs::read_to_string(&self.opensmtpd_dropin_path)
                    .ok()
                    .as_deref()
                    == Some(OPENSMTPD_DROPIN_CONTENTS);
                let alias_ok = fs::read_to_string(&self.aliases_path)
                    .ok()
                    .is_some_and(|contents| parse_root_alias(&contents) == Some(user));
                let maildir_ok = is_valid_maildir(&self.maildir_inbox_path);
                let enabled = self.service_query("is-enabled")? == "enabled";
                let active = self.service_query("is-active")? == "active";
                Ok(Some(Value::Bool(
                    conf_ok && dropin_ok && alias_ok && maildir_ok && enabled && active,
                )))
            }
            KEY_ZSH_INBOX_BANNER => {
                let banner_path = self.zsh_banner_path();
                match fs::read_to_string(&banner_path) {
                    Ok(contents) => Ok(Some(Value::Bool(contents == ZSH_INBOX_BANNER_CONTENTS))),
                    Err(err) if err.kind() == ErrorKind::NotFound => Ok(Some(Value::Bool(false))),
                    Err(err) => Err(Error(format!(
                        "failed to read {}: {err}",
                        banner_path.display()
                    ))),
                }
            }
            _ => Err(Error(format!("unknown local-mail setting: {key}"))),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != LOCAL_MAIL_SCHEMA {
            return Err(Error(format!("unsupported local-mail schema: {schema}")));
        }
        match (key, value) {
            (KEY_PACKAGES, Value::Bool(true)) => {
                let mut args = vec!["install", "-y"];
                args.extend_from_slice(LOCAL_MAIL_PACKAGES);
                self.run_dnf(&args)?;
            }
            (KEY_OPENSMTPD_LOCAL_ONLY, Value::Bool(true)) => {
                let user = self
                    .active_user()
                    .ok_or_else(|| Error("cannot determine non-root username".into()))?
                    .to_owned();
                let existing_aliases = match fs::read_to_string(&self.aliases_path) {
                    Ok(contents) => contents,
                    Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
                    Err(err) => {
                        return Err(Error(format!(
                            "failed to read {}: {err}",
                            self.aliases_path.display()
                        )));
                    }
                };
                let updated_aliases = set_root_alias(&existing_aliases, &user)?;
                ensure_maildir_inbox(&self.maildir_inbox_path, self.allow_sudo)?;
                self.write_opensmtpd_and_restart(&updated_aliases)?;
            }
            (KEY_ZSH_INBOX_BANNER, Value::Bool(enable)) => {
                let banner_path = self.zsh_banner_path();
                if *enable {
                    write_file_atomic(&banner_path, ZSH_INBOX_BANNER_CONTENTS).map_err(|err| {
                        Error(format!("failed to write {}: {err}", banner_path.display()))
                    })?;
                } else if let Err(err) = fs::remove_file(&banner_path)
                    && err.kind() != ErrorKind::NotFound
                {
                    return Err(Error(format!(
                        "failed to remove {}: {err}",
                        banner_path.display()
                    )));
                }
            }
            (other, val) => {
                return Err(Error(format!(
                    "unsupported local-mail write {other} = {val}"
                )));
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

/// Returns true when `user` is a safe non-root local username for `/etc/aliases`.
pub fn is_valid_username(user: &str) -> bool {
    !user.is_empty()
        && user != "root"
        && user.bytes().enumerate().all(|(idx, b)| {
            if idx == 0 {
                b.is_ascii_alphanumeric() || b == b'_'
            } else {
                b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
            }
        })
}

/// Returns the target of the first active `root:` alias line in an `/etc/aliases` file.
pub fn parse_root_alias(contents: &str) -> Option<&str> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((lhs, rhs)) = trimmed.split_once(':') else {
            continue;
        };
        if lhs.trim() == "root" {
            return Some(rhs.trim());
        }
    }
    None
}

/// Sets or updates the `root:` alias in `contents` to `user`, preserving comments and other lines.
pub fn set_root_alias(contents: &str, user: &str) -> Result<String> {
    if !is_valid_username(user) {
        return Err(Error(format!("invalid local mail username: {user:?}")));
    }

    let desired_line = format!("root:\t\t{user}");
    let mut lines: Vec<String> = contents.lines().map(str::to_owned).collect();

    if let Some(idx) = lines.iter().position(|line| {
        let trimmed = line.trim();
        !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && trimmed
                .split_once(':')
                .is_some_and(|(lhs, _)| lhs.trim() == "root")
    }) {
        if parse_root_alias(&lines[idx]) == Some(user) {
            return Ok(ensure_trailing_newline(contents));
        }
        lines[idx] = desired_line;
        return Ok(join_lines(&lines));
    }

    if let Some(idx) = lines.iter().rposition(|line| {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix('#') else {
            return false;
        };
        rest.trim_start()
            .split_once(':')
            .is_some_and(|(lhs, _)| lhs.trim() == "root")
    }) {
        lines.insert(idx + 1, desired_line);
        return Ok(join_lines(&lines));
    }

    lines.push(desired_line);
    Ok(join_lines(&lines))
}

fn ensure_trailing_newline(s: &str) -> String {
    if s.is_empty() || s.ends_with('\n') {
        s.to_owned()
    } else {
        format!("{s}\n")
    }
}

fn join_lines(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

pub(crate) fn write_file_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidInput, "target path has no parent"))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("tmp");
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

fn resolve_smtpd_bin() -> PathBuf {
    let default = PathBuf::from("smtpd");
    if command_exists(&default) {
        return default;
    }
    let fallback = PathBuf::from(SMTPD_FALLBACK);
    if fallback.is_file() {
        return fallback;
    }
    default
}

/// Returns true when `dir` has the `cur`, `new`, and `tmp` Maildir subdirectories.
pub fn is_valid_maildir(dir: &Path) -> bool {
    dir.join("cur").is_dir() && dir.join("new").is_dir() && dir.join("tmp").is_dir()
}

fn ensure_maildir_inbox(dir: &Path, run_restorecon: bool) -> Result<()> {
    for sub in ["cur", "new", "tmp"] {
        let sub_path = dir.join(sub);
        fs::create_dir_all(&sub_path).map_err(|err| {
            Error(format!(
                "failed to create maildir {}: {err}",
                sub_path.display()
            ))
        })?;
        fs::set_permissions(&sub_path, fs::Permissions::from_mode(0o700)).map_err(|err| {
            Error(format!(
                "failed to set permissions on {}: {err}",
                sub_path.display()
            ))
        })?;
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|err| {
        Error(format!(
            "failed to set permissions on {}: {err}",
            dir.display()
        ))
    })?;
    if run_restorecon {
        let target = dir.parent().unwrap_or(dir);
        let _ = Command::new("restorecon").arg("-R").arg(target).status();
    }
    Ok(())
}

fn detect_maildir_inbox_path() -> PathBuf {
    let home = env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    home.join("Maildir/INBOX")
}

fn detect_zsh_custom_dir() -> PathBuf {
    if let Some(custom) = env::var_os("ZSH_CUSTOM").filter(|v| !v.is_empty()) {
        return PathBuf::from(custom);
    }
    if let Some(zsh) = env::var_os("ZSH").filter(|v| !v.is_empty()) {
        return PathBuf::from(zsh).join("custom");
    }
    let home = env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    home.join(".oh-my-zsh/custom")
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
        && user != "root"
    {
        return Some(user);
    }
    if let Ok(logname) = env::var("LOGNAME")
        && !logname.is_empty()
        && logname != "root"
    {
        return Some(logname);
    }
    let out = Command::new("id").arg("-un").output().ok()?;
    if out.status.success() {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !name.is_empty() && name != "root" {
            return Some(name);
        }
    }
    None
}

fn is_running_as_root() -> bool {
    fs::read_to_string("/proc/self/status")
        .map(|s| is_root_from_status(&s))
        .unwrap_or(false)
}

fn command_exists(bin: &Path) -> bool {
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

    const FEDORA_ALIASES: &str = "\
# Basic system aliases -- these MUST be present.
mailer-daemon:\tpostmaster
postmaster:\troot

# Person who should get root's mail
#root:\t\tmarc
";

    #[test]
    fn validates_usernames() {
        assert!(is_valid_username("mpa"));
        assert!(is_valid_username("test_user-1.a"));
        assert!(!is_valid_username(""));
        assert!(!is_valid_username("root"));
        assert!(!is_valid_username("-bad"));
        assert!(!is_valid_username("bad user"));
        assert!(!is_valid_username("bad:user"));
    }

    #[test]
    fn parses_root_alias_ignoring_comments() {
        assert_eq!(parse_root_alias(FEDORA_ALIASES), None);
        assert_eq!(parse_root_alias("#root: marc\nroot:\t\tmpa\n"), Some("mpa"));
        assert_eq!(parse_root_alias("postmaster: root\n"), None);
    }

    #[test]
    fn sets_root_alias_after_commented_placeholder() {
        let updated = set_root_alias(FEDORA_ALIASES, "mpa").unwrap();
        assert_eq!(
            updated,
            "\
# Basic system aliases -- these MUST be present.
mailer-daemon:\tpostmaster
postmaster:\troot

# Person who should get root's mail
#root:\t\tmarc
root:\t\tmpa
"
        );
        // Re-applying with the same user is a no-op.
        assert_eq!(set_root_alias(&updated, "mpa").unwrap(), updated);
    }

    #[test]
    fn updates_existing_root_alias_in_place() {
        let existing = "postmaster:\troot\nroot:\tolduser\n";
        let updated = set_root_alias(existing, "mpa").unwrap();
        assert_eq!(updated, "postmaster:\troot\nroot:\t\tmpa\n");
    }

    #[test]
    fn appends_root_alias_when_absent_or_empty() {
        assert_eq!(set_root_alias("", "mpa").unwrap(), "root:\t\tmpa\n");
        assert_eq!(
            set_root_alias("postmaster: root\n", "mpa").unwrap(),
            "postmaster: root\nroot:\t\tmpa\n"
        );
    }

    #[test]
    fn rejects_invalid_username_in_set_root_alias() {
        assert!(set_root_alias("", "root").is_err());
        assert!(set_root_alias("", "bad user").is_err());
    }

    #[test]
    fn validates_maildir_structure() {
        let base =
            std::env::temp_dir().join(format!("lnxmaster-maildir-unit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        assert!(!is_valid_maildir(&base));
        fs::create_dir_all(base.join("cur")).unwrap();
        fs::create_dir_all(base.join("new")).unwrap();
        assert!(!is_valid_maildir(&base));
        ensure_maildir_inbox(&base, false).unwrap();
        assert!(is_valid_maildir(&base));
        let _ = fs::remove_dir_all(&base);
    }
}
