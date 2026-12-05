//! Integration tests against the real `gsettings` CLI using an isolated
//! `GSETTINGS_BACKEND=keyfile` directory. Never touches the user's real dconf database.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::{
    FedoraCodecs, Firewall, Flatpak, GSettings, Groups, Prefs, Startup, Sysctl, SystemPrefs,
    Systemd, Udev, Vconsole,
};
use lnxmaster::settings::{SETTINGS, SYSCTL_SCHEMA};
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
fn system_backends_round_trip_and_idempotency() {
    let dir = TempDir::new("roundtrip");
    let proc_sys = dir.0.join("proc-sys");
    let sysctl_d = dir.0.join("sysctl.d");
    let inotify_path = proc_sys.join("fs/inotify/max_user_instances");
    fs::create_dir_all(inotify_path.parent().unwrap()).expect("create fake proc dir");
    fs::write(&inotify_path, "128\n").expect("seed fake proc value");
    let sysrq_path = proc_sys.join("kernel/sysrq");
    fs::create_dir_all(sysrq_path.parent().unwrap()).expect("create fake kernel proc dir");
    fs::write(&sysrq_path, "16\n").expect("seed fake sysrq value");

    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=ubuntu\nVERSION_ID=\"24.04\"\n").expect("seed fake os-release");

    let mut prefs = SystemPrefs::with_backends(
        GSettings::with_keyfile_dir(&dir.0),
        Sysctl::with_dirs(&proc_sys, &sysctl_d),
        Systemd::with_test_env(dir.0.join("systemd"), dir.0.join("no-systemctl")),
        Vconsole::with_test_env(
            dir.0.join("vconsole.conf"),
            vec![dir.0.join("no-consolefonts")],
            dir.0.join("no-systemctl"),
        ),
        Groups::with_test_env(dir.0.join("no-group"), "testuser", dir.0.join("no-usermod")),
        Udev::with_test_env(
            dir.0.join("no-i2c"),
            dir.0.join("udev-rules"),
            dir.0.join("no-udevadm"),
        ),
        Firewall::with_bins(dir.0.join("no-firewall-cmd"), dir.0.join("no-systemctl")),
        Flatpak::with_bin(dir.0.join("no-flatpak")),
        FedoraCodecs::with_test_env(
            &os_release,
            dir.0.join("no-ostree"),
            dir.0.join("no-pci"),
            dir.0.join("no-rpm"),
            dir.0.join("no-dnf"),
        ),
        Startup::with_test_env(
            dir.0.join("autostart"),
            dir.0.join("extensions"),
            vec![dir.0.join("no-apps")],
            Some(dir.0.clone()),
            Some(dir.0.join("no-schemas")),
        ),
    );

    // Dry-run against fresh defaults reports changes without writing.
    let dry = apply(&mut prefs, SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert!(
        !dir.0.join("glib-2.0/settings/keyfile").exists(),
        "dry-run must not write keyfile"
    );
    assert!(
        !sysctl_d.join("99-lnxmaster.conf").exists(),
        "dry-run must not write sysctl.d conf"
    );
    assert_eq!(fs::read_to_string(&inotify_path).unwrap(), "128\n");

    // Real apply writes settings into the isolated backends and reads them back.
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
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "fs.inotify.max_user_instances")
            .unwrap(),
        Some(Value::Uint(1024))
    );
    assert_eq!(
        prefs.read(SYSCTL_SCHEMA, "kernel.sysrq").unwrap(),
        Some(Value::Uint(244))
    );
    assert_eq!(
        fs::read_to_string(sysctl_d.join("99-lnxmaster.conf")).unwrap(),
        "# Managed by lnxmaster\nfs.inotify.max_user_instances = 1024\nkernel.sysrq = 244\n"
    );

    // Running again is a no-op: every applicable entry is unchanged, non-applicable entries stay skipped.
    let second = apply(&mut prefs, SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert!(
        second
            .entries
            .iter()
            .all(|e| matches!(e.status, Status::Unchanged | Status::Skipped(_))),
        "expected all unchanged or skipped, got: {:?}",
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
