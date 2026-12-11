//! Integration tests for the Linux modprobe backend against isolated temporary directories.
//! Never touches `/sys/module` or `/etc/modprobe.d` and never invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::Modprobe;
use lnxmaster::settings::{Effect, MODPROBE_SCHEMA, Match, Setting};
use lnxmaster::value::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lnxmaster-modprobe-{label}-{}-{id}",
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

const KVM_SETTINGS: &[Setting] = &[
    Setting {
        schema: MODPROBE_SCHEMA,
        key: "kvm.ignore_msrs",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "KVM ignore_msrs",
    },
    Setting {
        schema: MODPROBE_SCHEMA,
        key: "kvm.report_ignored_msrs",
        value: Value::Bool(false),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "KVM report_ignored_msrs",
    },
];

#[test]
fn modprobe_applies_live_persists_and_is_idempotent() {
    let dir = TempDir::new("apply");
    let sys_mod = dir.0.join("sys-module");
    let modprobe_d = dir.0.join("modprobe.d");
    let params_dir = sys_mod.join("kvm/parameters");
    fs::create_dir_all(&params_dir).unwrap();
    fs::write(params_dir.join("ignore_msrs"), "N\n").unwrap();
    fs::write(params_dir.join("report_ignored_msrs"), "Y\n").unwrap();

    let mut mp = Modprobe::with_dirs(&sys_mod, &modprobe_d);

    // Dry-run does not modify sysfs or create modprobe.d conf.
    let dry = apply(&mut mp, KVM_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures());
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert_eq!(dry.entries[1].status, Status::WouldChange);
    assert!(!mp.conf_path().exists());
    assert_eq!(
        fs::read_to_string(params_dir.join("ignore_msrs")).unwrap(),
        "N\n"
    );

    // Apply writes both live sysfs parameters and /etc/modprobe.d/99-lnxmaster.conf.
    let first = apply(&mut mp, KVM_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert_eq!(first.entries[1].status, Status::Changed);
    assert_eq!(
        fs::read_to_string(params_dir.join("ignore_msrs")).unwrap(),
        "Y\n"
    );
    assert_eq!(
        fs::read_to_string(params_dir.join("report_ignored_msrs")).unwrap(),
        "N\n"
    );
    let conf = fs::read_to_string(mp.conf_path()).unwrap();
    assert!(conf.contains("options kvm ignore_msrs=1"));
    assert!(conf.contains("options kvm report_ignored_msrs=0"));

    // Second run is a no-op (unchanged).
    let second = apply(&mut mp, KVM_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert_eq!(second.entries[0].status, Status::Unchanged);
    assert_eq!(second.entries[1].status, Status::Unchanged);
}

#[test]
fn modprobe_persists_even_when_live_value_already_set_temporarily() {
    let dir = TempDir::new("persist-live");
    let sys_mod = dir.0.join("sys-module");
    let modprobe_d = dir.0.join("modprobe.d");
    let params_dir = sys_mod.join("kvm/parameters");
    fs::create_dir_all(&params_dir).unwrap();
    fs::write(params_dir.join("ignore_msrs"), "Y\n").unwrap();
    fs::write(params_dir.join("report_ignored_msrs"), "N\n").unwrap();

    let mut mp = Modprobe::with_dirs(&sys_mod, &modprobe_d);
    let outcome = apply(&mut mp, KVM_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert_eq!(outcome.entries[0].status, Status::Changed);
    assert_eq!(outcome.entries[1].status, Status::Changed);
    let conf = fs::read_to_string(mp.conf_path()).unwrap();
    assert!(conf.contains("options kvm ignore_msrs=1"));
    assert!(conf.contains("options kvm report_ignored_msrs=0"));
}

#[test]
fn modprobe_skips_when_kernel_module_not_loaded() {
    let dir = TempDir::new("missing");
    let mut mp = Modprobe::with_dirs(dir.0.join("sys-module"), dir.0.join("modprobe.d"));
    let outcome = apply(&mut mp, KVM_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert!(matches!(outcome.entries[0].status, Status::Skipped(_)));
    assert!(matches!(outcome.entries[1].status, Status::Skipped(_)));
    assert!(!mp.conf_path().exists());
}
