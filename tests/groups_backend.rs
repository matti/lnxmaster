//! Integration tests for the `groups` backend using a synthetic `/etc/group` file and a mock
//! `usermod` script in a temp directory. Never touches host `/etc/group` or invokes `sudo`.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::Groups;
use lnxmaster::settings::{GROUPS_SCHEMA, SETTINGS, Setting};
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
            "lnxmaster-groups-test-{label}-{}-{id}",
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

fn group_settings() -> Vec<Setting> {
    SETTINGS
        .iter()
        .filter(|s| s.schema == GROUPS_SCHEMA)
        .cloned()
        .collect()
}

fn write_mock_usermod(path: &Path, group_file: &Path, log_file: &Path) {
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--help\" ]; then exit 0; fi\n\
         echo \"$*\" >> \"{}\"\n\
         if [ \"$1\" = \"-aG\" ]; then\n\
           grp=\"$2\"\n\
           usr=\"$3\"\n\
           awk -F: -v OFS=: -v g=\"$grp\" -v u=\"$usr\" '\n\
             $1 == g {{\n\
               if ($4 == \"\") {{ $4 = u }}\n\
               else {{ $4 = $4 \",\" u }}\n\
             }}\n\
             {{ print }}\n\
           ' \"{}\" > \"{}\".tmp && mv \"{}\".tmp \"{}\"\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        log_file.display(),
        group_file.display(),
        group_file.display(),
        group_file.display(),
        group_file.display(),
    );
    fs::write(path, script).expect("write mock usermod");
    let mut perms = fs::metadata(path).expect("stat mock usermod").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod mock usermod");
}

#[test]
fn adds_user_to_audio_and_dialout_groups_and_is_idempotent() {
    let dir = TempDir::new("apply");
    let group_file = dir.0.join("group");
    let log_file = dir.0.join("usermod.log");
    let usermod = dir.0.join("usermod");

    fs::write(
        &group_file,
        "root:x:0:\nwheel:x:10:mpa\ndialout:x:18:\naudio:x:63:\n",
    )
    .expect("seed group file");
    write_mock_usermod(&usermod, &group_file, &log_file);

    let settings = group_settings();
    let mut backend = Groups::with_test_env(&group_file, "mpa", &usermod);

    // Dry-run reports WouldChange without calling usermod.
    let dry = apply(&mut backend, &settings, Mode::DryRun);
    assert_eq!(dry.entries.len(), 2);
    for entry in &dry.entries {
        assert_eq!(entry.status, Status::WouldChange);
        assert_eq!(entry.old, Some(Value::Bool(false)));
    }
    assert!(!log_file.exists());

    // Real apply adds user to audio and dialout groups and reads back Bool(true).
    let applied = apply(&mut backend, &settings, Mode::Apply);
    assert_eq!(applied.entries.len(), 2);
    for entry in &applied.entries {
        assert_eq!(entry.status, Status::Changed);
        assert_eq!(entry.old, Some(Value::Bool(false)));
    }
    let log = fs::read_to_string(&log_file).expect("read mock log");
    assert_eq!(log.trim(), "-aG audio mpa\n-aG dialout mpa");

    // Second apply is a no-op.
    let again = apply(&mut backend, &settings, Mode::Apply);
    assert_eq!(again.entries.len(), 2);
    for entry in &again.entries {
        assert_eq!(entry.status, Status::Unchanged);
        assert_eq!(entry.old, Some(Value::Bool(true)));
    }
}

#[test]
fn skips_when_group_missing_or_root_user_or_usermod_absent() {
    let dir = TempDir::new("skip");
    let group_file = dir.0.join("group");
    let log_file = dir.0.join("usermod.log");
    let usermod = dir.0.join("usermod");
    fs::write(&group_file, "root:x:0:\nwheel:x:10:mpa\n").expect("seed group file");
    write_mock_usermod(&usermod, &group_file, &log_file);

    let settings = group_settings();

    // Missing audio/dialout groups -> skipped.
    let mut missing_group = Groups::with_test_env(&group_file, "mpa", &usermod);
    let res = apply(&mut missing_group, &settings, Mode::Apply);
    assert!(
        res.entries
            .iter()
            .all(|e| matches!(e.status, Status::Skipped(_)))
    );

    // Root user -> skipped.
    fs::write(&group_file, "root:x:0:\ndialout:x:18:\naudio:x:63:\n").expect("seed groups");
    let mut root_user = Groups::with_test_env(&group_file, "root", &usermod);
    let res = apply(&mut root_user, &settings, Mode::Apply);
    assert!(
        res.entries
            .iter()
            .all(|e| matches!(e.status, Status::Skipped(_)))
    );

    // Missing usermod binary -> skipped.
    let mut no_bin = Groups::with_test_env(&group_file, "mpa", dir.0.join("no-usermod"));
    let res = apply(&mut no_bin, &settings, Mode::Apply);
    assert!(
        res.entries
            .iter()
            .all(|e| matches!(e.status, Status::Skipped(_)))
    );
}
