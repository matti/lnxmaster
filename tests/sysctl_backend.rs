//! Integration tests for the Linux sysctl backend against isolated temporary directories.
//! Never touches `/proc/sys` or `/etc/sysctl.d` and never invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::{Prefs, Sysctl};
use lnxmaster::settings::{Effect, Match, SYSCTL_SCHEMA, Setting};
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
            "lnxmaster-sysctl-{label}-{}-{id}",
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

const INOTIFY: &[Setting] = &[Setting {
    schema: SYSCTL_SCHEMA,
    key: "fs.inotify.max_user_instances",
    value: Value::Uint(1024),
    matching: Match::AtLeast,
    effect: Effect::Immediate,
    description: "Inotify instances per user",
}];

#[test]
fn sysctl_higher_existing_value_is_left_unchanged() {
    let dir = TempDir::new("higher");
    let proc_sys = dir.0.join("proc-sys");
    let sysctl_d = dir.0.join("sysctl.d");
    let path = proc_sys.join("fs/inotify/max_user_instances");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "2048\n").unwrap();

    let mut sysctl = Sysctl::with_dirs(&proc_sys, &sysctl_d);
    let outcome = apply(&mut sysctl, INOTIFY, Mode::Apply);
    assert!(!outcome.has_failures());
    assert_eq!(outcome.entries[0].status, Status::Unchanged);
    assert_eq!(outcome.entries[0].old, Some(Value::Uint(2048)));
    assert!(
        !sysctl.conf_path().exists(),
        "must not touch sysctl.d when already satisfied"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "2048\n");
}

#[test]
fn sysctl_missing_key_reports_error() {
    let dir = TempDir::new("missing");
    let sysctl = Sysctl::with_dirs(dir.0.join("proc-sys"), dir.0.join("sysctl.d"));
    assert!(
        sysctl
            .read(SYSCTL_SCHEMA, "fs.inotify.nonexistent_key")
            .is_err()
    );
}

#[test]
fn sysctl_updates_string_and_uint_network_settings() {
    let dir = TempDir::new("net");
    let proc_sys = dir.0.join("proc-sys");
    let sysctl_d = dir.0.join("sysctl.d");

    let cc_path = proc_sys.join("net/ipv4/tcp_congestion_control");
    let rp_path = proc_sys.join("net/ipv4/conf/default/rp_filter");
    fs::create_dir_all(cc_path.parent().unwrap()).unwrap();
    fs::create_dir_all(rp_path.parent().unwrap()).unwrap();
    fs::write(&cc_path, "cubic\n").unwrap();
    fs::write(&rp_path, "1\n").unwrap();

    const NET: &[Setting] = &[
        Setting {
            schema: SYSCTL_SCHEMA,
            key: "net.ipv4.tcp_congestion_control",
            value: Value::Str(Cow::Borrowed("bbr")),
            matching: Match::Exact,
            effect: Effect::Immediate,
            description: "TCP congestion control",
        },
        Setting {
            schema: SYSCTL_SCHEMA,
            key: "net.ipv4.conf.default.rp_filter",
            value: Value::Uint(2),
            matching: Match::Exact,
            effect: Effect::Immediate,
            description: "Default rp_filter",
        },
    ];

    let mut sysctl = Sysctl::with_dirs(&proc_sys, &sysctl_d);
    let outcome = apply(&mut sysctl, NET, Mode::Apply);
    assert!(!outcome.has_failures());
    assert_eq!(outcome.entries[0].status, Status::Changed);
    assert_eq!(
        outcome.entries[0].old,
        Some(Value::Str(Cow::Owned("cubic".into())))
    );
    assert_eq!(outcome.entries[1].status, Status::Changed);
    assert_eq!(outcome.entries[1].old, Some(Value::Uint(1)));

    assert_eq!(fs::read_to_string(&cc_path).unwrap(), "bbr\n");
    assert_eq!(fs::read_to_string(&rp_path).unwrap(), "2\n");
    let conf = fs::read_to_string(sysctl.conf_path()).unwrap();
    assert!(conf.contains("net.ipv4.tcp_congestion_control = bbr\n"));
    assert!(conf.contains("net.ipv4.conf.default.rp_filter = 2\n"));

    // Second run must be idempotent.
    let second = apply(&mut sysctl, NET, Mode::Apply);
    assert!(!second.has_failures());
    assert!(second.entries.iter().all(|e| e.status == Status::Unchanged));
}
