//! Human-readable output.

use crate::apply::{Entry, Mode, Outcome, Status};
use crate::value::Value;

fn target(e: &Entry) -> String {
    format!("{} {}", e.setting.schema, e.setting.key)
}

/// Shows types only when a change also changes the type.
fn transition(old: Option<&Value>, new: &Value) -> String {
    match old {
        None => format!("not set -> {new}"),
        Some(old) if old.same_type(new) => format!("{old} -> {new}"),
        Some(old) => format!("{old} ({}) -> {new} ({})", old.type_name(), new.type_name()),
    }
}

pub fn line(e: &Entry) -> String {
    let desired = &e.setting.value;
    let (label, detail) = match &e.status {
        Status::Unchanged => {
            let actual = e.old.as_ref().unwrap_or(desired);
            ("unchanged", format!("{} = {actual}", target(e)))
        }
        Status::Skipped(reason) => ("skipped", format!("{} ({reason})", target(e))),
        Status::WouldChange => (
            "would change",
            format!("{}: {}", target(e), transition(e.old.as_ref(), desired)),
        ),
        Status::Changed => (
            "changed",
            format!("{}: {}", target(e), transition(e.old.as_ref(), desired)),
        ),
        Status::Failed(err) => ("ERROR", format!("{}: {err}", target(e))),
    };
    format!("{label:<12} {detail}  - {}", e.setting.description)
}

pub fn summary(o: &Outcome) -> Vec<String> {
    let dry = o.mode == Mode::DryRun;
    let differ = o.count(|s| matches!(s, Status::Changed | Status::WouldChange));
    let same = o.count(|s| *s == Status::Unchanged);
    let skipped = o.count(|s| matches!(s, Status::Skipped(_)));
    let failed = o.count(|s| matches!(s, Status::Failed(_)));
    let skipped_part = if skipped > 0 {
        format!(", skipped: {skipped}")
    } else {
        String::new()
    };
    let mut out = vec![if dry {
        format!(
            "Dry run, nothing written. Would change: {differ}, unchanged: {same}{skipped_part}, errors: {failed}."
        )
    } else {
        format!("Done. Changed: {differ}, unchanged: {same}{skipped_part}, errors: {failed}.")
    }];
    if o.needs_reboot() {
        out.push("Some changes take effect only after a reboot.".into());
    }
    if o.needs_relogin() {
        out.push("Some changes take effect only after you log out and back in.".into());
    }
    if o.needs_relaunch() {
        out.push("Running apps will pick up some changes only after being relaunched.".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::apply;
    use crate::prefs::memory::MemoryPrefs;
    use crate::settings::{Effect, Match, Setting};

    const KB: &str = "org.gnome.desktop.peripherals.keyboard";

    const TABLE: &[Setting] = &[Setting {
        schema: KB,
        key: "delay",
        value: Value::Uint(225),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Delay before repeat: 225 ms",
    }];

    #[test]
    fn dry_run_line_and_summary() {
        let mut p = MemoryPrefs::default().with(KB, "delay", Value::Uint(500));
        let o = apply(&mut p, TABLE, Mode::DryRun);
        assert_eq!(
            line(&o.entries[0]),
            "would change org.gnome.desktop.peripherals.keyboard delay: 500 -> 225  - Delay before repeat: 225 ms"
        );
        assert_eq!(
            summary(&o),
            vec!["Dry run, nothing written. Would change: 1, unchanged: 0, errors: 0."]
        );
    }

    #[test]
    fn type_change_shows_type_names() {
        let mut p = MemoryPrefs::default().with(KB, "delay", Value::Int(500));
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(
            line(&o.entries[0]),
            "changed      org.gnome.desktop.peripherals.keyboard delay: 500 (integer) -> 225 (unsigned integer)  - Delay before repeat: 225 ms"
        );
    }

    #[test]
    fn unchanged_has_no_notes() {
        let mut p = MemoryPrefs::default().with(KB, "delay", Value::Uint(225));
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(
            line(&o.entries[0]),
            "unchanged    org.gnome.desktop.peripherals.keyboard delay = 225  - Delay before repeat: 225 ms"
        );
        assert_eq!(
            summary(&o),
            vec!["Done. Changed: 0, unchanged: 1, errors: 0."]
        );
    }

    #[test]
    fn failed_write_is_formatted_as_error() {
        let mut p = MemoryPrefs::default().with(KB, "delay", Value::Uint(500));
        p.failing_keys.insert("delay".into());
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(
            line(&o.entries[0]),
            "ERROR        org.gnome.desktop.peripherals.keyboard delay: simulated error: delay  - Delay before repeat: 225 ms"
        );
    }

    #[test]
    fn unchanged_at_least_shows_actual_value() {
        const SYSCTL: &[Setting] = &[Setting {
            schema: "sysctl",
            key: "fs.inotify.max_user_instances",
            value: Value::Uint(1024),
            matching: Match::AtLeast,
            effect: Effect::Immediate,
            description: "Inotify instances per user",
        }];
        let mut p = MemoryPrefs::default().with(
            "sysctl",
            "fs.inotify.max_user_instances",
            Value::Uint(2048),
        );
        let o = apply(&mut p, SYSCTL, Mode::Apply);
        assert_eq!(
            line(&o.entries[0]),
            "unchanged    sysctl fs.inotify.max_user_instances = 2048  - Inotify instances per user"
        );
    }

    #[test]
    fn skipped_line_and_summary() {
        let mut p = MemoryPrefs::default();
        p.skipped_keys.insert("delay".into(), "not Fedora".into());
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(
            line(&o.entries[0]),
            "skipped      org.gnome.desktop.peripherals.keyboard delay (not Fedora)  - Delay before repeat: 225 ms"
        );
        assert_eq!(
            summary(&o),
            vec!["Done. Changed: 0, unchanged: 0, skipped: 1, errors: 0."]
        );
    }
}
