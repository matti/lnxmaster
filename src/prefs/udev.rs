//! Real udev backend for hardware-specific power-management and input rules.
//!
//! Manages:
//! - `sensel-i2c-no-runtime-pm`: when a Sensel I2C-HID touchpad (`i2c-SNSL*`) is attached to an
//!   Intel DesignWare I2C controller (`0x8086` PCI parent + `i2c_designware.*` platform device),
//!   installs `/etc/udev/rules.d/99-lnxmaster-sensel-i2c.rules` disabling runtime PM and D3cold.
//! - `goodix-fprint-no-autosuspend`: disables USB autosuspend on Goodix fingerprint sensor `27c6:659c`.
//! - `lnxmac-internal-keyboard`: marks the `lnxmac virtual keyboard` uinput device with
//!   `ID_INTEGRATION=internal` so libinput pairs it with the built-in touchpad for DWT.
//!
//! On machines without matching hardware/software, each setting is reported as skipped.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::UDEV_SCHEMA;
use crate::value::Value;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_I2C_DEVICES_DIR: &str = "/sys/bus/i2c/devices";
const DEFAULT_USB_DEVICES_DIR: &str = "/sys/bus/usb/devices";
const DEFAULT_INPUT_DEVICES_DIR: &str = "/sys/class/input";
const DEFAULT_UDEV_RULES_DIR: &str = "/etc/udev/rules.d";
const SENSEL_RULE_NAME: &str = "99-lnxmaster-sensel-i2c.rules";
const GOODIX_FPRINT_RULE_NAME: &str = "99-lnxmaster-goodix-fprint.rules";
const LNXMAC_KBD_RULE_NAME: &str = "99-lnxmaster-lnxmac-kbd.rules";
const LNXMAC_UINPUT_RULE_NAME: &str = "99-lnxmac-uinput.rules";
const INTEL_VENDOR_ID: &str = "0x8086";
const GOODIX_USB_VENDOR: &str = "27c6";
const GOODIX_USB_PRODUCT: &str = "659c";
const LNXMAC_VIRTUAL_KBD_NAME: &str = "lnxmac virtual keyboard";
const LNXMAC_VENDOR: &str = "1209";
const LNXMAC_PRODUCT: &str = "4c4d";

/// Discovered Intel DesignWare I2C controller hosting a Sensel I2C-HID touchpad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SenselI2cController {
    pub pci_slot: String,
    pub pci_vendor: String,
    pub pci_device: String,
    pub platform_name: String,
}

#[derive(Debug)]
pub struct Udev {
    i2c_devices_dir: PathBuf,
    usb_devices_dir: PathBuf,
    input_devices_dir: PathBuf,
    udev_rules_dir: PathBuf,
    udevadm_bin: PathBuf,
    systemctl_bin: PathBuf,
    allow_sudo: bool,
}

impl Default for Udev {
    fn default() -> Self {
        Self::new()
    }
}

impl Udev {
    pub fn new() -> Self {
        Self {
            i2c_devices_dir: PathBuf::from(DEFAULT_I2C_DEVICES_DIR),
            usb_devices_dir: PathBuf::from(DEFAULT_USB_DEVICES_DIR),
            input_devices_dir: PathBuf::from(DEFAULT_INPUT_DEVICES_DIR),
            udev_rules_dir: PathBuf::from(DEFAULT_UDEV_RULES_DIR),
            udevadm_bin: PathBuf::from("udevadm"),
            systemctl_bin: PathBuf::from("systemctl"),
            allow_sudo: true,
        }
    }

    /// Creates a backend isolated to synthetic sysfs/udev dirs and a mock `udevadm` binary,
    /// never touching host `/etc/udev` or invoking `sudo`.
    pub fn with_test_env(
        i2c_devices_dir: impl Into<PathBuf>,
        udev_rules_dir: impl Into<PathBuf>,
        udevadm_bin: impl Into<PathBuf>,
    ) -> Self {
        Self {
            i2c_devices_dir: i2c_devices_dir.into(),
            usb_devices_dir: PathBuf::new(),
            input_devices_dir: PathBuf::new(),
            udev_rules_dir: udev_rules_dir.into(),
            udevadm_bin: udevadm_bin.into(),
            systemctl_bin: PathBuf::new(),
            allow_sudo: false,
        }
    }

    pub fn with_usb_devices_dir(mut self, usb_devices_dir: impl Into<PathBuf>) -> Self {
        self.usb_devices_dir = usb_devices_dir.into();
        self
    }

    pub fn with_input_devices_dir(mut self, input_devices_dir: impl Into<PathBuf>) -> Self {
        self.input_devices_dir = input_devices_dir.into();
        self
    }

    pub fn with_systemctl_bin(mut self, systemctl_bin: impl Into<PathBuf>) -> Self {
        self.systemctl_bin = systemctl_bin.into();
        self
    }

    pub fn sensel_rule_path(&self) -> PathBuf {
        self.udev_rules_dir.join(SENSEL_RULE_NAME)
    }

    pub fn goodix_fprint_rule_path(&self) -> PathBuf {
        self.udev_rules_dir.join(GOODIX_FPRINT_RULE_NAME)
    }

    pub fn lnxmac_kbd_rule_path(&self) -> PathBuf {
        self.udev_rules_dir.join(LNXMAC_KBD_RULE_NAME)
    }

    fn is_installed(&self) -> bool {
        binary_exists(&self.udevadm_bin, "--version")
    }

    fn discover_sensel_controllers(&self) -> Vec<SenselI2cController> {
        discover_sensel_i2c_controllers(&self.i2c_devices_dir)
    }

    fn expected_sensel_rule(&self) -> Option<String> {
        let controllers = self.discover_sensel_controllers();
        if controllers.is_empty() {
            None
        } else {
            Some(render_sensel_udev_rules(&controllers))
        }
    }

    fn discover_goodix_fprint_devices(&self) -> Vec<PathBuf> {
        discover_usb_devices(&self.usb_devices_dir, GOODIX_USB_VENDOR, GOODIX_USB_PRODUCT)
    }

    fn expected_goodix_fprint_rule() -> String {
        render_goodix_fprint_udev_rules()
    }

    fn has_lnxmac(&self) -> bool {
        self.udev_rules_dir.join(LNXMAC_UINPUT_RULE_NAME).exists()
            || !discover_lnxmac_virtual_keyboards(&self.input_devices_dir).is_empty()
    }

    fn expected_lnxmac_kbd_rule() -> String {
        render_lnxmac_kbd_udev_rules()
    }

    fn try_restart_lnxmac(&self) {
        if self.systemctl_bin.as_os_str().is_empty()
            || !binary_exists(&self.systemctl_bin, "--version")
        {
            return;
        }
        let _ = Command::new(&self.systemctl_bin)
            .args(["--user", "try-restart", "lnxmac.service"])
            .status();
    }

    fn write_rule_and_reload(
        &self,
        path: &Path,
        contents: &str,
        trigger_usb: Option<(&str, &str)>,
    ) -> Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| Error(format!("invalid udev rule path: {}", path.display())))?;
        match write_file_direct(dir, path, contents) {
            Ok(()) => {
                self.reload_rules()?;
                if let Some((vendor, product)) = trigger_usb {
                    self.trigger_usb_change(vendor, product)?;
                }
                Ok(())
            }
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.write_and_reload_with_sudo(dir, path, contents, trigger_usb)
            }
            Err(err) => Err(Error(format!("failed to write {}: {err}", path.display()))),
        }
    }

    fn trigger_usb_change(&self, vendor: &str, product: &str) -> Result<()> {
        let args = [
            "trigger".to_string(),
            "--settle".to_string(),
            "--action=change".to_string(),
            "--subsystem-match=usb".to_string(),
            format!("--attr-match=idVendor={vendor}"),
            format!("--attr-match=idProduct={product}"),
        ];
        let output = Command::new(&self.udevadm_bin)
            .args(&args)
            .output()
            .map_err(|err| Error(format!("failed to run udevadm trigger: {err}")))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            let status = Command::new("sudo")
                .arg("--")
                .arg(&self.udevadm_bin)
                .args(&args)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| Error(format!("failed to run sudo udevadm trigger: {err}")))?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!("sudo udevadm trigger exited with {status}")));
        }
        if stderr.is_empty() {
            Err(Error(format!(
                "udevadm trigger exited with {}",
                output.status
            )))
        } else {
            Err(Error(stderr))
        }
    }

    fn remove_rule_and_reload(&self, path: &Path) -> Result<()> {
        match fs::remove_file(path) {
            Ok(()) => self.reload_rules(),
            Err(err) if err.kind() == ErrorKind::NotFound => self.reload_rules(),
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.remove_and_reload_with_sudo(path)
            }
            Err(err) => Err(Error(format!("failed to remove {}: {err}", path.display()))),
        }
    }

    fn reload_rules(&self) -> Result<()> {
        let output = Command::new(&self.udevadm_bin)
            .args(["control", "--reload-rules"])
            .output()
            .map_err(|err| Error(format!("failed to run udevadm: {err}")))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            let status = Command::new("sudo")
                .arg("--")
                .arg(&self.udevadm_bin)
                .args(["control", "--reload-rules"])
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| Error(format!("failed to run sudo udevadm: {err}")))?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!("sudo udevadm exited with {status}")));
        }
        if stderr.is_empty() {
            Err(Error(format!("udevadm exited with {}", output.status)))
        } else {
            Err(Error(stderr))
        }
    }

    fn write_and_reload_with_sudo(
        &self,
        dir: &Path,
        path: &Path,
        contents: &str,
        trigger_usb: Option<(&str, &str)>,
    ) -> Result<()> {
        let status = match trigger_usb {
            Some((vendor, product)) => Command::new("sudo")
                .args([
                    "--",
                    "sh",
                    "-c",
                    "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && \"$4\" control --reload-rules && \"$4\" trigger --settle --action=change --subsystem-match=usb --attr-match=\"idVendor=$5\" --attr-match=\"idProduct=$6\"",
                    "_",
                ])
                .arg(dir)
                .arg(path)
                .arg(contents)
                .arg(&self.udevadm_bin)
                .arg(vendor)
                .arg(product)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status(),
            None => Command::new("sudo")
                .args([
                    "--",
                    "sh",
                    "-c",
                    "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && \"$4\" control --reload-rules",
                    "_",
                ])
                .arg(dir)
                .arg(path)
                .arg(contents)
                .arg(&self.udevadm_bin)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status(),
        }
        .map_err(|err| {
            if err.kind() == ErrorKind::NotFound {
                Error("sudo command not found (run as root to install udev rules)".into())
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
                "rm -f -- \"$1\" && \"$2\" control --reload-rules",
                "_",
            ])
            .arg(path)
            .arg(&self.udevadm_bin)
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

impl Prefs for Udev {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != UDEV_SCHEMA {
            return None;
        }
        if !self.is_installed() {
            return Some("udevadm not installed".into());
        }
        if key == "sensel-i2c-no-runtime-pm" && self.discover_sensel_controllers().is_empty() {
            return Some("Sensel I2C touchpad on Intel DesignWare I2C not present".into());
        }
        if key == "goodix-fprint-no-autosuspend" && self.discover_goodix_fprint_devices().is_empty()
        {
            return Some("Goodix USB fingerprint sensor (27c6:659c) not present".into());
        }
        if key == "lnxmac-internal-keyboard" && !self.has_lnxmac() {
            return Some("lnxmac virtual keyboard not present".into());
        }
        None
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != UDEV_SCHEMA {
            return Err(Error(format!("unsupported udev schema: {schema}")));
        }
        match key {
            "sensel-i2c-no-runtime-pm" => {
                let Some(expected) = self.expected_sensel_rule() else {
                    return Ok(Some(Value::Bool(false)));
                };
                let path = self.sensel_rule_path();
                let matches = match fs::read_to_string(&path) {
                    Ok(actual) => actual == expected,
                    Err(err) if err.kind() == ErrorKind::NotFound => false,
                    Err(err) => {
                        return Err(Error(format!("failed to read {}: {err}", path.display())));
                    }
                };
                Ok(Some(Value::Bool(matches)))
            }
            "goodix-fprint-no-autosuspend" => {
                let devices = self.discover_goodix_fprint_devices();
                if devices.is_empty() {
                    return Ok(Some(Value::Bool(false)));
                }
                let path = self.goodix_fprint_rule_path();
                let rule_ok = match fs::read_to_string(&path) {
                    Ok(actual) => actual == Self::expected_goodix_fprint_rule(),
                    Err(err) if err.kind() == ErrorKind::NotFound => false,
                    Err(err) => {
                        return Err(Error(format!("failed to read {}: {err}", path.display())));
                    }
                };
                let live_ok = devices.iter().all(|dev| {
                    fs::read_to_string(dev.join("power/control"))
                        .map(|s| s.trim() == "on")
                        .unwrap_or(false)
                });
                Ok(Some(Value::Bool(rule_ok && live_ok)))
            }
            "lnxmac-internal-keyboard" => {
                if !self.has_lnxmac() {
                    return Ok(Some(Value::Bool(false)));
                }
                let path = self.lnxmac_kbd_rule_path();
                let matches = match fs::read_to_string(&path) {
                    Ok(actual) => actual == Self::expected_lnxmac_kbd_rule(),
                    Err(err) if err.kind() == ErrorKind::NotFound => false,
                    Err(err) => {
                        return Err(Error(format!("failed to read {}: {err}", path.display())));
                    }
                };
                Ok(Some(Value::Bool(matches)))
            }
            other => Err(Error(format!("unsupported udev key: {other}"))),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != UDEV_SCHEMA {
            return Err(Error(format!("unsupported udev schema: {schema}")));
        }
        match (key, value) {
            ("sensel-i2c-no-runtime-pm", Value::Bool(true)) => {
                let expected = self.expected_sensel_rule().ok_or_else(|| {
                    Error("Sensel I2C touchpad on Intel DesignWare I2C not found".into())
                })?;
                let path = self.sensel_rule_path();
                self.write_rule_and_reload(&path, &expected, None)?;
            }
            ("sensel-i2c-no-runtime-pm", Value::Bool(false)) => {
                let path = self.sensel_rule_path();
                self.remove_rule_and_reload(&path)?;
            }
            ("goodix-fprint-no-autosuspend", Value::Bool(true)) => {
                if self.discover_goodix_fprint_devices().is_empty() {
                    return Err(Error(
                        "Goodix USB fingerprint sensor (27c6:659c) not found".into(),
                    ));
                }
                let expected = Self::expected_goodix_fprint_rule();
                let path = self.goodix_fprint_rule_path();
                self.write_rule_and_reload(
                    &path,
                    &expected,
                    Some((GOODIX_USB_VENDOR, GOODIX_USB_PRODUCT)),
                )?;
            }
            ("goodix-fprint-no-autosuspend", Value::Bool(false)) => {
                let path = self.goodix_fprint_rule_path();
                self.remove_rule_and_reload(&path)?;
            }
            ("lnxmac-internal-keyboard", Value::Bool(true)) => {
                if !self.has_lnxmac() {
                    return Err(Error("lnxmac virtual keyboard not found".into()));
                }
                let expected = Self::expected_lnxmac_kbd_rule();
                let path = self.lnxmac_kbd_rule_path();
                self.write_rule_and_reload(&path, &expected, None)?;
                self.try_restart_lnxmac();
            }
            ("lnxmac-internal-keyboard", Value::Bool(false)) => {
                let path = self.lnxmac_kbd_rule_path();
                self.remove_rule_and_reload(&path)?;
                self.try_restart_lnxmac();
            }
            (other, val) => {
                return Err(Error(format!("unsupported udev write {other} = {val}")));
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

/// Scan `i2c_devices_dir` (`/sys/bus/i2c/devices`) for `i2c-SNSL*` touchpads backed by an
/// Intel (`0x8086`) PCI device and an `i2c_designware.*` platform controller.
pub fn discover_sensel_i2c_controllers(i2c_devices_dir: &Path) -> Vec<SenselI2cController> {
    let Ok(entries) = fs::read_dir(i2c_devices_dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("i2c-SNSL") {
            continue;
        }
        let Ok(real_path) = fs::canonicalize(entry.path()) else {
            continue;
        };
        if let Some(ctrl) = controller_from_sysfs_path(&real_path)
            && !found.contains(&ctrl)
        {
            found.push(ctrl);
        }
    }
    found.sort_by(|a, b| {
        a.pci_slot
            .cmp(&b.pci_slot)
            .then_with(|| a.platform_name.cmp(&b.platform_name))
    });
    found
}

fn controller_from_sysfs_path(path: &Path) -> Option<SenselI2cController> {
    for ancestor in path.ancestors() {
        let plat_name = ancestor.file_name()?.to_str()?;
        if !plat_name.starts_with("i2c_designware.") {
            continue;
        }
        let pci_dir = ancestor.parent()?;
        let pci_slot = pci_dir.file_name()?.to_str()?.to_owned();
        let vendor = fs::read_to_string(pci_dir.join("vendor"))
            .ok()?
            .trim()
            .to_ascii_lowercase();
        if vendor != INTEL_VENDOR_ID {
            return None;
        }
        let device = fs::read_to_string(pci_dir.join("device"))
            .ok()?
            .trim()
            .to_ascii_lowercase();
        if !is_safe_udev_token(&pci_slot)
            || !is_safe_udev_token(&device)
            || !is_safe_udev_token(plat_name)
        {
            return None;
        }
        return Some(SenselI2cController {
            pci_slot,
            pci_vendor: vendor,
            pci_device: device,
            platform_name: plat_name.to_owned(),
        });
    }
    None
}

fn is_safe_udev_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-'))
}

/// Render deterministic udev rules disabling runtime PM and D3cold on the discovered controllers.
pub fn render_sensel_udev_rules(controllers: &[SenselI2cController]) -> String {
    let mut out = String::from(
        "# Managed by lnxmaster\n\
         # Keep Intel DesignWare I2C controller hosting Sensel touchpad awake (avoid D3cold timeouts)\n",
    );
    for c in controllers {
        out.push_str(&format!(
            "ACTION==\"add|change\", SUBSYSTEM==\"pci\", KERNEL==\"{}\", ATTR{{vendor}}==\"{}\", ATTR{{device}}==\"{}\", ATTR{{power/control}}=\"on\", ATTR{{d3cold_allowed}}=\"0\"\n",
            c.pci_slot, c.pci_vendor, c.pci_device
        ));
        out.push_str(&format!(
            "ACTION==\"add|change\", SUBSYSTEM==\"platform\", KERNEL==\"{}\", ATTR{{power/control}}=\"on\"\n",
            c.platform_name
        ));
    }
    out
}

fn write_file_direct(dir: &Path, path: &Path, contents: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(path, contents)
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
        || lower.contains("operation not permitted")
}

/// Scan `usb_devices_dir` (`/sys/bus/usb/devices`) for devices matching `vendor:product`.
pub fn discover_usb_devices(usb_devices_dir: &Path, vendor: &str, product: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(usb_devices_dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let dev_path = entry.path();
        let Ok(v) = fs::read_to_string(dev_path.join("idVendor")) else {
            continue;
        };
        let Ok(p) = fs::read_to_string(dev_path.join("idProduct")) else {
            continue;
        };
        if v.trim().eq_ignore_ascii_case(vendor) && p.trim().eq_ignore_ascii_case(product) {
            found.push(dev_path);
        }
    }
    found.sort();
    found
}

/// Render deterministic udev rules disabling USB autosuspend on Goodix fingerprint sensor 27c6:659c.
pub fn render_goodix_fprint_udev_rules() -> String {
    format!(
        "# Managed by lnxmaster\n\
         # Keep Goodix USB fingerprint sensor ({GOODIX_USB_VENDOR}:{GOODIX_USB_PRODUCT}) awake (avoid USB autosuspend reset delay on unlock)\n\
         ACTION==\"add|change\", SUBSYSTEM==\"usb\", ATTR{{idVendor}}==\"{GOODIX_USB_VENDOR}\", ATTR{{idProduct}}==\"{GOODIX_USB_PRODUCT}\", ATTR{{power/control}}=\"on\"\n"
    )
}

/// Scan `input_devices_dir` (`/sys/class/input`) for `input*` entries named `lnxmac virtual keyboard`.
pub fn discover_lnxmac_virtual_keyboards(input_devices_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(input_devices_dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("input") {
            continue;
        }
        let dev_path = entry.path();
        let Ok(dev_name) = fs::read_to_string(dev_path.join("name")) else {
            continue;
        };
        if dev_name.trim() == LNXMAC_VIRTUAL_KBD_NAME {
            found.push(dev_path);
        }
    }
    found.sort();
    found
}

/// Render deterministic udev rules marking `lnxmac virtual keyboard` as an internal keyboard.
pub fn render_lnxmac_kbd_udev_rules() -> String {
    format!(
        "# Managed by lnxmaster\n\
         # Mark lnxmac virtual keyboard as internal so libinput pairs it with the built-in touchpad for disable-while-typing\n\
         ACTION==\"add|change\", SUBSYSTEM==\"input\", KERNEL==\"event*\", ATTRS{{name}}==\"{LNXMAC_VIRTUAL_KBD_NAME}\", ATTRS{{id/vendor}}==\"{LNXMAC_VENDOR}\", ATTRS{{id/product}}==\"{LNXMAC_PRODUCT}\", ENV{{ID_INTEGRATION}}=\"internal\"\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_expected_sensel_udev_rules() {
        let rules = render_sensel_udev_rules(&[SenselI2cController {
            pci_slot: "0000:00:19.1".into(),
            pci_vendor: "0x8086".into(),
            pci_device: "0xe451".into(),
            platform_name: "i2c_designware.3".into(),
        }]);
        assert!(rules.starts_with("# Managed by lnxmaster\n"));
        assert!(rules.contains(
            "ACTION==\"add|change\", SUBSYSTEM==\"pci\", KERNEL==\"0000:00:19.1\", ATTR{vendor}==\"0x8086\", ATTR{device}==\"0xe451\", ATTR{power/control}=\"on\", ATTR{d3cold_allowed}=\"0\"\n"
        ));
        assert!(rules.contains(
            "ACTION==\"add|change\", SUBSYSTEM==\"platform\", KERNEL==\"i2c_designware.3\", ATTR{power/control}=\"on\"\n"
        ));
    }

    #[test]
    fn renders_expected_lnxmac_kbd_udev_rules() {
        let rules = render_lnxmac_kbd_udev_rules();
        assert!(rules.starts_with("# Managed by lnxmaster\n"));
        assert!(rules.contains(
            "ACTION==\"add|change\", SUBSYSTEM==\"input\", KERNEL==\"event*\", ATTRS{name}==\"lnxmac virtual keyboard\", ATTRS{id/vendor}==\"1209\", ATTRS{id/product}==\"4c4d\", ENV{ID_INTEGRATION}=\"internal\"\n"
        ));
    }
}
