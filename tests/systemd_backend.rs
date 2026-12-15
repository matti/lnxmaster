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
            key: "vt2-gnome-no-kmscon",
            value: Value::Bool(true),
            matching: Match::Exact,
            effect: Effect::Immediate,
            description: "Mask kmsconvt@tty2 for GDM GNOME",
        },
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

    // Without bareland binary, vt3-bareland is skipped while vt2/vt9/placeholders apply.
    let mut sd_no_bareland = Systemd::with_test_env(&etc_dir, &systemctl);
    let res = apply(&mut sd_no_bareland, vt_settings, Mode::DryRun);
    assert!(!res.has_failures(), "{:?}", res.entries);
    assert_eq!(res.entries[0].status, Status::WouldChange);
    assert_eq!(res.entries[1].status, Status::WouldChange);
    assert_eq!(
        res.entries[2].status,
        Status::Skipped("bareland not installed".into())
    );
    assert_eq!(res.entries[3].status, Status::WouldChange);

    // With bareland binary present, all four VT settings apply idempotently.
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
    assert_eq!(first.entries[3].status, Status::Changed);
    assert!(sd.bareland_vt3_unit_path().is_file());
    assert!(sd.system_bareland_bin().is_file());
    assert!(sd.bareland_vt3_bin().is_file());
    let bareland_unit = fs::read_to_string(sd.bareland_vt3_unit_path()).unwrap();
    assert!(bareland_unit.contains("XDG_SESSION_TYPE=tty"));
    assert!(!bareland_unit.contains("XDG_SESSION_TYPE=wayland"));
    let bareland_launcher = fs::read_to_string(sd.bareland_vt3_bin()).unwrap();
    assert!(bareland_launcher.contains("export XDG_SESSION_TYPE=wayland"));
    assert!(bareland_launcher.contains("\"tty3\""));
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
        fs::read_link(etc_dir.join("system/kmsconvt@tty2.service")).unwrap(),
        Path::new("/dev/null")
    );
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
    assert_eq!(second.entries[3].status, Status::Unchanged);

    // vt10-gamescope: skipped until both gamescope and steam binaries are installed.
    let vt10_setting = &[Setting {
        schema: SYSTEMD_SCHEMA,
        key: "vt10-gamescope",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Dedicate vt10 to Steam Deck Game Mode",
    }];
    let missing = apply(&mut sd, vt10_setting, Mode::DryRun);
    assert!(!missing.has_failures(), "{:?}", missing.entries);
    assert_eq!(
        missing.entries[0].status,
        Status::Skipped("gamescope not installed".into())
    );

    let gs_bin = dir.0.join("gamescope");
    let steam_bin = dir.0.join("steam");
    fs::write(&gs_bin, "#!/bin/sh\n").unwrap();
    fs::write(&steam_bin, "#!/bin/sh\n").unwrap();

    let mut sd_gs = Systemd::with_test_env(&etc_dir, &systemctl).with_gamescope_env(
        &gs_bin,
        &steam_bin,
        "mpa",
        "/home/mpa",
        1000,
    );
    let gs_dry = apply(&mut sd_gs, vt10_setting, Mode::DryRun);
    assert!(!gs_dry.has_failures(), "{:?}", gs_dry.entries);
    assert_eq!(gs_dry.entries[0].status, Status::WouldChange);
    assert!(!sd_gs.gamescope_vt10_unit_path().exists());

    let gs_first = apply(&mut sd_gs, vt10_setting, Mode::Apply);
    assert!(!gs_first.has_failures(), "{:?}", gs_first.entries);
    assert_eq!(gs_first.entries[0].status, Status::Changed);
    assert!(sd_gs.gamescope_vt10_unit_path().is_file());
    assert!(sd_gs.gamescope_vt10_bin().is_file());
    assert!(sd_gs.steamos_session_select_bin().is_file());
    assert_eq!(
        fs::read_link(etc_dir.join("system/kmsconvt@tty10.service")).unwrap(),
        Path::new("/dev/null")
    );
    let unit_text = fs::read_to_string(sd_gs.gamescope_vt10_unit_path()).unwrap();
    assert!(unit_text.contains("TTYPath=/dev/tty10"));
    assert!(unit_text.contains("XDG_SESSION_TYPE=tty"));
    assert!(!unit_text.contains("XDG_SESSION_TYPE=wayland"));
    assert!(unit_text.contains("XKB_DEFAULT_LAYOUT=fi"));
    let launcher_text = fs::read_to_string(sd_gs.gamescope_vt10_bin()).unwrap();
    assert!(launcher_text.contains("export XDG_SESSION_TYPE=wayland"));
    assert!(launcher_text.contains("--backend drm"));
    assert!(launcher_text.contains("-gamepadui -steamos3 -steampal -steamdeck"));
    let select_text = fs::read_to_string(sd_gs.steamos_session_select_bin()).unwrap();
    assert!(select_text.contains("-shutdown"));

    let gs_second = apply(&mut sd_gs, vt10_setting, Mode::Apply);
    assert!(!gs_second.has_failures(), "{:?}", gs_second.entries);
    assert_eq!(gs_second.entries[0].status, Status::Unchanged);
}

#[test]
fn irqbalance_ban_ioapic_level_applies_idempotently_and_skips_when_absent() {
    let dir = TempDir::new("irqbalance");
    let etc_dir = dir.0.join("etc-systemd");
    let state_dir = dir.0.join("state");
    let restarts = dir.0.join("restarts.log");
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(
        state_dir.join("irqbalance.ExecStart"),
        "{ path=/usr/sbin/irqbalance ; argv[]=/usr/sbin/irqbalance $IRQBALANCE_ARGS }\n",
    )
    .unwrap();

    let write_sc = |has_irqbalance: bool| -> PathBuf {
        let sc = dir.0.join(if has_irqbalance {
            "systemctl-with-irqb"
        } else {
            "systemctl-no-irqb"
        });
        let script = format!(
            r#"#!/bin/sh
set -eu
ETC="{etc}"
STATE="{state}"
RESTARTS="{restarts}"
HAS_IRQB="{has_irqb}"
case "$1" in
  --version)
    echo "systemd 259"
    ;;
  list-unit-files)
    if [ "$HAS_IRQB" = "1" ] && [ "${{3:-}}" = "irqbalance.service" ]; then
      echo "irqbalance.service enabled enabled"
      exit 0
    fi
    exit 1
    ;;
  daemon-reload)
    conf="$ETC/system/irqbalance.service.d/99-lnxmaster.conf"
    if [ -f "$conf" ]; then
      exec_val=$(grep -E '^ExecStart=.+' "$conf" | tail -n 1 | cut -d= -f2-)
      printf '{{ path=/usr/sbin/irqbalance ; argv[]=%s }}\n' "$exec_val" > "$STATE/irqbalance.ExecStart"
    else
      printf '{{ path=/usr/sbin/irqbalance ; argv[]=/usr/sbin/irqbalance $IRQBALANCE_ARGS }}\n' > "$STATE/irqbalance.ExecStart"
    fi
    ;;
  try-restart)
    echo "$*" >> "$RESTARTS"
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
    if [ "$unit" = "irqbalance.service" ] && [ "$prop" = "ExecStart" ]; then
      cat "$STATE/irqbalance.ExecStart"
    else
      echo "unexpected show: $unit $prop" >&2
      exit 1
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
            restarts = restarts.display(),
            has_irqb = if has_irqbalance { "1" } else { "0" },
        );
        fs::write(&sc, script).unwrap();
        fs::set_permissions(&sc, fs::Permissions::from_mode(0o755)).unwrap();
        sc
    };

    let setting = &[Setting {
        schema: SYSTEMD_SCHEMA,
        key: "irqbalance-ban-ioapic-level",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Ban irqbalance from migrating IO-APIC level IRQs",
    }];

    // Skipped when irqbalance.service is not installed.
    let sc_absent = write_sc(false);
    let mut sd_absent = Systemd::with_test_env(&etc_dir, &sc_absent);
    let skipped = apply(&mut sd_absent, setting, Mode::Apply);
    assert!(!skipped.has_failures(), "{:?}", skipped.entries);
    assert_eq!(
        skipped.entries[0].status,
        Status::Skipped("irqbalance.service not installed".into())
    );
    assert!(!sd_absent.irqbalance_dropin().exists());

    // Dry-run reports WouldChange without writing drop-in or restarting.
    let sc_present = write_sc(true);
    let mut sd = Systemd::with_test_env(&etc_dir, &sc_present);
    let dry = apply(&mut sd, setting, Mode::DryRun);
    assert!(!dry.has_failures(), "{:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(!sd.irqbalance_dropin().exists());
    assert!(!restarts.exists());

    // First apply writes drop-in, reloads, and calls try-restart.
    let first = apply(&mut sd, setting, Mode::Apply);
    assert!(!first.has_failures(), "{:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    let conf = fs::read_to_string(sd.irqbalance_dropin()).unwrap();
    assert!(conf.starts_with("# Managed by lnxmaster\n[Service]\nExecStart=\n"));
    assert!(conf.contains("--banmod=intel-lpss"));
    assert!(conf.contains("--banmod=i2c_designware"));
    assert!(conf.contains("--banmod=i801_smbus"));
    assert!(conf.contains("--banmod=acpi"));
    assert!(conf.contains("--banmod=INTC"));
    assert!(conf.contains("--banmod=INT34"));
    assert_eq!(
        fs::read_to_string(&restarts).unwrap(),
        "try-restart irqbalance.service\n"
    );

    // Second apply is a no-op (Unchanged) and does not restart again.
    let second = apply(&mut sd, setting, Mode::Apply);
    assert!(!second.has_failures(), "{:?}", second.entries);
    assert_eq!(second.entries[0].status, Status::Unchanged);
    assert_eq!(
        fs::read_to_string(&restarts).unwrap(),
        "try-restart irqbalance.service\n"
    );

    // Setting back to false removes the drop-in and triggers try-restart.
    let disable = &[Setting {
        schema: SYSTEMD_SCHEMA,
        key: "irqbalance-ban-ioapic-level",
        value: Value::Bool(false),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Remove irqbalance IO-APIC level ban",
    }];
    let disabled = apply(&mut sd, disable, Mode::Apply);
    assert!(!disabled.has_failures(), "{:?}", disabled.entries);
    assert_eq!(disabled.entries[0].status, Status::Changed);
    assert!(!sd.irqbalance_dropin().exists());
    assert_eq!(
        fs::read_to_string(&restarts).unwrap(),
        "try-restart irqbalance.service\ntry-restart irqbalance.service\n"
    );
}

#[test]
fn modemsquasher_install_dry_run_repair_and_repeat() {
    let dir = TempDir::new("modemsquasher");
    let etc = dir.0.join("etc");
    let systemctl = dir.0.join("systemctl");
    let log = dir.0.join("writes");
    fs::write(
        &systemctl,
        format!(
            r#"#!/bin/sh
set -eu
case "$1" in
    --version) echo systemd ;;
    list-unit-files) echo 'ModemManager.service enabled enabled' ;;
    is-enabled) test -f '{log}' && echo enabled ;;
    show) test -f '{log}' && echo active ;;
    daemon-reload|enable|restart) echo "$*" >> '{log}' ;;
    *) exit 2 ;;
esac
"#,
            log = log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();
    let mut sd = Systemd::with_test_env(&etc, systemctl);
    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.key == "modemsquasher")
        .unwrap();
    let settings = std::slice::from_ref(setting);
    let apply_once = |sd: &mut Systemd, mode| apply(sd, settings, mode);
    let before = apply_once(&mut sd, Mode::DryRun);
    assert!(matches!(before.entries[0].status, Status::Skipped(_)));
    let folder = etc.join("local-bin");
    fs::create_dir_all(&folder).unwrap();
    let src = folder.join("modemsquasher");
    fs::write(&src, b"version1").unwrap();
    let target = etc.join("usr-local-bin/modemsquasher");
    let unit = etc.join("system/modemsquasher.service");
    apply_once(&mut sd, Mode::DryRun);
    assert!(!log.exists() && !target.exists() && !unit.exists());
    apply_once(&mut sd, Mode::Apply);
    assert_eq!(fs::read(&target).unwrap(), b"version1");
    let unit_text = fs::read_to_string(&unit).unwrap();
    assert!(unit_text.contains("ExecStart=/usr/local/bin/modemsquasher daemon"));
    assert!(unit_text.contains("Environment=MODEMSQUASHER_MAIL_TO=testuser"));
    let first = fs::read_to_string(&log).unwrap();
    assert_eq!(
        first,
        "daemon-reload\nenable modemsquasher.service\nrestart modemsquasher.service\n"
    );
    apply_once(&mut sd, Mode::Apply);
    assert_eq!(fs::read_to_string(&log).unwrap(), first);
    fs::write(src, b"version2").unwrap();
    apply_once(&mut sd, Mode::Apply);
    assert_eq!(fs::read(target).unwrap(), b"version2");
    assert_eq!(fs::read_to_string(log).unwrap(), first.repeat(2));
}

#[test]
fn bestlinkd_shaper_dry_run_apply_and_repeat() {
    let dir = TempDir::new("bestlinkd-shaper");
    let etc = dir.0.join("etc/systemd");
    let systemctl = dir.0.join("systemctl");
    let log = dir.0.join("writes");
    fs::write(
        &systemctl,
        format!(
            r#"#!/bin/sh
set -eu
case "$1" in
    --version) echo systemd ;;
    --user) shift; echo "user $*" >> '{log}' ;;
    *) exit 2 ;;
esac
"#,
            log = log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let mut sd = Systemd::with_test_env(&etc, systemctl);
    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.key == "bestlinkd-shaper")
        .unwrap();
    let settings = std::slice::from_ref(setting);

    // Skipped when bestlinkd is not installed.
    let before = apply(&mut sd, settings, Mode::DryRun);
    assert!(matches!(before.entries[0].status, Status::Skipped(_)));

    // Install fake bestlinkd binary in isolated local-bin.
    let folder = etc.join("local-bin");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("bestlinkd"), b"fake-bestlinkd").unwrap();

    let modules_conf = dir.0.join("etc/modules-load.d/99-lnxmaster-cake.conf");
    let dry = apply(&mut sd, settings, Mode::DryRun);
    assert!(matches!(dry.entries[0].status, Status::WouldChange));
    assert!(!modules_conf.exists());

    // Apply writes modules-load.d conf, sets capability marker, and restarts user unit.
    let applied = apply(&mut sd, settings, Mode::Apply);
    assert!(matches!(applied.entries[0].status, Status::Changed));
    let conf_text = fs::read_to_string(&modules_conf).unwrap();
    assert!(conf_text.contains("sch_cake"));
    assert!(conf_text.contains("ifb"));
    assert!(conf_text.contains("act_mirred"));
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "user try-restart bestlinkd.service\n"
    );

    // Repeat is idempotent (Unchanged, no extra restart).
    let repeat = apply(&mut sd, settings, Mode::Apply);
    assert!(matches!(repeat.entries[0].status, Status::Unchanged));
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "user try-restart bestlinkd.service\n"
    );
}

#[test]
fn zram_zstd_skips_writes_and_reverts() {
    let dir = TempDir::new("zram-zstd");
    let etc = dir.0.join("etc/systemd");
    let systemctl = dir.0.join("systemctl");
    let log = dir.0.join("writes");
    fs::write(
        &systemctl,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
    )
    .unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.key == "zram-zstd")
        .unwrap();
    let settings = std::slice::from_ref(setting);

    // Skipped when zram-generator is not installed.
    let mut sd = Systemd::with_test_env(&etc, &systemctl);
    let skipped = apply(&mut sd, settings, Mode::DryRun);
    assert!(matches!(skipped.entries[0].status, Status::Skipped(_)));

    // Enable with fake zram-generator binary.
    let zram_gen = dir.0.join("zram-generator");
    fs::write(&zram_gen, b"fake").unwrap();
    let mut sd = Systemd::with_test_env(&etc, &systemctl).with_zram_generator(zram_gen);
    let conf = sd.zram_generator_conf();

    let dry = apply(&mut sd, settings, Mode::DryRun);
    assert!(matches!(dry.entries[0].status, Status::WouldChange));
    assert!(!conf.exists());

    let applied = apply(&mut sd, settings, Mode::Apply);
    assert!(matches!(applied.entries[0].status, Status::Changed));
    assert_eq!(
        fs::read_to_string(&conf).unwrap(),
        "# Managed by lnxmaster\n[zram0]\nzram-size = ram\ncompression-algorithm = zstd\nswap-priority = 100\n"
    );

    let repeat = apply(&mut sd, settings, Mode::Apply);
    assert!(matches!(repeat.entries[0].status, Status::Unchanged));

    let mut disable = setting.clone();
    disable.value = Value::Bool(false);
    let reverted = apply(&mut sd, std::slice::from_ref(&disable), Mode::Apply);
    assert!(matches!(reverted.entries[0].status, Status::Changed));
    assert!(!conf.exists());
}

#[test]
fn nvme_emergency_swap_skips_writes_reloads_and_reverts() {
    let dir = TempDir::new("nvme-emergency-swap");
    let etc = dir.0.join("etc/systemd");
    let swap_dir = dir.0.join("var-swap");
    let state_dir = dir.0.join("state");
    let log = dir.0.join("writes");
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(state_dir.join("enabled"), "disabled\n").unwrap();
    fs::write(state_dir.join("active"), "inactive\n").unwrap();

    let systemctl = dir.0.join("systemctl");
    fs::write(
        &systemctl,
        format!(
            r#"#!/bin/sh
set -eu
STATE="{state}"
LOG="{log}"
case "$1" in
  --version)
    echo "systemd 259"
    ;;
  is-enabled)
    cat "$STATE/enabled"
    [ "$(cat "$STATE/enabled")" = "enabled" ]
    ;;
  show)
    cat "$STATE/active"
    ;;
  daemon-reload)
    echo "daemon-reload" >> "$LOG"
    ;;
  enable)
    echo "$*" >> "$LOG"
    echo "enabled" > "$STATE/enabled"
    echo "active" > "$STATE/active"
    ;;
  disable)
    echo "$*" >> "$LOG"
    echo "disabled" > "$STATE/enabled"
    echo "inactive" > "$STATE/active"
    ;;
  *)
    echo "unexpected systemctl args: $*" >&2
    exit 1
    ;;
esac
"#,
            state = state_dir.display(),
            log = log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.key == "nvme-emergency-swap")
        .unwrap();
    let settings = std::slice::from_ref(setting);

    // Skipped when mkswap is not installed.
    let mut sd_no_mkswap = Systemd::with_test_env(&etc, &systemctl);
    let skipped_mkswap = apply(&mut sd_no_mkswap, settings, Mode::DryRun);
    assert_eq!(
        skipped_mkswap.entries[0].status,
        Status::Skipped("mkswap not installed".into())
    );

    // Fake mkswap binary.
    let mkswap = dir.0.join("mkswap");
    fs::write(&mkswap, "#!/bin/sh\necho 'mkswap fake'\n").unwrap();
    fs::set_permissions(&mkswap, fs::Permissions::from_mode(0o755)).unwrap();

    // Skipped when free space is below min_free_bytes guard.
    let mut sd_low_space = Systemd::with_test_env(&etc, &systemctl).with_emergency_swap_env(
        &swap_dir,
        &mkswap,
        4096,
        u64::MAX,
    );
    let skipped_space = apply(&mut sd_low_space, settings, Mode::DryRun);
    assert!(matches!(
        skipped_space.entries[0].status,
        Status::Skipped(_)
    ));

    // DryRun reports WouldChange without creating swapfile or unit file.
    let mut sd = Systemd::with_test_env(&etc, &systemctl)
        .with_emergency_swap_env(&swap_dir, &mkswap, 4096, 0);
    let unit_path = sd.emergency_swap_unit_path();
    let swapfile_path = sd.emergency_swap_file_path();

    let dry = apply(&mut sd, settings, Mode::DryRun);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(!unit_path.exists());
    assert!(!swapfile_path.exists());

    // Apply creates swapfile (0600, 4096 bytes) and unit (Priority=10), reloads, enables now.
    let applied = apply(&mut sd, settings, Mode::Apply);
    assert!(!applied.has_failures(), "{:?}", applied.entries);
    assert_eq!(applied.entries[0].status, Status::Changed);

    let meta = fs::metadata(&swapfile_path).unwrap();
    assert_eq!(meta.len(), 4096);
    assert_eq!(meta.permissions().mode() & 0o7777, 0o600);

    let unit_text = fs::read_to_string(&unit_path).unwrap();
    assert!(unit_text.contains("Priority=10"));
    assert!(unit_text.contains(&format!("What={}", swapfile_path.display())));
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "daemon-reload\nenable --now var-swap-swapfile.swap\n"
    );

    // Repeat is idempotent.
    let repeat = apply(&mut sd, settings, Mode::Apply);
    assert_eq!(repeat.entries[0].status, Status::Unchanged);
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "daemon-reload\nenable --now var-swap-swapfile.swap\n"
    );

    // Revert disables unit and removes both unit and swapfile.
    let mut disable = setting.clone();
    disable.value = Value::Bool(false);
    let reverted = apply(&mut sd, std::slice::from_ref(&disable), Mode::Apply);
    assert_eq!(reverted.entries[0].status, Status::Changed);
    assert!(!unit_path.exists());
    assert!(!swapfile_path.exists());
}

#[test]
fn desktop_input_priority_writes_reloads_and_reverts() {
    let dir = TempDir::new("desktop-input-priority");
    let etc = dir.0.join("etc/systemd");
    let systemctl = dir.0.join("systemctl");
    let log = dir.0.join("writes");
    fs::write(
        &systemctl,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
    )
    .unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let mut sd = Systemd::with_test_env(&etc, &systemctl);
    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.key == "desktop-input-priority")
        .unwrap();
    let settings = std::slice::from_ref(setting);

    let shell_dropin = sd.desktop_input_priority_dropin("org.gnome.Shell@.service.d");
    let lnxmac_dropin = sd.desktop_input_priority_dropin("lnxmac.service.d");
    let nippled_dropin = sd.desktop_input_priority_dropin("nippled.service.d");

    let dry = apply(&mut sd, settings, Mode::DryRun);
    assert!(matches!(dry.entries[0].status, Status::WouldChange));
    assert!(!shell_dropin.exists());

    let applied = apply(&mut sd, settings, Mode::Apply);
    assert!(matches!(applied.entries[0].status, Status::Changed));

    let shell_text = fs::read_to_string(&shell_dropin).unwrap();
    assert!(shell_text.contains("CPUWeight=500"));
    assert!(shell_text.contains("IOWeight=500"));
    assert!(shell_text.contains("MemoryMin=1G"));
    assert!(shell_text.contains("MemoryLow=2G"));
    assert!(!shell_text.contains("Nice="));

    for path in [&lnxmac_dropin, &nippled_dropin] {
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("Slice=session.slice"));
        assert!(text.contains("CPUWeight=500"));
        assert!(text.contains("IOWeight=500"));
        assert!(text.contains("MemoryMin=16M"));
        assert!(text.contains("MemoryLow=32M"));
        assert!(!text.contains("Nice="));
    }

    let repeat = apply(&mut sd, settings, Mode::Apply);
    assert!(matches!(repeat.entries[0].status, Status::Unchanged));

    let mut disable = setting.clone();
    disable.value = Value::Bool(false);
    let reverted = apply(&mut sd, std::slice::from_ref(&disable), Mode::Apply);
    assert!(matches!(reverted.entries[0].status, Status::Changed));
    assert!(!shell_dropin.exists());
    assert!(!lnxmac_dropin.exists());
    assert!(!nippled_dropin.exists());
}

#[test]
fn desktop_input_priority_fixes_uresourced_and_removes_stale_controls() {
    let dir = TempDir::new("desktop-input-priority-uresourced");
    let etc = dir.0.join("etc/systemd");
    let uresourced_conf = dir.0.join("etc/uresourced.conf");
    let systemctl = dir.0.join("systemctl");
    let log = dir.0.join("writes");
    fs::create_dir_all(uresourced_conf.parent().unwrap()).unwrap();
    fs::write(
        &uresourced_conf,
        "\
[Global]
MaxMemoryMin=10%
#MaxMemoryLow=0

[ActiveUser]
MemoryMin=250M
#MemoryLow=0M
IOWeight=500
CPUWeight=500

[SessionSlice]
#MemoryMin=250M
#MemoryLow=0M

[AppBoost]
ActiveCPUWeight=300
",
    )
    .unwrap();
    fs::write(
        &systemctl,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
    )
    .unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let mut sd = Systemd::with_test_env(&etc, &systemctl).with_uresourced_conf(&uresourced_conf);
    let stale_min = sd.stale_user_slice_control_file("50-MemoryMin.conf");
    let stale_low = sd.stale_user_slice_control_file("50-MemoryLow.conf");
    fs::create_dir_all(stale_min.parent().unwrap()).unwrap();
    fs::write(&stale_min, "[Slice]\nMemoryMin=0\n").unwrap();
    fs::write(&stale_low, "[Slice]\nMemoryLow=0\n").unwrap();

    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.key == "desktop-input-priority")
        .unwrap();
    let settings = std::slice::from_ref(setting);

    let dry = apply(&mut sd, settings, Mode::DryRun);
    assert!(matches!(dry.entries[0].status, Status::WouldChange));
    assert!(stale_min.exists());
    assert!(stale_low.exists());
    assert!(!lnxmaster::prefs::systemd::uresourced_conf_ok(
        &fs::read_to_string(&uresourced_conf).unwrap()
    ));

    let applied = apply(&mut sd, settings, Mode::Apply);
    assert!(matches!(applied.entries[0].status, Status::Changed));
    assert!(!stale_min.exists());
    assert!(!stale_low.exists());

    let updated_conf = fs::read_to_string(&uresourced_conf).unwrap();
    assert!(lnxmaster::prefs::systemd::uresourced_conf_ok(&updated_conf));
    assert!(updated_conf.contains("[AppBoost]\nActiveCPUWeight=300"));

    let calls = fs::read_to_string(&log).unwrap();
    assert!(calls.contains("restart uresourced.service"));
    assert!(calls.contains("--user daemon-reload"));

    let repeat = apply(&mut sd, settings, Mode::Apply);
    assert!(matches!(repeat.entries[0].status, Status::Unchanged));

    // If only a stale user.slice.d file reappears while uresourced.conf is already valid,
    // applying must delete it and still restart uresourced.service.
    fs::write(&log, "").unwrap();
    fs::write(&stale_min, "[Slice]\nMemoryMin=0\n").unwrap();
    let cleaned = apply(&mut sd, settings, Mode::Apply);
    assert!(matches!(cleaned.entries[0].status, Status::Changed));
    assert!(!stale_min.exists());
    assert!(
        fs::read_to_string(&log)
            .unwrap()
            .contains("restart uresourced.service")
    );
}

#[test]
fn fprintd_no_timeout_applies_idempotently_and_skips_when_absent() {
    let dir = TempDir::new("fprintd-no-timeout");
    let etc_dir = dir.0.join("etc-systemd");
    let state_dir = dir.0.join("state");
    let restarts = dir.0.join("restarts.log");
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(
        state_dir.join("fprintd.ExecStart"),
        "{ path=/usr/libexec/fprintd ; argv[]=/usr/libexec/fprintd }\n",
    )
    .unwrap();

    let write_sc = |has_fprintd: bool| -> PathBuf {
        let sc = dir.0.join(if has_fprintd {
            "systemctl-present"
        } else {
            "systemctl-absent"
        });
        let script = format!(
            r#"#!/bin/sh
set -eu
case "$1" in
  --version)
    echo "systemd 259"
    ;;
  list-unit-files)
    if [ "{has_fp}" = "1" ]; then
      echo "fprintd.service static -"
    fi
    ;;
  daemon-reload)
    if grep -q -- "--no-timeout" "{etc}/system/fprintd.service.d/99-lnxmaster.conf" 2>/dev/null; then
      printf '%s\n' '{{ path=/usr/libexec/fprintd ; argv[]=/usr/libexec/fprintd --no-timeout }}' > "{state}/fprintd.ExecStart"
    else
      printf '%s\n' '{{ path=/usr/libexec/fprintd ; argv[]=/usr/libexec/fprintd }}' > "{state}/fprintd.ExecStart"
    fi
    ;;
  restart|try-restart)
    printf '%s %s\n' "$1" "$2" >> "{restarts}"
    ;;
  show)
    unit=""
    prop=""
    for arg in "$@"; do
      case "$arg" in
        show) ;;
        --property=*) prop="${{arg#--property=}}" ;;
        --value) ;;
        *) unit="$arg" ;;
      esac
    done
    if [ "$unit" = "fprintd.service" ] && [ "$prop" = "ExecStart" ]; then
      cat "$STATE/fprintd.ExecStart"
    else
      echo "unexpected show: $unit $prop" >&2
      exit 1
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
            restarts = restarts.display(),
            has_fp = if has_fprintd { "1" } else { "0" },
        );
        let script = script.replace("$STATE", &state_dir.display().to_string());
        fs::write(&sc, script).unwrap();
        fs::set_permissions(&sc, fs::Permissions::from_mode(0o755)).unwrap();
        sc
    };

    let setting = &[Setting {
        schema: SYSTEMD_SCHEMA,
        key: "fprintd-no-timeout",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Keep fprintd running without idle timeout",
    }];

    // Skipped when fprintd.service is not installed.
    let sc_absent = write_sc(false);
    let mut sd_absent = Systemd::with_test_env(&etc_dir, &sc_absent);
    let skipped = apply(&mut sd_absent, setting, Mode::Apply);
    assert!(!skipped.has_failures(), "{:?}", skipped.entries);
    assert_eq!(
        skipped.entries[0].status,
        Status::Skipped("fprintd.service not installed".into())
    );
    assert!(!sd_absent.fprintd_dropin().exists());

    // Dry-run reports WouldChange without writing drop-in or restarting.
    let sc_present = write_sc(true);
    let mut sd = Systemd::with_test_env(&etc_dir, &sc_present);
    let dry = apply(&mut sd, setting, Mode::DryRun);
    assert!(!dry.has_failures(), "{:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(!sd.fprintd_dropin().exists());
    assert!(!restarts.exists());

    // First apply writes drop-in, reloads, and calls restart.
    let first = apply(&mut sd, setting, Mode::Apply);
    assert!(!first.has_failures(), "{:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert_eq!(
        fs::read_to_string(sd.fprintd_dropin()).unwrap(),
        "# Managed by lnxmaster\n[Service]\nExecStart=\nExecStart=/usr/libexec/fprintd --no-timeout\n"
    );
    assert_eq!(
        fs::read_to_string(&restarts).unwrap(),
        "restart fprintd.service\n"
    );

    // Second apply is a no-op.
    let second = apply(&mut sd, setting, Mode::Apply);
    assert!(!second.has_failures(), "{:?}", second.entries);
    assert_eq!(second.entries[0].status, Status::Unchanged);
    assert_eq!(
        fs::read_to_string(&restarts).unwrap(),
        "restart fprintd.service\n"
    );

    // Disable removes drop-in and calls try-restart.
    let mut disable = setting[0].clone();
    disable.value = Value::Bool(false);
    let disabled = apply(&mut sd, std::slice::from_ref(&disable), Mode::Apply);
    assert!(!disabled.has_failures(), "{:?}", disabled.entries);
    assert_eq!(disabled.entries[0].status, Status::Changed);
    assert!(!sd.fprintd_dropin().exists());
    assert_eq!(
        fs::read_to_string(&restarts).unwrap(),
        "restart fprintd.service\ntry-restart fprintd.service\n"
    );
}

#[test]
fn thp_defrag_defer_skips_applies_and_reverts() {
    let dir = TempDir::new("thp-defrag-defer");
    let etc = dir.0.join("etc/systemd");
    let systemctl = dir.0.join("systemctl");
    fs::write(&systemctl, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.key == "thp-defrag-defer")
        .unwrap();
    let settings = std::slice::from_ref(setting);

    let mut sd_absent = Systemd::with_test_env(&etc, &systemctl);
    let skipped = apply(&mut sd_absent, settings, Mode::Apply);
    assert_eq!(
        skipped.entries[0].status,
        Status::Skipped("transparent_hugepage/defrag not available".into())
    );

    let sysfs = dir.0.join("sys/kernel/mm/transparent_hugepage/defrag");
    let tmpfiles = dir.0.join("etc/tmpfiles.d");
    fs::create_dir_all(sysfs.parent().unwrap()).unwrap();
    fs::write(&sysfs, "always defer defer+madvise [madvise] never\n").unwrap();

    let mut sd = Systemd::with_test_env(&etc, &systemctl).with_thp_defrag_env(&sysfs, &tmpfiles);
    let dry = apply(&mut sd, settings, Mode::DryRun);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(!sd.thp_defrag_tmpfiles_path().exists());

    let applied = apply(&mut sd, settings, Mode::Apply);
    assert_eq!(applied.entries[0].status, Status::Changed);
    assert_eq!(fs::read_to_string(&sysfs).unwrap(), "defer\n");
    assert_eq!(
        fs::read_to_string(sd.thp_defrag_tmpfiles_path()).unwrap(),
        "# Managed by lnxmaster\nw /sys/kernel/mm/transparent_hugepage/defrag - - - - defer\n"
    );

    let repeat = apply(&mut sd, settings, Mode::Apply);
    assert_eq!(repeat.entries[0].status, Status::Unchanged);

    let mut disable = setting.clone();
    disable.value = Value::Bool(false);
    let reverted = apply(&mut sd, std::slice::from_ref(&disable), Mode::Apply);
    assert_eq!(reverted.entries[0].status, Status::Changed);
    assert!(!sd.thp_defrag_tmpfiles_path().exists());
    assert_eq!(fs::read_to_string(&sysfs).unwrap(), "madvise\n");
}

#[test]
fn disable_localsearch_skips_applies_and_reverts() {
    let dir = TempDir::new("disable-localsearch");
    let etc = dir.0.join("etc/systemd");
    let home = dir.0.join("home");
    let user_systemd = home.join(".config/systemd/user");
    let state_dir = dir.0.join("unit-state");
    let calls_log = dir.0.join("calls.log");
    fs::create_dir_all(&etc).unwrap();
    fs::create_dir_all(&state_dir).unwrap();

    let write_sc = |installed: bool| -> PathBuf {
        let sc = dir.0.join(if installed {
            "systemctl-present"
        } else {
            "systemctl-absent"
        });
        let script = format!(
            r#"#!/bin/sh
set -eu
STATE="{state}"
USER_DIR="{user_dir}"
CALLS="{calls}"
INSTALLED="{installed}"

if [ "${{1:-}}" = "--version" ]; then
  echo "systemd 259"
  exit 0
fi

if [ "${{1:-}}" != "--user" ]; then
  exit 1
fi
shift

cmd="${{1:-}}"
shift || true
case "$cmd" in
  list-unit-files)
    unit="${{2:-}}"
    if [ "$INSTALLED" = "1" ]; then
      case "$unit" in
        localsearch-3.service|localsearch-control-3.service|localsearch-writeback-3.service)
          if [ -L "$USER_DIR/$unit" ]; then
            printf '%s masked -\n' "$unit"
          else
            printf '%s static -\n' "$unit"
          fi
          ;;
      esac
    fi
    exit 0
    ;;
  is-enabled)
    unit="$1"
    if [ -L "$USER_DIR/$unit" ]; then
      echo "masked"
      exit 0
    fi
    echo "static"
    exit 0
    ;;
  is-active)
    unit="$1"
    if [ -f "$STATE/$unit.active" ]; then
      cat "$STATE/$unit.active"
      exit 0
    fi
    echo "inactive"
    exit 3
    ;;
  mask)
    now=0
    if [ "${{1:-}}" = "--now" ]; then
      now=1
      shift
    fi
    unit="$1"
    mkdir -p "$USER_DIR"
    ln -sfn /dev/null "$USER_DIR/$unit"
    if [ "$now" = "1" ]; then
      printf 'inactive\n' > "$STATE/$unit.active"
      printf 'mask --now %s\n' "$unit" >> "$CALLS"
    else
      printf 'mask %s\n' "$unit" >> "$CALLS"
    fi
    exit 0
    ;;
  unmask)
    unit="$1"
    rm -f "$USER_DIR/$unit"
    printf 'unmask %s\n' "$unit" >> "$CALLS"
    exit 0
    ;;
  *)
    exit 1
    ;;
esac
"#,
            state = state_dir.display(),
            user_dir = user_systemd.display(),
            calls = calls_log.display(),
            installed = if installed { "1" } else { "0" },
        );
        fs::write(&sc, script).unwrap();
        fs::set_permissions(&sc, fs::Permissions::from_mode(0o755)).unwrap();
        sc
    };

    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.schema == SYSTEMD_SCHEMA && s.key == "disable-localsearch")
        .unwrap();
    let settings = std::slice::from_ref(setting);

    // Skipped when no LocalSearch units are installed and no cache directory exists.
    let sc_absent = write_sc(false);
    let mut sd_absent = Systemd::with_test_env(&etc, &sc_absent).with_home_dir(&home);
    let skipped = apply(&mut sd_absent, settings, Mode::Apply);
    assert!(!skipped.has_failures(), "{:?}", skipped.entries);
    assert_eq!(
        skipped.entries[0].status,
        Status::Skipped("LocalSearch/Tracker3 user services not installed".into())
    );

    // Seed cache directory and active/inactive units.
    let cache_dir = home.join(".cache/tracker3");
    fs::create_dir_all(&cache_dir).unwrap();
    fs::write(cache_dir.join("meta.db"), b"fake").unwrap();
    fs::write(state_dir.join("localsearch-3.service.active"), "active\n").unwrap();
    fs::write(
        state_dir.join("localsearch-control-3.service.active"),
        "inactive\n",
    )
    .unwrap();
    fs::write(
        state_dir.join("localsearch-writeback-3.service.active"),
        "inactive\n",
    )
    .unwrap();

    let sc_present = write_sc(true);
    let mut sd = Systemd::with_test_env(&etc, &sc_present).with_home_dir(&home);

    // Dry-run reports WouldChange without masking units or removing ~/.cache/tracker3.
    let dry = apply(&mut sd, settings, Mode::DryRun);
    assert!(!dry.has_failures(), "{:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(cache_dir.exists());
    assert!(!calls_log.exists());

    // First apply masks and stops all three units and removes ~/.cache/tracker3.
    let first = apply(&mut sd, settings, Mode::Apply);
    assert!(!first.has_failures(), "{:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert!(!cache_dir.exists());
    assert_eq!(
        fs::read_to_string(&calls_log).unwrap(),
        "mask --now localsearch-3.service\nmask --now localsearch-control-3.service\nmask --now localsearch-writeback-3.service\n"
    );
    for unit in [
        "localsearch-3.service",
        "localsearch-control-3.service",
        "localsearch-writeback-3.service",
    ] {
        assert_eq!(
            fs::read_link(user_systemd.join(unit)).unwrap(),
            PathBuf::from("/dev/null")
        );
    }

    // Second apply is a no-op with no additional systemctl write calls.
    let second = apply(&mut sd, settings, Mode::Apply);
    assert!(!second.has_failures(), "{:?}", second.entries);
    assert_eq!(second.entries[0].status, Status::Unchanged);
    assert_eq!(
        fs::read_to_string(&calls_log).unwrap(),
        "mask --now localsearch-3.service\nmask --now localsearch-control-3.service\nmask --now localsearch-writeback-3.service\n"
    );

    // Setting false unmasks all three units.
    let mut revert = setting.clone();
    revert.value = Value::Bool(false);
    let reverted = apply(&mut sd, std::slice::from_ref(&revert), Mode::Apply);
    assert!(!reverted.has_failures(), "{:?}", reverted.entries);
    assert_eq!(reverted.entries[0].status, Status::Changed);
    assert_eq!(
        fs::read_to_string(&calls_log).unwrap(),
        "mask --now localsearch-3.service\nmask --now localsearch-control-3.service\nmask --now localsearch-writeback-3.service\nunmask localsearch-3.service\nunmask localsearch-control-3.service\nunmask localsearch-writeback-3.service\n"
    );
}

#[test]
fn efi_pstore_enable_skips_applies_and_reverts() {
    let dir = TempDir::new("efi-pstore");
    let etc = dir.0.join("etc/systemd");
    let systemctl = dir.0.join("systemctl");
    fs::write(&systemctl, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.schema == SYSTEMD_SCHEMA && s.key == "efi-pstore-enable")
        .unwrap();
    let settings = std::slice::from_ref(setting);

    // Skipped when efi_pstore param, cmdline, or grubby is absent.
    let mut sd_absent = Systemd::with_test_env(&etc, &systemctl);
    let skipped = apply(&mut sd_absent, settings, Mode::Apply);
    assert!(!skipped.has_failures(), "{:?}", skipped.entries);
    assert_eq!(
        skipped.entries[0].status,
        Status::Skipped("efi_pstore kernel parameter not available".into())
    );

    let pstore_param = dir
        .0
        .join("sys/module/efi_pstore/parameters/pstore_disable");
    fs::create_dir_all(pstore_param.parent().unwrap()).unwrap();
    fs::write(&pstore_param, "Y\n").unwrap();

    let cmdline = dir.0.join("etc/kernel/cmdline");
    fs::create_dir_all(cmdline.parent().unwrap()).unwrap();
    fs::write(&cmdline, "root=UUID=abc ro rhgb quiet\n").unwrap();

    let calls_log = dir.0.join("grubby-calls.log");
    let grubby = dir.0.join("grubby");
    let script = format!(
        r#"#!/bin/sh
set -eu
CMDLINE="{cmdline}"
CALLS="{calls}"
if [ "${{1:-}}" = "--help" ]; then
  echo "Usage: grubby"
  exit 0
fi
printf '%s\n' "$*" >> "$CALLS"
for arg in "$@"; do
  case "$arg" in
    --args=*)
      val="${{arg#--args=}}"
      cur=$(tr '\n' ' ' < "$CMDLINE")
      printf '%s %s\n' "$cur" "$val" > "$CMDLINE"
      ;;
    --remove-args=*)
      val="${{arg#--remove-args=}}"
      cur=$(tr ' ' '\n' < "$CMDLINE" | grep -vxF "$val" | tr '\n' ' ')
      printf '%s\n' "$cur" > "$CMDLINE"
      ;;
  esac
done
"#,
        cmdline = cmdline.display(),
        calls = calls_log.display(),
    );
    fs::write(&grubby, script).unwrap();
    fs::set_permissions(&grubby, fs::Permissions::from_mode(0o755)).unwrap();

    let mut sd = Systemd::with_test_env(&etc, &systemctl).with_efi_pstore_env(
        &pstore_param,
        &cmdline,
        &grubby,
    );

    let dry = apply(&mut sd, settings, Mode::DryRun);
    assert!(!dry.has_failures(), "{:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(!calls_log.exists());

    let applied = apply(&mut sd, settings, Mode::Apply);
    assert!(!applied.has_failures(), "{:?}", applied.entries);
    assert_eq!(applied.entries[0].status, Status::Changed);
    assert!(
        fs::read_to_string(&cmdline)
            .unwrap()
            .contains("efi_pstore.pstore_disable=0")
    );
    assert_eq!(
        fs::read_to_string(&calls_log).unwrap(),
        "--update-kernel=ALL --args=efi_pstore.pstore_disable=0\n"
    );

    let repeat = apply(&mut sd, settings, Mode::Apply);
    assert!(!repeat.has_failures(), "{:?}", repeat.entries);
    assert_eq!(repeat.entries[0].status, Status::Unchanged);

    let mut revert = setting.clone();
    revert.value = Value::Bool(false);
    let reverted = apply(&mut sd, std::slice::from_ref(&revert), Mode::Apply);
    assert!(!reverted.has_failures(), "{:?}", reverted.entries);
    assert_eq!(reverted.entries[0].status, Status::Changed);
    assert!(
        !fs::read_to_string(&cmdline)
            .unwrap()
            .contains("efi_pstore.pstore_disable=0")
    );
    assert_eq!(
        fs::read_to_string(&calls_log).unwrap(),
        "--update-kernel=ALL --args=efi_pstore.pstore_disable=0\n--update-kernel=ALL --remove-args=efi_pstore.pstore_disable=0\n"
    );
}

#[test]
fn gdm_no_suspend_skips_applies_and_reverts() {
    let dir = TempDir::new("gdm-no-suspend");
    let etc = dir.0.join("etc/systemd");
    let systemctl = dir.0.join("systemctl");
    fs::write(&systemctl, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();

    let setting = lnxmaster::settings::SETTINGS
        .iter()
        .find(|s| s.schema == SYSTEMD_SCHEMA && s.key == "gdm-no-suspend")
        .unwrap();
    let settings = std::slice::from_ref(setting);

    let mut sd_absent = Systemd::with_test_env(&etc, &systemctl);
    let skipped = apply(&mut sd_absent, settings, Mode::Apply);
    assert!(!skipped.has_failures(), "{:?}", skipped.entries);
    assert_eq!(
        skipped.entries[0].status,
        Status::Skipped("GDM dconf directory not found".into())
    );

    let dconf_db = dir.0.join("etc/dconf/db");
    fs::create_dir_all(dconf_db.join("gdm.d")).unwrap();
    let compiled_gdm = dconf_db.join("gdm");
    let calls_log = dir.0.join("dconf-calls.log");
    let dconf_bin = dir.0.join("dconf");
    let script = format!(
        r#"#!/bin/sh
set -eu
DB="{db}"
CALLS="{calls}"
case "${{1:-}}" in
  help)
    echo "Usage: dconf"
    exit 0
    ;;
  update)
    printf 'update\n' >> "$CALLS"
    touch "$DB"
    exit 0
    ;;
  *)
    exit 1
    ;;
esac
"#,
        db = compiled_gdm.display(),
        calls = calls_log.display(),
    );
    fs::write(&dconf_bin, script).unwrap();
    fs::set_permissions(&dconf_bin, fs::Permissions::from_mode(0o755)).unwrap();

    let mut sd = Systemd::with_test_env(&etc, &systemctl).with_dconf_env(&dconf_db, &dconf_bin);

    let dry = apply(&mut sd, settings, Mode::DryRun);
    assert!(!dry.has_failures(), "{:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(!sd.gdm_power_conf_path().exists());

    let applied = apply(&mut sd, settings, Mode::Apply);
    assert!(!applied.has_failures(), "{:?}", applied.entries);
    assert_eq!(applied.entries[0].status, Status::Changed);
    assert_eq!(
        fs::read_to_string(sd.gdm_power_conf_path()).unwrap(),
        "# Managed by lnxmaster\n[org/gnome/settings-daemon/plugins/power]\nsleep-inactive-ac-type='nothing'\nsleep-inactive-battery-type='nothing'\n"
    );
    assert!(compiled_gdm.exists());
    assert_eq!(fs::read_to_string(&calls_log).unwrap(), "update\n");

    let repeat = apply(&mut sd, settings, Mode::Apply);
    assert!(!repeat.has_failures(), "{:?}", repeat.entries);
    assert_eq!(repeat.entries[0].status, Status::Unchanged);
    assert_eq!(fs::read_to_string(&calls_log).unwrap(), "update\n");

    // Stale compiled database triggers update on next apply.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(sd.gdm_power_conf_path(), sd.gdm_power_conf_contents()).unwrap();
    let refreshed = apply(&mut sd, settings, Mode::Apply);
    assert!(!refreshed.has_failures(), "{:?}", refreshed.entries);
    assert_eq!(refreshed.entries[0].status, Status::Changed);
    assert_eq!(fs::read_to_string(&calls_log).unwrap(), "update\nupdate\n");

    let mut revert = setting.clone();
    revert.value = Value::Bool(false);
    let reverted = apply(&mut sd, std::slice::from_ref(&revert), Mode::Apply);
    assert!(!reverted.has_failures(), "{:?}", reverted.entries);
    assert_eq!(reverted.entries[0].status, Status::Changed);
    assert!(!sd.gdm_power_conf_path().exists());
    assert_eq!(
        fs::read_to_string(&calls_log).unwrap(),
        "update\nupdate\nupdate\n"
    );
}
