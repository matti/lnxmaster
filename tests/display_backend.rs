use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::Display;
use lnxmaster::settings::{DISPLAY_SCHEMA, Effect, Match, Setting};
use lnxmaster::value::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("lnxmaster-{prefix}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_fake_gdbus(dir: &TempDir, state_file: &std::path::Path) -> PathBuf {
    let script = dir.0.join("fake-gdbus");
    let body = format!(
        r#"#!/usr/bin/env bash
set -euo pipefail
STATE="{state}"
if [[ "$*" == *"GetCurrentState"* ]]; then
    cat "$STATE"
    exit 0
fi
if [[ "$*" == *"ApplyMonitorsConfig"* ]]; then
    if [[ "$*" == *"+vrr"* ]]; then
        printf "(uint32 5, [(('eDP-1', 'SDC', 'ATNA40HQ09-0 ', '0x0000003b'), [('2880x1800@120.000', 2880, 1800, 120.0, 1.6666666, [1.0], {{'is-preferred': <true>}}), ('2880x1800@120.000+vrr', 2880, 1800, 120.0, 1.6666666, [1.0], {{'is-current': <true>, 'refresh-rate-mode': <'variable'>}})], {{}})], [(0, 0, 1.6666666, uint32 0, true, [('eDP-1', 'SDC', 'ATNA40HQ09-0 ', '0x0000003b')], @a{{sv}} {{}})], {{'layout-mode': <uint32 1>}})\n" > "$STATE"
    fi
    exit 0
fi
exit 1
"#,
        state = state_file.display()
    );
    fs::write(&script, body).expect("write fake gdbus");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod fake gdbus");
    script
}

const VRR_SETTING: Setting = Setting {
    schema: DISPLAY_SCHEMA,
    key: "variable-refresh-rate",
    value: Value::Bool(true),
    matching: Match::Exact,
    effect: Effect::Immediate,
    description: "Variable Refresh Rate (VRR): enabled on supported displays",
};

#[test]
fn enables_vrr_and_is_idempotent() {
    let dir = TempDir::new("display-vrr");
    let state_file = dir.0.join("state.gv");
    fs::write(
        &state_file,
        "(uint32 4, [(('eDP-1', 'SDC', 'ATNA40HQ09-0 ', '0x0000003b'), [('2880x1800@120.000', 2880, 1800, 120.0, 1.6666666, [1.0], {'is-preferred': <true>, 'is-current': <true>}), ('2880x1800@120.000+vrr', 2880, 1800, 120.0, 1.6666666, [1.0], {'refresh-rate-mode': <'variable'>})], {})], [(0, 0, 1.6666666, uint32 0, true, [('eDP-1', 'SDC', 'ATNA40HQ09-0 ', '0x0000003b')], @a{sv} {})], {'layout-mode': <uint32 1>})\n",
    )
    .expect("seed state");

    let gdbus = write_fake_gdbus(&dir, &state_file);
    let mut backend = Display::with_bin(&gdbus);

    // Dry run reports WouldChange and leaves state untouched.
    let dry = apply(&mut backend, &[VRR_SETTING], Mode::DryRun);
    assert_eq!(dry.entries.len(), 1);
    assert_eq!(dry.entries[0].status, Status::WouldChange);

    // Real apply switches to +vrr and verifies readback.
    let applied = apply(&mut backend, &[VRR_SETTING], Mode::Apply);
    assert_eq!(applied.entries[0].status, Status::Changed);

    // Second apply is Unchanged.
    let again = apply(&mut backend, &[VRR_SETTING], Mode::Apply);
    assert_eq!(again.entries[0].status, Status::Unchanged);
}

#[test]
fn skips_when_gdbus_or_vrr_unavailable() {
    let dir = TempDir::new("display-skip");
    let mut missing = Display::with_bin(dir.0.join("no-gdbus"));
    let res = apply(&mut missing, &[VRR_SETTING], Mode::Apply);
    assert!(matches!(res.entries[0].status, Status::Skipped(_)));
}
