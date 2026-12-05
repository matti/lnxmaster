//! Integration tests for the vconsole backend against a fake `systemctl` script and isolated
//! `vconsole.conf` and font directory in a temp dir. Never touches host `/etc/vconsole.conf` or
//! invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::{Prefs, Vconsole};
use lnxmaster::settings::{Effect, Match, Setting, VCONSOLE_SCHEMA};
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
            "lnxmaster-vconsole-{label}-{}-{id}",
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

const VCONSOLE_SETTINGS: &[Setting] = &[Setting {
    schema: VCONSOLE_SCHEMA,
    key: "font",
    value: Value::Str(Cow::Borrowed("latarcyrheb-sun32")),
    matching: Match::Exact,
    effect: Effect::Immediate,
    description: "Virtual console font: latarcyrheb-sun32",
}];

fn write_mock_systemctl(dir: &Path, has_vconsole_unit: bool) -> (PathBuf, PathBuf) {
    let restarts = dir.join("restarts.log");
    let systemctl = dir.join("systemctl");
    let script = format!(
        r#"#!/bin/sh
set -eu
RESTARTS="{restarts}"
HAS_UNIT="{has_unit}"

case "$1" in
  --version)
    echo "systemd 259"
    ;;
  list-unit-files)
    if [ "$HAS_UNIT" = "1" ] && [ "${{3:-}}" = "systemd-vconsole-setup.service" ]; then
      echo "systemd-vconsole-setup.service static -"
      exit 0
    fi
    exit 1
    ;;
  restart)
    echo "$2" >> "$RESTARTS"
    ;;
  *)
    echo "unexpected systemctl args: $*" >&2
    exit 2
    ;;
esac
"#,
        restarts = restarts.display(),
        has_unit = if has_vconsole_unit { "1" } else { "0" },
    );
    fs::write(&systemctl, script).unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();
    (systemctl, restarts)
}

#[test]
fn vconsole_dry_run_apply_and_idempotency() {
    let dir = TempDir::new("roundtrip");
    let conf_path = dir.0.join("vconsole.conf");
    fs::write(&conf_path, "KEYMAP=\"fi\"\nFONT=\"eurlatgr\"\n").unwrap();

    let font_dir = dir.0.join("consolefonts");
    fs::create_dir_all(&font_dir).unwrap();
    fs::write(font_dir.join("latarcyrheb-sun32.psfu.gz"), b"fake font").unwrap();

    let (systemctl, restarts) = write_mock_systemctl(&dir.0, true);
    let mut prefs = Vconsole::with_test_env(&conf_path, vec![font_dir], &systemctl);

    // Dry-run reports WouldChange and writes nothing.
    let dry = apply(&mut prefs, VCONSOLE_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures());
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert_eq!(
        dry.entries[0].old,
        Some(Value::Str(Cow::Owned("eurlatgr".into())))
    );
    assert_eq!(
        fs::read_to_string(&conf_path).unwrap(),
        "KEYMAP=\"fi\"\nFONT=\"eurlatgr\"\n"
    );
    assert!(!restarts.exists());

    // Apply updates FONT while preserving KEYMAP and restarts systemd-vconsole-setup.service.
    let first = apply(&mut prefs, VCONSOLE_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert_eq!(
        fs::read_to_string(&conf_path).unwrap(),
        "KEYMAP=\"fi\"\nFONT=\"latarcyrheb-sun32\"\n"
    );
    assert_eq!(
        fs::read_to_string(&restarts).unwrap(),
        "systemd-vconsole-setup.service\n"
    );

    // Re-running is a no-op with zero additional restarts.
    let second = apply(&mut prefs, VCONSOLE_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert_eq!(second.entries[0].status, Status::Unchanged);
    assert_eq!(
        fs::read_to_string(&restarts).unwrap(),
        "systemd-vconsole-setup.service\n"
    );
}

#[test]
fn vconsole_skips_when_unit_or_font_missing() {
    let dir = TempDir::new("skip");
    let conf_path = dir.0.join("vconsole.conf");
    let font_dir = dir.0.join("consolefonts");
    fs::create_dir_all(&font_dir).unwrap();

    // Missing systemd-vconsole-setup.service
    let (systemctl_no_unit, _) = write_mock_systemctl(&dir.0, false);
    let mut no_unit =
        Vconsole::with_test_env(&conf_path, vec![font_dir.clone()], &systemctl_no_unit);
    let out = apply(&mut no_unit, VCONSOLE_SETTINGS, Mode::Apply);
    assert!(matches!(out.entries[0].status, Status::Skipped(_)));
    assert!(!conf_path.exists());

    // Unit exists, font missing
    let (systemctl_ok, _) = write_mock_systemctl(&dir.0, true);
    let mut no_font = Vconsole::with_test_env(&conf_path, vec![font_dir], &systemctl_ok);
    let out = apply(&mut no_font, VCONSOLE_SETTINGS, Mode::Apply);
    assert!(matches!(out.entries[0].status, Status::Skipped(_)));
    assert!(!conf_path.exists());
}

#[test]
fn vconsole_rejects_uninstalled_or_invalid_font_on_direct_write() {
    let dir = TempDir::new("reject");
    let conf_path = dir.0.join("vconsole.conf");
    let font_dir = dir.0.join("consolefonts");
    fs::create_dir_all(&font_dir).unwrap();
    let (systemctl, _) = write_mock_systemctl(&dir.0, true);
    let mut prefs = Vconsole::with_test_env(&conf_path, vec![font_dir], &systemctl);

    assert!(
        prefs
            .write(
                VCONSOLE_SCHEMA,
                "font",
                &Value::Str(Cow::Borrowed("missing"))
            )
            .is_err()
    );
    assert!(
        prefs
            .write(
                VCONSOLE_SCHEMA,
                "font",
                &Value::Str(Cow::Borrowed("../evil"))
            )
            .is_err()
    );
    assert!(!conf_path.exists());
}
