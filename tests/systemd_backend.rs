//! Integration tests for the systemd backend against a fake `systemctl` script and isolated
//! drop-in directory in a temp dir. Never touches host `/etc/systemd` or invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::Systemd;
use lnxmaster::settings::{Effect, Match, SYSTEMD_SCHEMA, Setting};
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
            "lnxmaster-systemd-{label}-{}-{id}",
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

const SYSTEMD_SETTINGS: &[Setting] = &[
    Setting {
        schema: SYSTEMD_SCHEMA,
        key: "default-timeout-stop",
        value: Value::Str(Cow::Borrowed("15s")),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Systemd default stop timeout: 15s",
    },
    Setting {
        schema: SYSTEMD_SCHEMA,
        key: "reboot-watchdog",
        value: Value::Str(Cow::Borrowed("30s")),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Systemd hardware reboot watchdog: 30s",
    },
    Setting {
        schema: SYSTEMD_SCHEMA,
        key: "kexec-watchdog",
        value: Value::Str(Cow::Borrowed("30s")),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Systemd hardware kexec watchdog: 30s",
    },
    Setting {
        schema: SYSTEMD_SCHEMA,
        key: "modemmanager-fast-stop",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Cap ModemManager stop timeout to 10s without abort coredump",
    },
];

fn write_mock_systemctl(dir: &Path, etc_dir: &Path, has_modemmanager: bool) -> (PathBuf, PathBuf) {
    let reloads = dir.join("reloads.log");
    let state_dir = dir.join("live-state");
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(state_dir.join("DefaultTimeoutStopUSec"), "45s\n").unwrap();
    fs::write(state_dir.join("RebootWatchdogUSec"), "10min\n").unwrap();
    fs::write(state_dir.join("KExecWatchdogUSec"), "0\n").unwrap();
    fs::write(state_dir.join("mm.TimeoutStopUSec"), "45s\n").unwrap();
    fs::write(state_dir.join("mm.TimeoutStopFailureMode"), "abort\n").unwrap();

    let systemctl = dir.join("systemctl");
    let script = format!(
        r#"#!/bin/sh
set -eu
ETC="{etc}"
STATE="{state}"
RELOADS="{reloads}"
HAS_MM="{has_mm}"

read_key() {{
  file="$1"
  key="$2"
  default="$3"
  if [ -f "$file" ]; then
    val=$(grep -E "^${{key}}=" "$file" | tail -n 1 | cut -d= -f2- || true)
    if [ -n "$val" ]; then
      printf '%s\n' "$val"
      return
    fi
  fi
  printf '%s\n' "$default"
}}

case "$1" in
  --version)
    echo "systemd 259"
    ;;
  list-unit-files)
    if [ "$HAS_MM" = "1" ] && [ "${{3:-}}" = "ModemManager.service" ]; then
      echo "ModemManager.service enabled enabled"
      exit 0
    fi
    exit 1
    ;;
  daemon-reload)
    echo "reload" >> "$RELOADS"
    sys_conf="$ETC/system.conf.d/99-lnxmaster.conf"
    read_key "$sys_conf" DefaultTimeoutStopSec 45s > "$STATE/DefaultTimeoutStopUSec"
    read_key "$sys_conf" RebootWatchdogSec 10min > "$STATE/RebootWatchdogUSec"
    read_key "$sys_conf" KExecWatchdogSec 0 > "$STATE/KExecWatchdogUSec"
    mm_conf="$ETC/system/ModemManager.service.d/99-lnxmaster.conf"
    read_key "$mm_conf" TimeoutStopSec 45s > "$STATE/mm.TimeoutStopUSec"
    read_key "$mm_conf" TimeoutStopFailureMode abort > "$STATE/mm.TimeoutStopFailureMode"
    ;;
  show)
    shift
    unit=""
    prop=""
    for arg in "$@"; do
      case "$arg" in
        --property=*) prop="${{arg#--property=}}" ;;
        --value) ;;
        *) unit="$arg" ;;
      esac
    done
    if [ "$unit" = "ModemManager.service" ]; then
      cat "$STATE/mm.$prop"
    else
      cat "$STATE/$prop"
    fi
    ;;
  *)
    echo "unexpected systemctl args: $*" >&2
    exit 1
    ;;
esac
"#,
        etc = etc_dir.display(),
        state = state_dir.display(),
        reloads = reloads.display(),
        has_mm = if has_modemmanager { "1" } else { "0" },
    );
    fs::write(&systemctl, script).unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();
    (systemctl, reloads)
}

#[test]
fn systemd_dry_run_apply_and_idempotency() {
    let dir = TempDir::new("full");
    let etc_dir = dir.0.join("etc-systemd");
    let (sc_bin, reloads) = write_mock_systemctl(&dir.0, &etc_dir, true);
    let mut sd = Systemd::with_test_env(&etc_dir, &sc_bin);

    let dry = apply(&mut sd, SYSTEMD_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert!(
        dry.entries.iter().all(|e| e.status == Status::WouldChange),
        "expected all WouldChange, got: {:?}",
        dry.entries
    );
    assert!(!sd.system_conf_dropin().exists());
    assert!(!sd.modemmanager_dropin().exists());
    assert!(!reloads.exists());

    let first = apply(&mut sd, SYSTEMD_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert!(
        first.entries.iter().all(|e| e.status == Status::Changed),
        "expected all Changed, got: {:?}",
        first.entries
    );
    assert_eq!(
        fs::read_to_string(sd.system_conf_dropin()).unwrap(),
        "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=15s\nRebootWatchdogSec=30s\nKExecWatchdogSec=30s\n"
    );
    assert_eq!(
        fs::read_to_string(sd.modemmanager_dropin()).unwrap(),
        "# Managed by lnxmaster\n[Service]\nTimeoutStopSec=10s\nTimeoutStopFailureMode=terminate\n"
    );

    let second = apply(&mut sd, SYSTEMD_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert!(
        second.entries.iter().all(|e| e.status == Status::Unchanged),
        "expected all Unchanged, got: {:?}",
        second.entries
    );
}

#[test]
fn modemmanager_is_skipped_when_unit_is_absent() {
    let dir = TempDir::new("no-mm");
    let etc_dir = dir.0.join("etc-systemd");
    let (sc_bin, _) = write_mock_systemctl(&dir.0, &etc_dir, false);
    let mut sd = Systemd::with_test_env(&etc_dir, &sc_bin);

    let outcome = apply(&mut sd, SYSTEMD_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert_eq!(outcome.entries[0].status, Status::Changed);
    assert_eq!(outcome.entries[1].status, Status::Changed);
    assert_eq!(outcome.entries[2].status, Status::Changed);
    assert_eq!(
        outcome.entries[3].status,
        Status::Skipped("ModemManager not installed".into())
    );
    assert!(!sd.modemmanager_dropin().exists());
}

#[test]
fn systemd_missing_binary_is_skipped() {
    let dir = TempDir::new("missing");
    let mut sd = Systemd::with_test_env(dir.0.join("etc-systemd"), dir.0.join("no-systemctl"));

    let outcome = apply(&mut sd, SYSTEMD_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert!(
        outcome
            .entries
            .iter()
            .all(|e| e.status == Status::Skipped("systemd not installed".into()))
    );
}

#[test]
fn vt9_raw_getty_and_vt3_bareland_apply_idempotently() {
    let dir = TempDir::new("vt");
    let etc_dir = dir.0.join("etc-systemd");
    let state_dir = dir.0.join("vt-state");
    fs::create_dir_all(&state_dir).unwrap();
    let bareland_bin = dir.0.join("bareland");
    fs::write(&bareland_bin, "#!/bin/sh\n").unwrap();

    let systemctl = dir.0.join("systemctl");
    let script = format!(
        r#"#!/bin/sh
set -eu
ETC="{etc}"
STATE="{state}"
case "$1" in
  --version)
    echo "systemd 259"
    ;;
  list-unit-files)
    case "${{3:-}}" in
      getty@.service|kmsconvt@.service) echo "${{3}} enabled enabled"; exit 0 ;;
      *) exit 1 ;;
    esac
    ;;
  is-enabled)
    unit="$2"
    if [ -L "$ETC/system/$unit" ] && [ "$(readlink "$ETC/system/$unit")" = "/dev/null" ]; then
      echo "masked"
      exit 0
    fi
    if [ -f "$STATE/enabled-$unit" ]; then
      echo "enabled"
      exit 0
    fi
    echo "disabled"
    exit 1
    ;;
  mask)
    mkdir -p "$ETC/system"
    ln -sf /dev/null "$ETC/system/$2"
    ;;
  disable)
    shift
    [ "${{1:-}}" = "--now" ] && shift
    rm -f "$STATE/enabled-$1"
    ;;
  enable)
    shift
    [ "${{1:-}}" = "--now" ] && shift
    touch "$STATE/enabled-$1"
    ;;
  restart|try-restart)
    ;;
  daemon-reload)
    ;;
  *)
    echo "unexpected systemctl args: $*" >&2
    exit 1
    ;;
esac
"#,
        etc = etc_dir.display(),
        state = state_dir.display(),
    );
    fs::write(&systemctl, script).unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let vt_settings = &[
        Setting {
            schema: SYSTEMD_SCHEMA,
            key: "vt9-raw-getty",
            value: Value::Bool(true),
            matching: Match::Exact,
            effect: Effect::Immediate,
            description: "Dedicate vt9 to raw agetty rescue shell",
        },
        Setting {
            schema: SYSTEMD_SCHEMA,
            key: "vt3-bareland",
            value: Value::Bool(true),
            matching: Match::Exact,
            effect: Effect::Immediate,
            description: "Dedicate vt3 to bareland HMI",
        },
        Setting {
            schema: SYSTEMD_SCHEMA,
            key: "vt-placeholders",
            value: Value::Bool(true),
            matching: Match::Exact,
            effect: Effect::Immediate,
            description: "Install VT4..VT9 placeholder banners",
        },
    ];

    // Without bareland binary, vt3-bareland is skipped while vt9-raw-getty and placeholders apply.
    let mut sd_no_bareland = Systemd::with_test_env(&etc_dir, &systemctl);
    let res = apply(&mut sd_no_bareland, vt_settings, Mode::DryRun);
    assert!(!res.has_failures(), "{:?}", res.entries);
    assert_eq!(res.entries[0].status, Status::WouldChange);
    assert_eq!(
        res.entries[1].status,
        Status::Skipped("bareland not installed".into())
    );
    assert_eq!(res.entries[2].status, Status::WouldChange);

    // With bareland binary present, all three VT settings apply idempotently.
    let mut sd = Systemd::with_test_env(&etc_dir, &systemctl).with_bareland_env(
        &bareland_bin,
        "mpa",
        "/home/mpa",
        1000,
    );
    let first = apply(&mut sd, vt_settings, Mode::Apply);
    assert!(!first.has_failures(), "{:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert_eq!(first.entries[1].status, Status::Changed);
    assert_eq!(first.entries[2].status, Status::Changed);
    assert!(sd.bareland_vt3_unit_path().is_file());
    assert!(sd.system_bareland_bin().is_file());
    assert!(sd.vt_issue_path(4).is_file());
    assert!(sd.vt_issue_path(9).is_file());
    assert!(
        fs::read_to_string(sd.vt_issue_path(4))
            .unwrap()
            .contains("[vt4 macOS]")
    );
    assert!(
        fs::read_to_string(sd.vt_issue_path(9))
            .unwrap()
            .contains("[vt9 raw TTY]")
    );
    assert!(sd.vt_placeholder_dropin(4).is_file());
    assert!(sd.vt_placeholder_dropin(9).is_file());
    assert_eq!(
        fs::read_link(etc_dir.join("system/kmsconvt@tty9.service")).unwrap(),
        Path::new("/dev/null")
    );
    assert_eq!(
        fs::read_link(etc_dir.join("system/kmsconvt@tty3.service")).unwrap(),
        Path::new("/dev/null")
    );

    let second = apply(&mut sd, vt_settings, Mode::Apply);
    assert!(!second.has_failures(), "{:?}", second.entries);
    assert_eq!(second.entries[0].status, Status::Unchanged);
    assert_eq!(second.entries[1].status, Status::Unchanged);
    assert_eq!(second.entries[2].status, Status::Unchanged);
}
