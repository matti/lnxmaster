//! Integration tests for the PAM backend against isolated temporary `/etc/pam.d`, PAM module,
//! and `echo` files. Never touches host `/etc/pam.d` or invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::{Pam, Prefs};
use lnxmaster::settings::{Effect, Match, PAM_SCHEMA, Setting};
use lnxmaster::value::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("lnxmaster-pam-{label}-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const DEFAULT_SUDO: &str = "\
#%PAM-1.0
auth       include      system-auth
account    include      system-auth
password   include      system-auth
session    optional     pam_keyinit.so revoke
session    required     pam_limits.so
session    include      system-auth
";

const SYSTEM_AUTH_WITH_FPRINTD: &str = "\
auth        required                                     pam_env.so
auth        required                                     pam_faildelay.so delay=2000000
auth        sufficient                                   pam_fprintd.so
auth        sufficient                                   pam_unix.so nullok
auth        required                                     pam_deny.so
";

const PAM_ENABLE_SETTINGS: &[Setting] = &[Setting {
    schema: PAM_SCHEMA,
    key: "sudo-fingerprint-ok",
    value: Value::Bool(true),
    matching: Match::Exact,
    effect: Effect::Immediate,
    description: "Print ok after successful sudo fingerprint authentication",
}];

const PAM_DISABLE_SETTINGS: &[Setting] = &[Setting {
    schema: PAM_SCHEMA,
    key: "sudo-fingerprint-ok",
    value: Value::Bool(false),
    matching: Match::Exact,
    effect: Effect::Immediate,
    description: "Restore default sudo PAM auth stack",
}];

fn seed_pam_env(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let pam_dir = root.join("pam.d");
    let sec_dir = root.join("security");
    let echo_bin = root.join("echo");
    fs::create_dir_all(&pam_dir).unwrap();
    fs::create_dir_all(&sec_dir).unwrap();
    fs::write(pam_dir.join("sudo"), DEFAULT_SUDO).unwrap();
    fs::write(pam_dir.join("system-auth"), SYSTEM_AUTH_WITH_FPRINTD).unwrap();
    fs::write(
        pam_dir.join("password-auth"),
        "auth sufficient pam_unix.so\n",
    )
    .unwrap();
    for module in ["pam_fprintd.so", "pam_exec.so", "pam_permit.so"] {
        fs::write(sec_dir.join(module), b"stub").unwrap();
    }
    fs::write(&echo_bin, b"stub").unwrap();
    (pam_dir, sec_dir, echo_bin)
}

#[test]
fn pam_dry_run_apply_idempotency_and_revert() {
    let dir = TempDir::new("roundtrip");
    let (pam_dir, sec_dir, echo_bin) = seed_pam_env(&dir.0);
    let mut prefs = Pam::with_test_env(&pam_dir, vec![sec_dir], &echo_bin);

    // Dry-run reports WouldChange without modifying sudo.
    let dry = apply(&mut prefs, PAM_ENABLE_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures());
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert_eq!(dry.entries[0].old, Some(Value::Bool(false)));
    assert_eq!(
        fs::read_to_string(pam_dir.join("sudo")).unwrap(),
        DEFAULT_SUDO
    );

    // Apply writes the managed sudo auth stack while preserving other PAM rules.
    let first = apply(&mut prefs, PAM_ENABLE_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(first.entries[0].status, Status::Changed);
    let expected_enabled = format!(
        "\
#%PAM-1.0
auth       required               pam_env.so
auth       required               pam_faildelay.so delay=2000000
-auth      [success=ok default=2] pam_fprintd.so
auth       optional               pam_exec.so quiet stdout {} ok
auth       sufficient             pam_permit.so
auth       include                password-auth
account    include      system-auth
password   include      system-auth
session    optional     pam_keyinit.so revoke
session    required     pam_limits.so
session    include      system-auth
",
        echo_bin.display()
    );
    assert_eq!(
        fs::read_to_string(pam_dir.join("sudo")).unwrap(),
        expected_enabled
    );

    // Re-running is a no-op.
    let second = apply(&mut prefs, PAM_ENABLE_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert_eq!(second.entries[0].status, Status::Unchanged);

    // Setting false reverts back to the default stack.
    let reverted = apply(&mut prefs, PAM_DISABLE_SETTINGS, Mode::Apply);
    assert!(
        !reverted.has_failures(),
        "revert failed: {:?}",
        reverted.entries
    );
    assert_eq!(reverted.entries[0].status, Status::Changed);
    assert_eq!(
        fs::read_to_string(pam_dir.join("sudo")).unwrap(),
        DEFAULT_SUDO
    );
}

#[test]
fn pam_skips_when_prereqs_missing_or_custom_stack() {
    // Missing password-auth
    let dir1 = TempDir::new("no-pw-auth");
    let (pam_dir, sec_dir, echo_bin) = seed_pam_env(&dir1.0);
    fs::remove_file(pam_dir.join("password-auth")).unwrap();
    let mut prefs = Pam::with_test_env(&pam_dir, vec![sec_dir], &echo_bin);
    let out = apply(&mut prefs, PAM_ENABLE_SETTINGS, Mode::Apply);
    assert!(matches!(out.entries[0].status, Status::Skipped(_)));
    assert_eq!(
        fs::read_to_string(pam_dir.join("sudo")).unwrap(),
        DEFAULT_SUDO
    );

    // Missing pam_fprintd.so
    let dir2 = TempDir::new("no-fprintd-mod");
    let (pam_dir, sec_dir, echo_bin) = seed_pam_env(&dir2.0);
    fs::remove_file(sec_dir.join("pam_fprintd.so")).unwrap();
    let mut prefs = Pam::with_test_env(&pam_dir, vec![sec_dir], &echo_bin);
    let out = apply(&mut prefs, PAM_ENABLE_SETTINGS, Mode::Apply);
    assert!(matches!(out.entries[0].status, Status::Skipped(_)));

    // system-auth without pam_fprintd.so
    let dir3 = TempDir::new("no-fprintd-sysauth");
    let (pam_dir, sec_dir, echo_bin) = seed_pam_env(&dir3.0);
    fs::write(pam_dir.join("system-auth"), "auth sufficient pam_unix.so\n").unwrap();
    let mut prefs = Pam::with_test_env(&pam_dir, vec![sec_dir], &echo_bin);
    let out = apply(&mut prefs, PAM_ENABLE_SETTINGS, Mode::Apply);
    assert!(matches!(out.entries[0].status, Status::Skipped(_)));

    // Custom /etc/pam.d/sudo auth stack
    let dir4 = TempDir::new("custom-sudo");
    let (pam_dir, sec_dir, echo_bin) = seed_pam_env(&dir4.0);
    let custom_sudo = "#%PAM-1.0\nauth sufficient pam_u2f.so\nauth include system-auth\n";
    fs::write(pam_dir.join("sudo"), custom_sudo).unwrap();
    let mut prefs = Pam::with_test_env(&pam_dir, vec![sec_dir], &echo_bin);
    let out = apply(&mut prefs, PAM_ENABLE_SETTINGS, Mode::Apply);
    assert!(matches!(out.entries[0].status, Status::Skipped(_)));
    assert_eq!(
        fs::read_to_string(pam_dir.join("sudo")).unwrap(),
        custom_sudo
    );
}

#[test]
fn pam_direct_write_rejects_custom_sudo_stack() {
    let dir = TempDir::new("reject-custom");
    let (pam_dir, sec_dir, echo_bin) = seed_pam_env(&dir.0);
    let custom_sudo = "#%PAM-1.0\nauth sufficient pam_u2f.so\nauth include system-auth\n";
    fs::write(pam_dir.join("sudo"), custom_sudo).unwrap();
    let mut prefs = Pam::with_test_env(&pam_dir, vec![sec_dir], &echo_bin);

    assert!(
        prefs
            .write(PAM_SCHEMA, "sudo-fingerprint-ok", &Value::Bool(true))
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(pam_dir.join("sudo")).unwrap(),
        custom_sudo
    );
}
