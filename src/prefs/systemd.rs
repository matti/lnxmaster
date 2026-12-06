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
const GETTY_TEMPLATE_UNIT: &str = "getty@.service";
const GETTY_TTY9_UNIT: &str = "getty@tty9.service";
const KMSCON_TEMPLATE_UNIT: &str = "kmsconvt@.service";
const KMSCON_TTY3_UNIT: &str = "kmsconvt@tty3.service";
const KMSCON_TTY9_UNIT: &str = "kmsconvt@tty9.service";
const BARELAND_VT3_UNIT: &str = "bareland-vt3.service";
const DEFAULT_SYSTEM_BARELAND_BIN: &str = "/usr/local/bin/bareland";
const DEFAULT_VT_ISSUE_DIR: &str = "/etc/bareland-vt";

const VT_PLACEHOLDER_SLOTS: &[(u8, &str, &str, &str)] = &[
    (
        4,
        "macOS",
        "macOS KVM VM (placeholder)",
        "Planned: ~/Projects/macvm fullscreen KVM session",
    ),
    (
        5,
        "Windows",
        "Windows KVM/QEMU VM (placeholder)",
        "Planned: fullscreen Windows KVM/QEMU session",
    ),
    (
        6,
        "telemetry",
        "Engine Room / Telemetry",
        "Log in and run: bareland vt telemetry",
    ),
    (
        7,
        "kiosk",
        "Burner / Demo Kiosk",
        "Log in and run: bareland --backend udev --kiosk",
    ),
    (
        8,
        "kmscon",
        "kmscon HiDPI DRM Console",
        "Humane text console (zero Wayland, zero GNOME)",
    ),
    (
        9,
        "raw TTY",
        "RAW LINUX TEXT TTY RESCUE SHELL",
        "Pure kernel fbcon + agetty (zero kmscon, zero DRM/Wayland)",
    ),
];

#[derive(Debug)]
pub struct Systemd {
    systemd_etc_dir: PathBuf,
    systemctl_bin: PathBuf,
    bareland_bin: PathBuf,
    system_bareland_bin: PathBuf,
    vt_issue_dir: PathBuf,
    user: String,
    home_dir: PathBuf,
    uid: u32,
    allow_sudo: bool,
}

impl Default for Systemd {
    fn default() -> Self {
        Self::new()
    }
}

impl Systemd {
    pub fn new() -> Self {
        let home_dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/root"));
        let user = std::env::var("USER").unwrap_or_else(|_| "root".into());
        let uid = current_uid(&home_dir);
        let bareland_bin = home_dir.join(".local/bin/bareland");
        Self {
            systemd_etc_dir: PathBuf::from(DEFAULT_SYSTEMD_ETC),
            systemctl_bin: PathBuf::from("systemctl"),
            bareland_bin,
            system_bareland_bin: PathBuf::from(DEFAULT_SYSTEM_BARELAND_BIN),
            vt_issue_dir: PathBuf::from(DEFAULT_VT_ISSUE_DIR),
            user,
            home_dir,
            uid,
            allow_sudo: true,
        }
    }

    /// Creates a backend isolated to `systemd_etc_dir` and a mock `systemctl` binary, never
    /// touching host `/etc/systemd` or invoking `sudo`.
    pub fn with_test_env(
        systemd_etc_dir: impl Into<PathBuf>,
        systemctl_bin: impl Into<PathBuf>,
    ) -> Self {
        let etc = systemd_etc_dir.into();
        Self {
            bareland_bin: etc.join("no-bareland-bin"),
            system_bareland_bin: etc.join("usr-local-bin/bareland"),
            vt_issue_dir: etc.join("bareland-vt"),
            systemd_etc_dir: etc,
            systemctl_bin: systemctl_bin.into(),
            user: "testuser".into(),
            home_dir: PathBuf::from("/home/testuser"),
            uid: 1000,
            allow_sudo: false,
        }
    }

    /// Configures a test bareland binary path and user identity for `vt3-bareland` tests.
    pub fn with_bareland_env(
        mut self,
        bareland_bin: impl Into<PathBuf>,
        user: impl Into<String>,
        home_dir: impl Into<PathBuf>,
        uid: u32,
    ) -> Self {
        self.bareland_bin = bareland_bin.into();
        self.user = user.into();
        self.home_dir = home_dir.into();
        self.uid = uid;
        self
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

    pub fn bareland_vt3_unit_path(&self) -> PathBuf {
        self.systemd_etc_dir.join("system").join(BARELAND_VT3_UNIT)
    }

    pub fn system_bareland_bin(&self) -> &Path {
        &self.system_bareland_bin
    }

    pub fn vt_issue_path(&self, vt: u8) -> PathBuf {
        self.vt_issue_dir.join(format!("vt{vt}.issue"))
    }

    pub fn vt_placeholder_dropin(&self, vt: u8) -> PathBuf {
        let unit_dir = if vt == 9 {
            format!("getty@tty{vt}.service.d")
        } else {
            format!("kmsconvt@tty{vt}.service.d")
        };
        self.systemd_etc_dir
            .join("system")
            .join(unit_dir)
            .join(DROPIN_NAME)
    }

    pub fn vt_placeholder_dropin_contents(&self, vt: u8) -> String {
        let issue = self.vt_issue_path(vt);
        if vt == 9 {
            format!(
                "{CONF_HEADER}\n[Service]\nExecStart=\nExecStart=-/usr/sbin/agetty --noreset --noclear --issue-file {} - ${{TERM}}\n",
                issue.display()
            )
        } else {
            format!(
                "{CONF_HEADER}\n[Service]\nExecStart=\nExecStart=kmscon --vt=%I --no-switchvt --issue-path={}:/etc/issue\n",
                issue.display()
            )
        }
    }

    pub fn bareland_vt3_unit_contents(&self) -> String {
        format!(
            "{CONF_HEADER}\n\
[Unit]\n\
Description=bareland HMI Wayland Compositor on tty3\n\
After=systemd-user-sessions.service plymouth-quit-wait.service\n\
Conflicts=getty@tty3.service kmsconvt@tty3.service\n\
\n\
[Service]\n\
Type=simple\n\
User={user}\n\
PAMName=login\n\
TTYPath=/dev/tty3\n\
TTYReset=yes\n\
TTYVHangup=yes\n\
TTYVTDisallocate=yes\n\
StandardInput=tty\n\
StandardOutput=journal\n\
StandardError=journal\n\
UtmpIdentifier=tty3\n\
UtmpMode=user\n\
Environment=HOME={home}\n\
Environment=PATH={home}/.local/bin:{home}/bin:/usr/local/bin:/usr/bin:/bin\n\
Environment=XDG_RUNTIME_DIR=/run/user/{uid}\n\
Environment=XDG_SESSION_TYPE=wayland\n\
Environment=XDG_CURRENT_DESKTOP=bareland\n\
Environment=XDG_SESSION_DESKTOP=bareland\n\
Environment=BARELAND_XKB_LAYOUT=fi\n\
ExecStart={bin} --backend udev --autostart\n\
Restart=on-failure\n\
RestartSec=2\n\
\n\
[Install]\n\
WantedBy=multi-user.target\n",
            user = self.user,
            home = self.home_dir.display(),
            uid = self.uid,
            bin = self.system_bareland_bin.display(),
        )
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

    fn is_enabled_state(&self, unit: &str) -> Option<String> {
        let out = Command::new(&self.systemctl_bin)
            .args(["is-enabled", unit])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if text.is_empty() { None } else { Some(text) }
    }

    fn is_unit_masked(&self, unit: &str) -> bool {
        let link = self.systemd_etc_dir.join("system").join(unit);
        if fs::read_link(&link).is_ok_and(|target| target == Path::new("/dev/null")) {
            return true;
        }
        self.is_enabled_state(unit).as_deref() == Some("masked")
    }

    fn run_systemctl(&self, args: &[&str]) -> Result<()> {
        let output = Command::new(&self.systemctl_bin)
            .args(args)
            .output()
            .map_err(|err| Error(format!("failed to run systemctl {}: {err}", args.join(" "))))?;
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
                .map_err(|err| Error(format!("failed to run sudo systemctl: {err}")))?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!(
                "sudo systemctl {} exited with {status}",
                args.join(" ")
            )));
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

    fn apply_vt9_raw_getty(&self) -> Result<()> {
        let has_kmscon = self.unit_installed(KMSCON_TEMPLATE_UNIT);
        if !self.allow_sudo {
            if has_kmscon {
                let _ = self.run_systemctl(&["disable", "--now", KMSCON_TTY9_UNIT]);
                self.run_systemctl(&["mask", KMSCON_TTY9_UNIT])?;
            }
            return self.run_systemctl(&["enable", "--now", GETTY_TTY9_UNIT]);
        }

        let script = if has_kmscon {
            "\"$1\" disable --now kmsconvt@tty9.service >/dev/null 2>&1 || true; \"$1\" mask kmsconvt@tty9.service && \"$1\" enable --now getty@tty9.service"
        } else {
            "\"$1\" enable --now getty@tty9.service"
        };
        let status = Command::new("sudo")
            .args(["--", "sh", "-c", script, "_"])
            .arg(&self.systemctl_bin)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to configure vt9 raw getty via sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn apply_vt3_bareland(&self) -> Result<()> {
        let unit_path = self.bareland_vt3_unit_path();
        let unit_dir = unit_path
            .parent()
            .ok_or_else(|| Error(format!("invalid unit path: {}", unit_path.display())))?;
        let bin_dir = self
            .system_bareland_bin
            .parent()
            .ok_or_else(|| Error("invalid system bareland bin path".into()))?;
        let contents = self.bareland_vt3_unit_contents();
        let has_kmscon = self.unit_installed(KMSCON_TEMPLATE_UNIT);

        if !self.allow_sudo {
            fs::create_dir_all(bin_dir)
                .map_err(|err| Error(format!("failed to create {}: {err}", bin_dir.display())))?;
            fs::copy(&self.bareland_bin, &self.system_bareland_bin).map_err(|err| {
                Error(format!(
                    "failed to copy {} to {}: {err}",
                    self.bareland_bin.display(),
                    self.system_bareland_bin.display()
                ))
            })?;
            write_file_direct(unit_dir, &unit_path, &contents)
                .map_err(|err| Error(format!("failed to write {}: {err}", unit_path.display())))?;
            if has_kmscon {
                let _ = self.run_systemctl(&["disable", "--now", KMSCON_TTY3_UNIT]);
                self.run_systemctl(&["mask", KMSCON_TTY3_UNIT])?;
            }
            self.daemon_reload()?;
            self.run_systemctl(&["enable", BARELAND_VT3_UNIT])?;
            return self.run_systemctl(&["restart", BARELAND_VT3_UNIT]);
        }

        // Install bareland into /usr/local/bin with clean bin_t SELinux context so systemd
        // (init_t) can execute it without 203/EXEC denials.
        let mask_clause = if has_kmscon {
            "(\"$4\" disable --now kmsconvt@tty3.service >/dev/null 2>&1 || true) && \"$4\" mask kmsconvt@tty3.service && "
        } else {
            ""
        };
        let script = format!(
            "umask 022 && mkdir -p -- \"$1\" \"$5\" && install -m 0755 -- \"$6\" \"$7\" && (command -v restorecon >/dev/null 2>&1 && restorecon -F -- \"$7\" || true) && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && {mask_clause}\"$4\" daemon-reload && \"$4\" enable bareland-vt3.service && \"$4\" restart bareland-vt3.service"
        );
        let status = Command::new("sudo")
            .args(["--", "sh", "-c", &script, "_"])
            .arg(unit_dir)
            .arg(&unit_path)
            .arg(&contents)
            .arg(&self.systemctl_bin)
            .arg(bin_dir)
            .arg(&self.bareland_bin)
            .arg(&self.system_bareland_bin)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to configure vt3 bareland via sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn apply_vt_placeholders(&self) -> Result<()> {
        let has_kmscon = self.unit_installed(KMSCON_TEMPLATE_UNIT);
        let mut files: Vec<(PathBuf, String)> = Vec::new();
        for &(vt, _, _, _) in VT_PLACEHOLDER_SLOTS {
            if vt < 9 && !has_kmscon {
                continue;
            }
            files.push((self.vt_issue_path(vt), vt_placeholder_issue(vt)));
            files.push((
                self.vt_placeholder_dropin(vt),
                self.vt_placeholder_dropin_contents(vt),
            ));
        }

        if !self.allow_sudo {
            for (path, content) in &files {
                let dir = path
                    .parent()
                    .ok_or_else(|| Error(format!("invalid path: {}", path.display())))?;
                write_file_direct(dir, path, content)
                    .map_err(|err| Error(format!("failed to write {}: {err}", path.display())))?;
            }
            return self.daemon_reload();
        }

        let mut script = String::from("set -eu\numask 022\n");
        let mut args: Vec<String> = Vec::new();
        for (idx, (path, content)) in files.iter().enumerate() {
            let dir = path
                .parent()
                .ok_or_else(|| Error(format!("invalid path: {}", path.display())))?;
            let p_idx = idx * 3 + 1;
            let d_idx = idx * 3 + 2;
            let c_idx = idx * 3 + 3;
            args.push(path.to_string_lossy().into_owned());
            args.push(dir.to_string_lossy().into_owned());
            args.push(content.clone());
            script.push_str(&format!(
                "mkdir -p -- \"${{{d_idx}}}\" && tmp=$(mktemp \"${{{p_idx}}}.XXXXXX\") && printf '%s' \"${{{c_idx}}}\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"${{{p_idx}}}\"\n"
            ));
        }
        let sc_idx = files.len() * 3 + 1;
        args.push(self.systemctl_bin.to_string_lossy().into_owned());
        script.push_str(&format!("\"${{{sc_idx}}}\" daemon-reload\n"));
        // Restart already-active placeholder consoles so updated banners appear immediately.
        for &(vt, _, _, _) in VT_PLACEHOLDER_SLOTS {
            let unit = if vt == 9 {
                format!("getty@tty{vt}.service")
            } else if has_kmscon {
                format!("kmsconvt@tty{vt}.service")
            } else {
                continue;
            };
            script.push_str(&format!(
                "\"${{{sc_idx}}}\" try-restart {unit} >/dev/null 2>&1 || true\n"
            ));
        }

        let mut cmd = Command::new("sudo");
        cmd.args(["--", "sh", "-c", &script, "_"]);
        for arg in &args {
            cmd.arg(arg);
        }
        let status = cmd
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to install vt placeholders via sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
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
        if key == "vt9-raw-getty" && !self.unit_installed(GETTY_TEMPLATE_UNIT) {
            return Some("getty@.service not installed".into());
        }
        if key == "vt3-bareland" && !self.bareland_bin.is_file() {
            return Some("bareland not installed".into());
        }
        if key == "vt-placeholders" && !self.unit_installed(GETTY_TEMPLATE_UNIT) {
            return Some("getty@.service not installed".into());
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
            "vt9-raw-getty" => {
                let getty_enabled =
                    self.is_enabled_state(GETTY_TTY9_UNIT).as_deref() == Some("enabled");
                let kmscon_clear = !self.unit_installed(KMSCON_TEMPLATE_UNIT)
                    || self.is_unit_masked(KMSCON_TTY9_UNIT);
                Ok(Some(Value::Bool(getty_enabled && kmscon_clear)))
            }
            "vt3-bareland" => {
                let unit_path = self.bareland_vt3_unit_path();
                let expected = self.bareland_vt3_unit_contents();
                let file_matches = read_optional_file(&unit_path)? == expected;
                let bin_synced = files_equal(&self.bareland_bin, &self.system_bareland_bin);
                let enabled =
                    self.is_enabled_state(BARELAND_VT3_UNIT).as_deref() == Some("enabled");
                let kmscon_clear = !self.unit_installed(KMSCON_TEMPLATE_UNIT)
                    || self.is_unit_masked(KMSCON_TTY3_UNIT);
                Ok(Some(Value::Bool(
                    file_matches && bin_synced && enabled && kmscon_clear,
                )))
            }
            "vt-placeholders" => {
                let has_kmscon = self.unit_installed(KMSCON_TEMPLATE_UNIT);
                let mut all_ok = true;
                for &(vt, _, _, _) in VT_PLACEHOLDER_SLOTS {
                    if vt < 9 && !has_kmscon {
                        continue;
                    }
                    let issue_ok =
                        read_optional_file(&self.vt_issue_path(vt))? == vt_placeholder_issue(vt);
                    let dropin_ok = read_optional_file(&self.vt_placeholder_dropin(vt))?
                        == self.vt_placeholder_dropin_contents(vt);
                    if !issue_ok || !dropin_ok {
                        all_ok = false;
                        break;
                    }
                }
                Ok(Some(Value::Bool(all_ok)))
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
            ("vt9-raw-getty", Value::Bool(true)) => {
                self.apply_vt9_raw_getty()?;
            }
            ("vt3-bareland", Value::Bool(true)) => {
                self.apply_vt3_bareland()?;
            }
            ("vt-placeholders", Value::Bool(true)) => {
                self.apply_vt_placeholders()?;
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

/// Render a clear VT placeholder login banner for `vt4`..`vt9`.
pub fn vt_placeholder_issue(vt: u8) -> String {
    let (_, _, title, detail) = VT_PLACEHOLDER_SLOTS
        .iter()
        .copied()
        .find(|&(n, _, _, _)| n == vt)
        .unwrap_or((vt, "tty", "Linux Console", ""));

    let map_line1 = format!(
        "  vt2 GNOME  |  vt3 bareland  |  {}  |  {}",
        highlight_slot(vt, 4, "macOS"),
        highlight_slot(vt, 5, "Windows"),
    );
    let map_line2 = format!(
        "  {}  |  {}  |  {}  |  {}",
        highlight_slot(vt, 6, "telemetry"),
        highlight_slot(vt, 7, "kiosk"),
        highlight_slot(vt, 8, "kmscon"),
        highlight_slot(vt, 9, "raw TTY"),
    );

    format!(
        "\n\
======================================================================\n\
  VT{vt}  |  {title}\n\
  {detail}\n\
----------------------------------------------------------------------\n\
{map_line1}\n\
{map_line2}\n\
  Switch VTs: Ctrl+Left / Ctrl+Right  or  Ctrl+Alt+F1..F9\n\
======================================================================\n\n"
    )
}

fn highlight_slot(active_vt: u8, slot_vt: u8, label: &str) -> String {
    if active_vt == slot_vt {
        format!("[vt{slot_vt} {label}]")
    } else {
        format!("vt{slot_vt} {label}")
    }
}

fn files_equal(a: &Path, b: &Path) -> bool {
    let Ok(ma) = fs::metadata(a) else {
        return false;
    };
    let Ok(mb) = fs::metadata(b) else {
        return false;
    };
    if ma.len() != mb.len() {
        return false;
    }
    match (fs::read(a), fs::read(b)) {
        (Ok(ba), Ok(bb)) => ba == bb,
        _ => false,
    }
}

fn current_uid(home_dir: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = fs::metadata(home_dir) {
            return meta.uid();
        }
    }
    1000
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
