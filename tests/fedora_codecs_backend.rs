//! Integration tests for the Fedora multimedia codecs backend against isolated fake
//! `os-release`, sysfs PCI, `rpm`, and `dnf` scripts. Never touches the host OS or invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::FedoraCodecs;
use lnxmaster::settings::{Effect, FEDORA_CODECS_SCHEMA, Match, Setting};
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
            "lnxmaster-codecs-{label}-{}-{id}",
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

const CODEC_SETTINGS: &[Setting] = &[
    Setting {
        schema: FEDORA_CODECS_SCHEMA,
        key: "rpmfusion",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "RPM Fusion",
    },
    Setting {
        schema: FEDORA_CODECS_SCHEMA,
        key: "ffmpeg",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::RelaunchApps,
        description: "Full FFmpeg",
    },
    Setting {
        schema: FEDORA_CODECS_SCHEMA,
        key: "gstreamer",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::RelaunchApps,
        description: "GStreamer plugins",
    },
    Setting {
        schema: FEDORA_CODECS_SCHEMA,
        key: "vaapi-intel",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::RelaunchApps,
        description: "Intel VA-API",
    },
    Setting {
        schema: FEDORA_CODECS_SCHEMA,
        key: "vaapi-amd",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::RelaunchApps,
        description: "AMD VA-API",
    },
    Setting {
        schema: FEDORA_CODECS_SCHEMA,
        key: "gamescope-steam",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Gamescope and Steam",
    },
];

fn write_mock_rpm_dnf(dir: &Path, initial_pkgs: &[&str]) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let db = dir.join("rpmdb.txt");
    let log = dir.join("dnf.log");
    let mut contents = String::new();
    for pkg in initial_pkgs {
        contents.push_str(pkg);
        contents.push('\n');
    }
    fs::write(&db, contents).unwrap();
    fs::write(&log, "").unwrap();

    let rpm = dir.join("rpm");
    let rpm_body = format!(
        r#"#!/bin/sh
set -eu
DB="{}"
if [ "$1" != "-q" ]; then
  echo "unexpected rpm args: $*" >&2
  exit 2
fi
shift
if [ "${{1:-}}" = "--qf" ]; then
  fmt="$2"
  pkg="$3"
  [ "$fmt" = "%{{RELEASE}}" ] || exit 2
  line=$(grep -E "^$pkg(=|$)" "$DB" | head -n1 || true)
  [ -n "$line" ] || exit 1
  case "$line" in
    *=*) printf '%s' "${{line#*=}}" ;;
    *) printf '3.fc45' ;;
  esac
  exit 0
fi
for pkg in "$@"; do
  if ! grep -Eq "^$pkg(=|$)" "$DB"; then
    exit 1
  fi
done
"#,
        db.display()
    );
    fs::write(&rpm, rpm_body).unwrap();
    fs::set_permissions(&rpm, fs::Permissions::from_mode(0o755)).unwrap();

    let dnf = dir.join("dnf");
    let dnf_body = format!(
        r#"#!/bin/sh
set -eu
DB="{}"
LOG="{}"
printf '%s\n' "$*" >> "$LOG"
cmd="$1"
shift
case "$cmd" in
  install)
    for arg in "$@"; do
      case "$arg" in
        -*) continue ;;
        *rpmfusion-free-release-*) pkg="rpmfusion-free-release" ;;
        *rpmfusion-nonfree-release-*) pkg="rpmfusion-nonfree-release" ;;
        *) pkg="$arg" ;;
      esac
      grep -Eq "^$pkg(=|$)" "$DB" || printf '%s\n' "$pkg" >> "$DB"
    done
    ;;
  swap)
    old=""
    new=""
    for arg in "$@"; do
      case "$arg" in
        -*) continue ;;
        *)
          if [ -z "$old" ]; then old="$arg"
          elif [ -z "$new" ]; then new="$arg"
          fi
          ;;
      esac
    done
    grep -vxF "$old" "$DB" > "$DB.tmp" || true
    printf '%s\n' "$new" >> "$DB.tmp"
    mv "$DB.tmp" "$DB"
    ;;
  upgrade)
    grep -Ev '^NetworkManager(=|$)' "$DB" > "$DB.tmp" || true
    printf 'NetworkManager=3.lnxmaster1.fc45\n' >> "$DB.tmp"
    mv "$DB.tmp" "$DB"
    ;;
  *)
    echo "unexpected dnf command: $cmd" >&2
    exit 1
    ;;
esac
"#,
        db.display(),
        log.display()
    );
    fs::write(&dnf, dnf_body).unwrap();
    fs::set_permissions(&dnf, fs::Permissions::from_mode(0o755)).unwrap();

    (rpm, dnf, db, log)
}

fn seed_gpu(pci_dir: &Path, slot: &str, vendor: &str) {
    let dev = pci_dir.join(slot);
    fs::create_dir_all(&dev).unwrap();
    fs::write(dev.join("class"), "0x030000\n").unwrap();
    fs::write(dev.join("vendor"), format!("{vendor}\n")).unwrap();
}

#[test]
fn fedora_intel_codecs_dry_run_apply_and_idempotency() {
    let dir = TempDir::new("fedora-intel");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=fedora\nVERSION_ID=45\n").unwrap();
    let pci = dir.0.join("pci");
    seed_gpu(&pci, "0000:00:02.0", "0x8086");

    let (rpm, dnf, _db, log) = write_mock_rpm_dnf(
        &dir.0,
        &[
            "ffmpeg-free",
            "gstreamer1-plugin-libav",
            "libva-intel-media-driver",
        ],
    );
    let gst_cache = dir.0.join("gst-cache");
    fs::create_dir_all(&gst_cache).unwrap();
    fs::write(gst_cache.join("registry.x86_64.bin"), "stale").unwrap();

    let mut backend =
        FedoraCodecs::with_test_env(&os_release, dir.0.join("no-ostree"), &pci, &rpm, &dnf)
            .with_gstreamer_cache_dir(&gst_cache);

    let dry = apply(&mut backend, CODEC_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert_eq!(dry.entries[1].status, Status::WouldChange);
    assert_eq!(dry.entries[2].status, Status::WouldChange);
    assert_eq!(dry.entries[3].status, Status::WouldChange);
    assert_eq!(
        dry.entries[4].status,
        Status::Skipped("no AMD GPU detected".into())
    );
    assert_eq!(dry.entries[5].status, Status::WouldChange);
    assert!(fs::read_to_string(&log).unwrap().is_empty());
    assert!(gst_cache.exists(), "dry-run must not clear gstreamer cache");

    let first = apply(&mut backend, CODEC_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert!(
        !gst_cache.exists(),
        "apply must clear stale gstreamer registry cache after codec swaps"
    );
    assert_eq!(first.entries[0].status, Status::Changed);
    assert_eq!(first.entries[1].status, Status::Changed);
    assert_eq!(first.entries[2].status, Status::Changed);
    assert_eq!(first.entries[3].status, Status::Changed);
    assert_eq!(
        first.entries[4].status,
        Status::Skipped("no AMD GPU detected".into())
    );
    assert_eq!(first.entries[5].status, Status::Changed);
    assert!(first.needs_relaunch());

    let dnf_calls = fs::read_to_string(&log).unwrap();
    assert!(dnf_calls.contains("rpmfusion-free-release-45.noarch.rpm"));
    assert!(dnf_calls.contains("rpmfusion-nonfree-release-45.noarch.rpm"));
    assert!(dnf_calls.contains("swap -y ffmpeg-free ffmpeg --allowerasing"));
    assert!(dnf_calls.contains(
        "gstreamer1-plugins-bad-freeworld gstreamer1-plugins-ugly gstreamer1-plugin-libav"
    ));
    assert!(
        dnf_calls.contains("swap -y libva-intel-media-driver intel-media-driver --allowerasing")
    );
    assert!(dnf_calls.contains("install -y gamescope steam"));

    let second = apply(&mut backend, CODEC_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert_eq!(second.entries[0].status, Status::Unchanged);
    assert_eq!(second.entries[1].status, Status::Unchanged);
    assert_eq!(second.entries[2].status, Status::Unchanged);
    assert_eq!(second.entries[3].status, Status::Unchanged);
    assert_eq!(
        second.entries[4].status,
        Status::Skipped("no AMD GPU detected".into())
    );
    assert_eq!(second.entries[5].status, Status::Unchanged);
}

#[test]
fn non_fedora_skips_all_codec_settings() {
    let dir = TempDir::new("ubuntu");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=ubuntu\nVERSION_ID=\"24.04\"\n").unwrap();
    let mut backend = FedoraCodecs::with_test_env(
        &os_release,
        dir.0.join("no-ostree"),
        dir.0.join("pci"),
        dir.0.join("rpm"),
        dir.0.join("dnf"),
    );

    let outcome = apply(&mut backend, CODEC_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert!(
        outcome
            .entries
            .iter()
            .all(|e| e.status == Status::Skipped("not Fedora".into()))
    );
}

#[test]
fn ostree_fedora_is_skipped() {
    let dir = TempDir::new("silverblue");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=fedora\nVERSION_ID=45\n").unwrap();
    let ostree = dir.0.join("ostree-booted");
    fs::write(&ostree, "").unwrap();
    let mut backend = FedoraCodecs::with_test_env(
        &os_release,
        &ostree,
        dir.0.join("pci"),
        dir.0.join("rpm"),
        dir.0.join("dnf"),
    );

    let outcome = apply(&mut backend, CODEC_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert!(outcome.entries.iter().all(|e| {
        e.status == Status::Skipped("immutable Fedora (rpm-ostree) not supported".into())
    }));
}

const NM_FIX_SETTING: &[Setting] = &[Setting {
    schema: FEDORA_CODECS_SCHEMA,
    key: "networkmanager-secrets-fix",
    value: Value::Bool(true),
    matching: Match::Exact,
    effect: Effect::Reboot,
    description: "Patched NetworkManager",
}];

#[test]
fn networkmanager_secrets_fix_skips_unsupported_version_and_missing_pkg() {
    let dir_f44 = TempDir::new("nm-f44");
    let os_f44 = dir_f44.0.join("os-release");
    fs::write(&os_f44, "ID=fedora\nVERSION_ID=44\n").unwrap();
    let (rpm44, dnf44, _db44, _log44) = write_mock_rpm_dnf(&dir_f44.0, &["NetworkManager=3.fc44"]);
    let mut backend44 = FedoraCodecs::with_test_env(
        &os_f44,
        dir_f44.0.join("no-ostree"),
        dir_f44.0.join("pci"),
        &rpm44,
        &dnf44,
    );
    let outcome44 = apply(&mut backend44, NM_FIX_SETTING, Mode::DryRun);
    assert_eq!(
        outcome44.entries[0].status,
        Status::Skipped("patched NetworkManager repo only targets Fedora 45".into())
    );

    let dir_no_nm = TempDir::new("nm-missing");
    let os_no_nm = dir_no_nm.0.join("os-release");
    fs::write(&os_no_nm, "ID=fedora\nVERSION_ID=45\n").unwrap();
    let (rpm_no_nm, dnf_no_nm, _db, _log) = write_mock_rpm_dnf(&dir_no_nm.0, &[]);
    let mut backend_no_nm = FedoraCodecs::with_test_env(
        &os_no_nm,
        dir_no_nm.0.join("no-ostree"),
        dir_no_nm.0.join("pci"),
        &rpm_no_nm,
        &dnf_no_nm,
    );
    let outcome_no_nm = apply(&mut backend_no_nm, NM_FIX_SETTING, Mode::DryRun);
    assert_eq!(
        outcome_no_nm.entries[0].status,
        Status::Skipped("NetworkManager not installed".into())
    );
}

#[test]
fn networkmanager_secrets_fix_writes_repo_upgrades_and_is_idempotent() {
    let dir = TempDir::new("nm-apply");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=fedora\nVERSION_ID=45\n").unwrap();
    let repos_dir = dir.0.join("yum.repos.d");
    let (rpm, dnf, _db, log) = write_mock_rpm_dnf(&dir.0, &["NetworkManager=3.fc45"]);

    let mut backend = FedoraCodecs::with_test_env(
        &os_release,
        dir.0.join("no-ostree"),
        dir.0.join("pci"),
        &rpm,
        &dnf,
    )
    .with_yum_repos_dir(&repos_dir);

    let dry = apply(&mut backend, NM_FIX_SETTING, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(!repos_dir.join("lnxmaster-networkmanager.repo").exists());

    let first = apply(&mut backend, NM_FIX_SETTING, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert!(first.needs_reboot());

    let repo_body = fs::read_to_string(repos_dir.join("lnxmaster-networkmanager.repo")).unwrap();
    assert!(
        repo_body.contains("https://matti.github.io/NetworkManager/fedora/$releasever/$basearch/")
    );
    assert!(!repo_body.contains("priority="));
    let dnf_calls = fs::read_to_string(&log).unwrap();
    assert!(dnf_calls.contains(
        "upgrade -y --setopt=lnxmaster-networkmanager.metadata_expire=0 --best NetworkManager NetworkManager-*"
    ));

    let second = apply(&mut backend, NM_FIX_SETTING, Mode::Apply);
    assert!(
        !second.has_failures(),
        "second apply failed: {:?}",
        second.entries
    );
    assert_eq!(second.entries[0].status, Status::Unchanged);
}
