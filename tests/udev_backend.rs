//! Integration tests for the udev backend using synthetic sysfs trees and a mock `udevadm`
//! binary in a temp dir. Never touches host `/sys`, `/etc/udev`, or invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::Udev;
use lnxmaster::settings::{Effect, Match, Setting, UDEV_SCHEMA};
use lnxmaster::value::Value;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lnxmaster-udev-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const UDEV_SETTINGS: &[Setting] = &[Setting {
    schema: UDEV_SCHEMA,
    key: "sensel-i2c-no-runtime-pm",
    value: Value::Bool(true),
    matching: Match::Exact,
    effect: Effect::Reboot,
    description: "Disable runtime PM and D3cold on Intel DesignWare I2C hosting Sensel touchpad",
}];

fn write_mock_udevadm_with_usb(dir: &Path, usb_control_path: Option<&Path>) -> (PathBuf, PathBuf) {
    let log = dir.join("udevadm.log");
    let bin = dir.join("udevadm");
    let trigger_effect = match usb_control_path {
        Some(p) => format!("printf 'on\\n' > \"{}\"", p.display()),
        None => ":".to_string(),
    };
    let script = format!(
        r#"#!/bin/sh
set -eu
case "$1" in
  --version)
    echo "259"
    ;;
  control)
    printf '%s\n' "$*" >> "{log}"
    ;;
  trigger)
    printf '%s\n' "$*" >> "{log}"
    {trigger_effect}
    ;;
  *)
    echo "unexpected udevadm args: $*" >&2
    exit 1
    ;;
esac
"#,
        log = log.display(),
        trigger_effect = trigger_effect
    );
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    (bin, log)
}

fn write_mock_udevadm(dir: &Path) -> (PathBuf, PathBuf) {
    write_mock_udevadm_with_usb(dir, None)
}

fn seed_sensel_sysfs(root: &Path, vendor: &str, device: &str) -> PathBuf {
    let pci_dir = root.join("devices/pci0000:00/0000:00:19.1");
    let sensel_real = pci_dir.join("i2c_designware.3/i2c-3/i2c-SNSL0035:00");
    fs::create_dir_all(&sensel_real).unwrap();
    fs::write(pci_dir.join("vendor"), format!("{vendor}\n")).unwrap();
    fs::write(pci_dir.join("device"), format!("{device}\n")).unwrap();

    let i2c_bus = root.join("bus/i2c/devices");
    fs::create_dir_all(&i2c_bus).unwrap();
    symlink(&sensel_real, i2c_bus.join("i2c-SNSL0035:00")).unwrap();
    i2c_bus
}

#[test]
fn udev_sensel_dry_run_apply_and_idempotency() {
    let dir = TempDir::new("sensel");
    let i2c_bus = seed_sensel_sysfs(&dir.0, "0x8086", "0xe451");
    let rules_dir = dir.0.join("rules.d");
    let (udevadm, log) = write_mock_udevadm(&dir.0);
    let mut udev = Udev::with_test_env(&i2c_bus, &rules_dir, &udevadm);

    let dry = apply(&mut udev, UDEV_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(dry.needs_reboot());
    assert!(!udev.sensel_rule_path().exists());
    assert!(!log.exists());

    let first = apply(&mut udev, UDEV_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert!(first.needs_reboot());
    let rule = fs::read_to_string(udev.sensel_rule_path()).unwrap();
    assert!(rule.contains("KERNEL==\"0000:00:19.1\""));
    assert!(rule.contains("ATTR{vendor}==\"0x8086\""));
    assert!(rule.contains("ATTR{device}==\"0xe451\""));
    assert!(rule.contains("ATTR{power/control}=\"on\", ATTR{d3cold_allowed}=\"0\""));
    assert!(rule.contains("KERNEL==\"i2c_designware.3\", ATTR{power/control}=\"on\""));
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "control --reload-rules\n"
    );

    let second = apply(&mut udev, UDEV_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert_eq!(second.entries[0].status, Status::Unchanged);
    assert!(!second.needs_reboot());
    // Still only one reload from the first apply.
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "control --reload-rules\n"
    );
}

#[test]
fn udev_skips_when_sensel_hardware_or_intel_vendor_absent() {
    let dir = TempDir::new("absent");
    let i2c_bus = seed_sensel_sysfs(&dir.0, "0x1022", "0x1234");
    let rules_dir = dir.0.join("rules.d");
    let (udevadm, _) = write_mock_udevadm(&dir.0);
    let mut udev = Udev::with_test_env(&i2c_bus, &rules_dir, &udevadm);

    let outcome = apply(&mut udev, UDEV_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert_eq!(
        outcome.entries[0].status,
        Status::Skipped("Sensel I2C touchpad on Intel DesignWare I2C not present".into())
    );
    assert!(!udev.sensel_rule_path().exists());
}

#[test]
fn udev_skips_when_udevadm_missing() {
    let dir = TempDir::new("no-udevadm");
    let i2c_bus = seed_sensel_sysfs(&dir.0, "0x8086", "0xe451");
    let mut udev = Udev::with_test_env(&i2c_bus, dir.0.join("rules.d"), dir.0.join("no-udevadm"));

    let outcome = apply(&mut udev, UDEV_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert_eq!(
        outcome.entries[0].status,
        Status::Skipped("udevadm not installed".into())
    );
}

#[test]
fn udev_goodix_fprint_dry_run_apply_idempotency_and_skip() {
    let dir = TempDir::new("goodix");
    let i2c_bus = dir.0.join("i2c");
    let usb_bus = dir.0.join("usb");
    let rules_dir = dir.0.join("rules.d");
    let dev_dir = usb_bus.join("3-7");
    fs::create_dir_all(dev_dir.join("power")).unwrap();
    fs::write(dev_dir.join("idVendor"), "27c6\n").unwrap();
    fs::write(dev_dir.join("idProduct"), "659c\n").unwrap();
    let control_path = dev_dir.join("power/control");
    fs::write(&control_path, "auto\n").unwrap();

    let (udevadm, log) = write_mock_udevadm_with_usb(&dir.0, Some(&control_path));
    let mut udev =
        Udev::with_test_env(&i2c_bus, &rules_dir, &udevadm).with_usb_devices_dir(&usb_bus);

    let setting = &[Setting {
        schema: UDEV_SCHEMA,
        key: "goodix-fprint-no-autosuspend",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Disable USB autosuspend on Goodix fingerprint sensor (27c6:659c)",
    }];

    let dry = apply(&mut udev, setting, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(!udev.goodix_fprint_rule_path().exists());
    assert!(!log.exists());

    let first = apply(&mut udev, setting, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    let rule = fs::read_to_string(udev.goodix_fprint_rule_path()).unwrap();
    assert!(rule.contains("ATTR{idVendor}==\"27c6\""));
    assert!(rule.contains("ATTR{idProduct}==\"659c\""));
    assert!(rule.contains("ATTR{power/control}=\"on\""));
    assert_eq!(fs::read_to_string(&control_path).unwrap().trim(), "on");
    let logged = fs::read_to_string(&log).unwrap();
    assert!(logged.contains("control --reload-rules\n"));
    assert!(logged.contains("trigger --settle --action=change --subsystem-match=usb --attr-match=idVendor=27c6 --attr-match=idProduct=659c\n"));

    let second = apply(&mut udev, setting, Mode::Apply);
    assert!(!second.has_failures());
    assert_eq!(second.entries[0].status, Status::Unchanged);

    // Disable removes rule.
    let mut disable = setting[0].clone();
    disable.value = Value::Bool(false);
    let disabled = apply(&mut udev, std::slice::from_ref(&disable), Mode::Apply);
    assert!(!disabled.has_failures());
    assert_eq!(disabled.entries[0].status, Status::Changed);
    assert!(!udev.goodix_fprint_rule_path().exists());

    // Skipped when Goodix USB device is absent.
    let empty_usb = dir.0.join("empty-usb");
    fs::create_dir_all(&empty_usb).unwrap();
    let mut udev_absent =
        Udev::with_test_env(&i2c_bus, &rules_dir, &udevadm).with_usb_devices_dir(&empty_usb);
    let skipped = apply(&mut udev_absent, setting, Mode::Apply);
    assert!(!skipped.has_failures());
    assert_eq!(
        skipped.entries[0].status,
        Status::Skipped("Goodix USB fingerprint sensor (27c6:659c) not present".into())
    );
}

fn write_mock_systemctl(dir: &Path) -> (PathBuf, PathBuf) {
    let log = dir.join("systemctl.log");
    let bin = dir.join("systemctl");
    let script = format!(
        r#"#!/bin/sh
set -eu
case "$1" in
  --version)
    echo "systemd 259"
    ;;
  --user)
    printf '%s\n' "$*" >> "{log}"
    ;;
  *)
    echo "unexpected systemctl args: $*" >&2
    exit 1
    ;;
esac
"#,
        log = log.display(),
    );
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    (bin, log)
}

#[test]
fn udev_lnxmac_kbd_dry_run_apply_idempotency_and_skip() {
    let dir = TempDir::new("lnxmac-kbd");
    let i2c_bus = dir.0.join("i2c");
    let input_dir = dir.0.join("input");
    let rules_dir = dir.0.join("rules.d");
    let kbd_dir = input_dir.join("input26");
    fs::create_dir_all(&kbd_dir).unwrap();
    fs::write(kbd_dir.join("name"), "lnxmac virtual keyboard\n").unwrap();

    let (udevadm, udev_log) = write_mock_udevadm(&dir.0);
    let (systemctl, sys_log) = write_mock_systemctl(&dir.0);
    let mut udev = Udev::with_test_env(&i2c_bus, &rules_dir, &udevadm)
        .with_input_devices_dir(&input_dir)
        .with_systemctl_bin(&systemctl);

    let setting = &[Setting {
        schema: UDEV_SCHEMA,
        key: "lnxmac-internal-keyboard",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Mark lnxmac virtual keyboard as internal so libinput pairs it for disable-while-typing",
    }];

    // Dry-run detects change without writing rules or restarting services.
    let dry = apply(&mut udev, setting, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(!udev.lnxmac_kbd_rule_path().exists());
    assert!(!udev_log.exists());
    assert!(!sys_log.exists());

    // First apply writes rule, reloads udev, and tries to restart lnxmac.service.
    let first = apply(&mut udev, setting, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    let rule = fs::read_to_string(udev.lnxmac_kbd_rule_path()).unwrap();
    assert!(rule.contains("ATTRS{name}==\"lnxmac virtual keyboard\""));
    assert!(rule.contains("ATTRS{id/vendor}==\"1209\""));
    assert!(rule.contains("ATTRS{id/product}==\"4c4d\""));
    assert!(rule.contains("ENV{ID_INTEGRATION}=\"internal\""));
    assert_eq!(
        fs::read_to_string(&udev_log).unwrap(),
        "control --reload-rules\n"
    );
    assert_eq!(
        fs::read_to_string(&sys_log).unwrap(),
        "--user try-restart lnxmac.service\n"
    );

    // Second apply is a no-op with no extra reloads or restarts.
    let second = apply(&mut udev, setting, Mode::Apply);
    assert!(!second.has_failures());
    assert_eq!(second.entries[0].status, Status::Unchanged);
    assert_eq!(
        fs::read_to_string(&udev_log).unwrap(),
        "control --reload-rules\n"
    );
    assert_eq!(
        fs::read_to_string(&sys_log).unwrap(),
        "--user try-restart lnxmac.service\n"
    );

    // Disable removes rule and restarts lnxmac.service.
    let mut disable = setting[0].clone();
    disable.value = Value::Bool(false);
    let disabled = apply(&mut udev, std::slice::from_ref(&disable), Mode::Apply);
    assert!(!disabled.has_failures());
    assert_eq!(disabled.entries[0].status, Status::Changed);
    assert!(!udev.lnxmac_kbd_rule_path().exists());
    assert_eq!(
        fs::read_to_string(&sys_log).unwrap(),
        "--user try-restart lnxmac.service\n--user try-restart lnxmac.service\n"
    );

    // Also detected via 99-lnxmac-uinput.rules when sysfs virtual keyboard is absent.
    let empty_input = dir.0.join("empty-input");
    fs::create_dir_all(&empty_input).unwrap();
    let rules_with_uinput = dir.0.join("rules-with-uinput");
    fs::create_dir_all(&rules_with_uinput).unwrap();
    fs::write(
        rules_with_uinput.join("99-lnxmac-uinput.rules"),
        "KERNEL==\"uinput\", GROUP=\"input\", MODE=\"0660\", OPTIONS+=\"static_node=uinput\"\n",
    )
    .unwrap();
    let mut udev_via_rule = Udev::with_test_env(&i2c_bus, &rules_with_uinput, &udevadm)
        .with_input_devices_dir(&empty_input)
        .with_systemctl_bin(&systemctl);
    let dry_via_rule = apply(&mut udev_via_rule, setting, Mode::DryRun);
    assert!(!dry_via_rule.has_failures());
    assert_eq!(dry_via_rule.entries[0].status, Status::WouldChange);

    // Skipped when neither 99-lnxmac-uinput.rules nor virtual keyboard is present.
    let mut udev_absent = Udev::with_test_env(&i2c_bus, &rules_dir, &udevadm)
        .with_input_devices_dir(&empty_input)
        .with_systemctl_bin(&systemctl);
    let skipped = apply(&mut udev_absent, setting, Mode::Apply);
    assert!(!skipped.has_failures());
    assert_eq!(
        skipped.entries[0].status,
        Status::Skipped("lnxmac virtual keyboard not present".into())
    );
}
