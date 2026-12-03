//! Integration tests against the real `gsettings` CLI using an isolated
//! `GSETTINGS_BACKEND=keyfile` directory. Never touches the user's real dconf database.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::{GSettings, Prefs};
use lnxmaster::settings::SETTINGS;
use lnxmaster::value::Value;
use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lnxmaster-test-{label}-{}-{id}",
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

#[test]
fn gsettings_keyfile_round_trip_and_idempotency() {
    let dir = TempDir::new("roundtrip");
    let mut prefs = GSettings::with_keyfile_dir(&dir.0);

    // Dry-run against fresh keyfile defaults reports changes without writing.
    let dry = apply(&mut prefs, SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert!(
        !dir.0.join("glib-2.0/settings/keyfile").exists(),
        "dry-run must not write keyfile"
    );

    // Real apply writes settings into the isolated keyfile and reads them back.
    let first = apply(&mut prefs, SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(
        prefs
            .read("org.gnome.desktop.peripherals.keyboard", "delay")
            .unwrap(),
        Some(Value::Uint(225))
    );
    assert_eq!(
        prefs
            .read("org.gnome.desktop.peripherals.keyboard", "repeat-interval")
            .unwrap(),
        Some(Value::Uint(25))
    );
    assert_eq!(
        prefs
            .read("org.gnome.desktop.peripherals.keyboard", "repeat")
            .unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.desktop.peripherals.touchpad",
                "disable-while-typing"
            )
            .unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.power",
                "sleep-inactive-ac-type"
            )
            .unwrap(),
        Some(Value::Str(Cow::Borrowed("nothing")))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.power",
                "sleep-inactive-battery-type"
            )
            .unwrap(),
        Some(Value::Str(Cow::Borrowed("nothing")))
    );

    // Running again is a no-op: every entry is unchanged.
    let second = apply(&mut prefs, SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert!(
        second.entries.iter().all(|e| e.status == Status::Unchanged),
        "expected all unchanged, got: {:?}",
        second.entries
    );
}

#[test]
fn unknown_schema_and_key_return_errors() {
    let dir = TempDir::new("errors");
    let prefs = GSettings::with_keyfile_dir(&dir.0);

    assert!(prefs.read("org.lnxmaster.nonexistent", "key").is_err());
    assert!(
        prefs
            .read("org.gnome.desktop.peripherals.keyboard", "nonexistent-key")
            .is_err()
    );
}
