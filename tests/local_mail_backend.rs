//! Integration tests for the local Unix mail backend against isolated synthetic
//! `os-release`, `/etc/opensmtpd/smtpd.conf`, `/etc/aliases`, Oh My Zsh `custom/`, and mock
//! `rpm`, `dnf`, `smtpd`, and `systemctl` scripts. Never touches the host OS or invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::local_mail::{
    OPENSMTPD_DROPIN_CONTENTS, SMTPD_CONF_CONTENTS, ZSH_INBOX_BANNER_CONTENTS,
};
use lnxmaster::prefs::{LocalMail, Prefs};
use lnxmaster::settings::{Effect, LOCAL_MAIL_SCHEMA, Match, Setting};
use lnxmaster::value::Value;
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
            "lnxmaster-local-mail-{label}-{}-{id}",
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

const LOCAL_MAIL_SETTINGS: &[Setting] = &[
    Setting {
        schema: LOCAL_MAIL_SCHEMA,
        key: "packages",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Install s-nail and opensmtpd",
    },
    Setting {
        schema: LOCAL_MAIL_SCHEMA,
        key: "opensmtpd-local-only",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Configure socket-only OpenSMTPD",
    },
    Setting {
        schema: LOCAL_MAIL_SCHEMA,
        key: "zsh-inbox-banner",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Show local mail headers in interactive zsh",
    },
];

const INITIAL_ALIASES: &str = "\
# Basic system aliases -- these MUST be present.
mailer-daemon:\tpostmaster
postmaster:\troot

# Person who should get root's mail
#root:\t\tmarc
";

struct MockBins {
    rpm: PathBuf,
    dnf: PathBuf,
    smtpd: PathBuf,
    systemctl: PathBuf,
    dnf_log: PathBuf,
    smtpd_log: PathBuf,
    systemctl_log: PathBuf,
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn setup_mock_bins(dir: &Path, install_creates_smtpd: bool) -> MockBins {
    let rpmdb = dir.join("rpmdb.txt");
    let dnf_log = dir.join("dnf.log");
    let smtpd_log = dir.join("smtpd.log");
    let systemctl_log = dir.join("systemctl.log");
    let unit_installed = dir.join("unit-installed");
    let unit_enabled = dir.join("unit-enabled");
    let unit_active = dir.join("unit-active");

    fs::write(&rpmdb, "").unwrap();
    fs::write(&dnf_log, "").unwrap();
    fs::write(&smtpd_log, "").unwrap();
    fs::write(&systemctl_log, "").unwrap();

    let rpm = dir.join("rpm");
    write_executable(
        &rpm,
        &format!(
            r#"#!/bin/sh
set -eu
DB="{}"
if [ "$1" != "-q" ]; then
  echo "unexpected rpm args: $*" >&2
  exit 2
fi
shift
for pkg in "$@"; do
  grep -qxF "$pkg" "$DB"
done
"#,
            rpmdb.display()
        ),
    );

    let smtpd = dir.join("smtpd");
    let smtpd_script = format!(
        r#"#!/bin/sh
set -eu
LOG="{}"
printf '%s\n' "$*" >> "$LOG"
if [ "$1" = "-n" ] && [ "$2" = "-f" ] && [ -f "$3" ]; then
  echo "configuration OK" >&2
  exit 0
fi
echo "unexpected smtpd args: $*" >&2
exit 1
"#,
        smtpd_log.display()
    );

    if !install_creates_smtpd {
        write_executable(&smtpd, &smtpd_script);
        fs::write(&unit_installed, "installed\n").unwrap();
    }

    let dnf = dir.join("dnf");
    let smtpd_body_escaped = smtpd_script.replace('\'', "'\\''");
    write_executable(
        &dnf,
        &format!(
            r#"#!/bin/sh
set -eu
DB="{db}"
LOG="{log}"
SMTPD_BIN="{smtpd}"
UNIT_INSTALLED="{unit}"
printf '%s\n' "$*" >> "$LOG"
cmd="$1"
shift
if [ "$cmd" != "install" ]; then
  echo "unexpected dnf command: $cmd" >&2
  exit 1
fi
for arg in "$@"; do
  case "$arg" in
    -*) continue ;;
    *) grep -qxF "$arg" "$DB" || printf '%s\n' "$arg" >> "$DB" ;;
  esac
done
if grep -qxF "opensmtpd" "$DB" && [ ! -e "$SMTPD_BIN" ]; then
  printf '%s' '{smtpd_body}' > "$SMTPD_BIN"
  chmod 0755 "$SMTPD_BIN"
  printf 'installed\n' > "$UNIT_INSTALLED"
fi
"#,
            db = rpmdb.display(),
            log = dnf_log.display(),
            smtpd = smtpd.display(),
            unit = unit_installed.display(),
            smtpd_body = smtpd_body_escaped,
        ),
    );

    let systemctl = dir.join("systemctl");
    write_executable(
        &systemctl,
        &format!(
            r#"#!/bin/sh
set -eu
LOG="{log}"
INSTALLED="{installed}"
ENABLED="{enabled}"
ACTIVE="{active}"
cmd="$1"
shift
case "$cmd" in
  list-unit-files)
    if [ -e "$INSTALLED" ]; then
      echo "opensmtpd.service disabled -"
    fi
    ;;
  is-enabled)
    if [ -e "$ENABLED" ]; then
      echo "enabled"
    else
      echo "disabled"
      exit 1
    fi
    ;;
  is-active)
    if [ -e "$ACTIVE" ]; then
      echo "active"
    else
      echo "inactive"
      exit 3
    fi
    ;;
  daemon-reload)
    printf '%s\n' "$cmd" >> "$LOG"
    ;;
  enable)
    printf '%s %s\n' "$cmd" "$*" >> "$LOG"
    printf 'enabled\n' > "$ENABLED"
    ;;
  restart)
    printf '%s %s\n' "$cmd" "$*" >> "$LOG"
    printf 'active\n' > "$ACTIVE"
    ;;
  *)
    echo "unexpected systemctl command: $cmd" >&2
    exit 1
    ;;
esac
"#,
            log = systemctl_log.display(),
            installed = unit_installed.display(),
            enabled = unit_enabled.display(),
            active = unit_active.display(),
        ),
    );

    MockBins {
        rpm,
        dnf,
        smtpd,
        systemctl,
        dnf_log,
        smtpd_log,
        systemctl_log,
    }
}

#[test]
fn local_mail_full_round_trip_and_idempotency() {
    let dir = TempDir::new("roundtrip");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=fedora\nVERSION_ID=45\n").unwrap();
    let smtpd_conf = dir.0.join("etc/opensmtpd/smtpd.conf");
    let aliases = dir.0.join("etc/aliases");
    fs::create_dir_all(aliases.parent().unwrap()).unwrap();
    fs::write(&aliases, INITIAL_ALIASES).unwrap();
    let zsh_custom = dir.0.join("oh-my-zsh/custom");
    fs::create_dir_all(&zsh_custom).unwrap();
    let maildir_inbox = dir.0.join("Maildir/INBOX");

    let bins = setup_mock_bins(&dir.0, true);
    let mut prefs = LocalMail::with_test_env(
        &os_release,
        dir.0.join("no-ostree"),
        &bins.rpm,
        &bins.dnf,
        &bins.smtpd,
        &bins.systemctl,
        &smtpd_conf,
        &aliases,
        &zsh_custom,
        &maildir_inbox,
        "testuser",
    );

    // Dry-run before packages are installed: packages & zsh would change, opensmtpd skipped.
    let dry = apply(&mut prefs, LOCAL_MAIL_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(matches!(dry.entries[1].status, Status::Skipped(_)));
    assert_eq!(dry.entries[2].status, Status::WouldChange);
    assert!(!smtpd_conf.exists());
    assert!(!prefs.zsh_banner_path().exists());
    assert!(!prefs.maildir_inbox_path().exists());

    // First apply installs packages, creates smtpd, configures opensmtpd, and installs zsh hook.
    let first = apply(&mut prefs, LOCAL_MAIL_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert!(
        first.entries.iter().all(|e| e.status == Status::Changed),
        "expected all Changed, got {:?}",
        first.entries
    );

    assert_eq!(
        fs::read_to_string(&smtpd_conf).unwrap(),
        SMTPD_CONF_CONTENTS
    );
    assert_eq!(
        fs::read_to_string(prefs.opensmtpd_dropin_path()).unwrap(),
        OPENSMTPD_DROPIN_CONTENTS
    );
    assert!(SMTPD_CONF_CONTENTS.contains("maildir \"~/Maildir/INBOX\""));
    assert!(!SMTPD_CONF_CONTENTS.contains("mbox"));
    assert!(!SMTPD_CONF_CONTENTS.contains("listen on"));
    assert!(!SMTPD_CONF_CONTENTS.contains("relay"));
    assert!(prefs.maildir_inbox_path().join("cur").is_dir());
    assert!(prefs.maildir_inbox_path().join("new").is_dir());
    assert!(prefs.maildir_inbox_path().join("tmp").is_dir());

    assert_eq!(
        fs::read_to_string(&aliases).unwrap(),
        "\
# Basic system aliases -- these MUST be present.
mailer-daemon:\tpostmaster
postmaster:\troot

# Person who should get root's mail
#root:\t\tmarc
root:\t\ttestuser
"
    );
    assert_eq!(
        fs::read_to_string(prefs.zsh_banner_path()).unwrap(),
        ZSH_INBOX_BANNER_CONTENTS
    );
    assert_eq!(
        fs::read_to_string(&bins.dnf_log).unwrap(),
        "install -y s-nail opensmtpd\n"
    );
    assert_eq!(
        fs::read_to_string(&bins.smtpd_log).unwrap(),
        format!("-n -f {}\n", smtpd_conf.display())
    );
    assert_eq!(
        fs::read_to_string(&bins.systemctl_log).unwrap(),
        "daemon-reload\nenable opensmtpd.service\nrestart opensmtpd.service\n"
    );

    // Second apply is completely idempotent and runs no package/service writes.
    fs::write(&bins.dnf_log, "").unwrap();
    fs::write(&bins.smtpd_log, "").unwrap();
    fs::write(&bins.systemctl_log, "").unwrap();

    let second = apply(&mut prefs, LOCAL_MAIL_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert!(
        second.entries.iter().all(|e| e.status == Status::Unchanged),
        "expected all Unchanged, got {:?}",
        second.entries
    );
    assert_eq!(fs::read_to_string(&bins.dnf_log).unwrap(), "");
    assert_eq!(fs::read_to_string(&bins.smtpd_log).unwrap(), "");
    assert_eq!(fs::read_to_string(&bins.systemctl_log).unwrap(), "");
}

#[test]
fn non_fedora_and_missing_dirs_are_skipped() {
    let dir = TempDir::new("skips");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=ubuntu\nVERSION_ID=\"24.04\"\n").unwrap();

    let prefs = LocalMail::with_test_env(
        &os_release,
        dir.0.join("no-ostree"),
        dir.0.join("no-rpm"),
        dir.0.join("no-dnf"),
        dir.0.join("no-smtpd"),
        dir.0.join("no-systemctl"),
        dir.0.join("smtpd.conf"),
        dir.0.join("aliases"),
        dir.0.join("missing-zsh-custom"),
        dir.0.join("Maildir/INBOX"),
        "testuser",
    );

    assert_eq!(
        prefs.skip_reason(LOCAL_MAIL_SCHEMA, "packages"),
        Some("not Fedora".into())
    );
    assert_eq!(
        prefs.skip_reason(LOCAL_MAIL_SCHEMA, "opensmtpd-local-only"),
        Some("opensmtpd not installed".into())
    );
    assert_eq!(
        prefs.skip_reason(LOCAL_MAIL_SCHEMA, "zsh-inbox-banner"),
        Some("Oh My Zsh custom directory not found".into())
    );
}

#[test]
fn zsh_inbox_banner_can_be_disabled() {
    let dir = TempDir::new("zsh-disable");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=fedora\nVERSION_ID=45\n").unwrap();
    let zsh_custom = dir.0.join("oh-my-zsh/custom");
    fs::create_dir_all(&zsh_custom).unwrap();

    let mut prefs = LocalMail::with_test_env(
        &os_release,
        dir.0.join("no-ostree"),
        dir.0.join("no-rpm"),
        dir.0.join("no-dnf"),
        dir.0.join("no-smtpd"),
        dir.0.join("no-systemctl"),
        dir.0.join("smtpd.conf"),
        dir.0.join("aliases"),
        &zsh_custom,
        dir.0.join("Maildir/INBOX"),
        "testuser",
    );

    let enable = std::slice::from_ref(&LOCAL_MAIL_SETTINGS[2]);
    let disable = &[Setting {
        value: Value::Bool(false),
        ..LOCAL_MAIL_SETTINGS[2].clone()
    }];

    let res = apply(&mut prefs, enable, Mode::Apply);
    assert_eq!(res.entries[0].status, Status::Changed);
    assert!(prefs.zsh_banner_path().is_file());

    let res = apply(&mut prefs, disable, Mode::Apply);
    assert_eq!(res.entries[0].status, Status::Changed);
    assert!(!prefs.zsh_banner_path().exists());
    assert_eq!(
        prefs.read(LOCAL_MAIL_SCHEMA, "zsh-inbox-banner").unwrap(),
        Some(Value::Bool(false))
    );
}
