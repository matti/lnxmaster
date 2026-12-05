//! Integration tests for the Flatpak backend against a fake `flatpak` script in a temp dir.
//! Never touches the host Flatpak installation or invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::Flatpak;
use lnxmaster::settings::{Effect, FLATPAK_SCHEMA, Match, Setting};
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
            "lnxmaster-flatpak-{label}-{}-{id}",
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

const FLATPAK_SETTINGS: &[Setting] = &[
    Setting {
        schema: FLATPAK_SCHEMA,
        key: "flathub",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Enable unfiltered Flathub system remote",
    },
    Setting {
        schema: FLATPAK_SCHEMA,
        key: "fedora-remote",
        value: Value::Bool(false),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Disable Fedora Flatpaks remote",
    },
];

fn write_mock_flatpak(dir: &Path, initial_remotes: &str) -> (PathBuf, PathBuf) {
    let state = dir.join("remotes.state");
    fs::write(&state, initial_remotes).unwrap();
    let script = dir.join("flatpak");
    let body = format!(
        r#"#!/bin/sh
set -eu
STATE="{}"
cmd="$1"
shift
case "$cmd" in
  remotes)
    cat "$STATE"
    ;;
  remote-add)
    grep -q '^flathub' "$STATE" || printf 'flathub\n' >> "$STATE"
    ;;
  remote-modify)
    case "$*" in
      *"--enable --no-filter flathub"*)
        grep -v '^flathub' "$STATE" > "$STATE.tmp" || true
        printf 'flathub\n' >> "$STATE.tmp"
        mv "$STATE.tmp" "$STATE"
        ;;
      *"--disable fedora"*)
        grep -v '^fedora	' "$STATE" > "$STATE.tmp" || true
        printf 'fedora\tdisabled,oci\n' >> "$STATE.tmp"
        mv "$STATE.tmp" "$STATE"
        ;;
      *)
        echo "unexpected remote-modify args: $*" >&2
        exit 1
        ;;
    esac
    ;;
  *)
    echo "unexpected flatpak command: $cmd" >&2
    exit 1
    ;;
esac
"#,
        state.display()
    );
    fs::write(&script, body).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    (script, state)
}

#[test]
fn flatpak_dry_run_apply_and_idempotency() {
    let dir = TempDir::new("roundtrip");
    let initial = "fedora\toci\nflathub\tfiltered\n";
    let (bin, state) = write_mock_flatpak(&dir.0, initial);
    let mut flatpak = Flatpak::with_bin(&bin);

    let dry = apply(&mut flatpak, FLATPAK_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert_eq!(dry.entries[1].status, Status::WouldChange);
    assert_eq!(fs::read_to_string(&state).unwrap(), initial);

    let first = apply(&mut flatpak, FLATPAK_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert_eq!(first.entries[1].status, Status::Changed);

    let second = apply(&mut flatpak, FLATPAK_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert!(
        second.entries.iter().all(|e| e.status == Status::Unchanged),
        "expected unchanged on second run, got: {:?}",
        second.entries
    );
}

#[test]
fn flatpak_adds_missing_flathub_and_skips_absent_fedora_remote() {
    let dir = TempDir::new("ubuntu-like");
    let (bin, _) = write_mock_flatpak(&dir.0, "");
    let mut flatpak = Flatpak::with_bin(&bin);

    let outcome = apply(&mut flatpak, FLATPAK_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures(), "failed: {:?}", outcome.entries);
    assert_eq!(outcome.entries[0].status, Status::Changed);
    assert_eq!(
        outcome.entries[1].status,
        Status::Skipped("fedora remote not configured".into())
    );
}

#[test]
fn flatpak_missing_binary_is_skipped() {
    let dir = TempDir::new("missing");
    let mut flatpak = Flatpak::with_bin(dir.0.join("no-such-flatpak"));

    let outcome = apply(&mut flatpak, FLATPAK_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert!(
        outcome
            .entries
            .iter()
            .all(|e| e.status == Status::Skipped("flatpak not installed".into()))
    );
}
