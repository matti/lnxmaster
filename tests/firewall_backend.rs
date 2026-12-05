//! Integration tests for the firewalld backend against fake `firewall-cmd` and `systemctl`
//! scripts in a temp dir. Never touches host firewalld or invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::Firewall;
use lnxmaster::settings::{Effect, FIREWALL_SCHEMA, Match, Setting};
use lnxmaster::value::Value;
use std::borrow::Cow;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lnxmaster-firewall-{label}-{}-{id}",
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

const FIREWALL_SETTINGS: &[Setting] = &[
    Setting {
        schema: FIREWALL_SCHEMA,
        key: "enabled",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Enable firewalld system firewall",
    },
    Setting {
        schema: FIREWALL_SCHEMA,
        key: "default-zone",
        value: Value::Str(Cow::Borrowed("drop")),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Firewall default zone: drop",
    },
];

fn write_mocks(
    dir: &Path,
    initial_active: bool,
    initial_zone: &str,
) -> (PathBuf, PathBuf, PathBuf) {
    let active_file = dir.join("active.state");
    let zone_file = dir.join("zone.state");
    fs::write(&active_file, if initial_active { "1\n" } else { "0\n" }).unwrap();
    fs::write(&zone_file, format!("{initial_zone}\n")).unwrap();

    let systemctl = dir.join("systemctl");
    let systemctl_body = format!(
        r#"#!/bin/sh
set -eu
ACTIVE="{}"
case "$1" in
  --version)
    echo "systemd 257"
    ;;
  is-enabled)
    if [ "$(cat "$ACTIVE")" = "1" ]; then echo "enabled"; exit 0; else echo "disabled"; exit 1; fi
    ;;
  is-active)
    if [ "$(cat "$ACTIVE")" = "1" ]; then echo "active"; exit 0; else echo "inactive"; exit 3; fi
    ;;
  enable)
    echo "1" > "$ACTIVE"
    ;;
  disable)
    echo "0" > "$ACTIVE"
    ;;
  *)
    echo "unexpected systemctl args: $*" >&2
    exit 1
    ;;
esac
"#,
        active_file.display()
    );
    fs::write(&systemctl, systemctl_body).unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let firewall_cmd = dir.join("firewall-cmd");
    let fw_body = format!(
        r#"#!/bin/sh
set -eu
ACTIVE="{}"
ZONE="{}"
case "$1" in
  --version)
    echo "2.3.0"
    ;;
  --get-default-zone)
    if [ "$(cat "$ACTIVE")" != "1" ]; then
      echo "FirewallD is not running" >&2
      exit 252
    fi
    cat "$ZONE"
    ;;
  --set-default-zone=*)
    if [ "$(cat "$ACTIVE")" != "1" ]; then
      echo "FirewallD is not running" >&2
      exit 252
    fi
    printf '%s\n' "${{1#--set-default-zone=}}" > "$ZONE"
    ;;
  *)
    echo "unexpected firewall-cmd args: $*" >&2
    exit 1
    ;;
esac
"#,
        active_file.display(),
        zone_file.display()
    );
    fs::write(&firewall_cmd, fw_body).unwrap();
    fs::set_permissions(&firewall_cmd, fs::Permissions::from_mode(0o755)).unwrap();

    (firewall_cmd, systemctl, zone_file)
}

#[test]
fn firewall_dry_run_apply_and_idempotency_from_stopped() {
    let dir = TempDir::new("stopped");
    let (fw_bin, sc_bin, zone_file) = write_mocks(&dir.0, false, "FedoraWorkstation");
    let mut fw = Firewall::with_bins(&fw_bin, &sc_bin);

    let dry = apply(&mut fw, FIREWALL_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert_eq!(dry.entries[1].status, Status::WouldChange);
    assert_eq!(
        fs::read_to_string(&zone_file).unwrap(),
        "FedoraWorkstation\n"
    );

    let first = apply(&mut fw, FIREWALL_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert_eq!(first.entries[1].status, Status::Changed);
    assert_eq!(fs::read_to_string(&zone_file).unwrap(), "drop\n");

    let second = apply(&mut fw, FIREWALL_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert!(
        second.entries.iter().all(|e| e.status == Status::Unchanged),
        "expected unchanged on second run, got: {:?}",
        second.entries
    );
}

#[test]
fn firewall_active_fedora_workstation_switches_to_drop() {
    let dir = TempDir::new("active");
    let (fw_bin, sc_bin, zone_file) = write_mocks(&dir.0, true, "FedoraWorkstation");
    let mut fw = Firewall::with_bins(&fw_bin, &sc_bin);

    let outcome = apply(&mut fw, FIREWALL_SETTINGS, Mode::Apply);
    assert!(
        !outcome.has_failures(),
        "apply failed: {:?}",
        outcome.entries
    );
    assert_eq!(outcome.entries[0].status, Status::Unchanged);
    assert_eq!(outcome.entries[1].status, Status::Changed);
    assert_eq!(fs::read_to_string(&zone_file).unwrap(), "drop\n");
}

#[test]
fn firewall_missing_binary_is_skipped() {
    let dir = TempDir::new("missing");
    let mut fw = Firewall::with_bins(dir.0.join("no-firewall-cmd"), dir.0.join("no-systemctl"));

    let outcome = apply(&mut fw, FIREWALL_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert!(
        outcome
            .entries
            .iter()
            .all(|e| e.status == Status::Skipped("firewalld not installed".into()))
    );
}
