//! Diff the settings table against the backend and (unless dry-run) write the difference.

use crate::error::{Error, Result};
use crate::prefs::Prefs;
use crate::settings::{Effect, Setting};
use crate::value::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Apply,
    DryRun,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Unchanged,
    /// Setting does not apply to this system (for example a different OS or GPU vendor).
    Skipped(String),
    /// Dry-run: differs, nothing written.
    WouldChange,
    Changed,
    Failed(Error),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry<'a> {
    pub setting: &'a Setting,
    /// Value before lnxmaster ran; `None` if not set.
    pub old: Option<Value>,
    pub status: Status,
}

impl Entry<'_> {
    /// Differs from the desired value (changed, or would change in a dry-run).
    pub fn differs(&self) -> bool {
        matches!(self.status, Status::Changed | Status::WouldChange)
    }
}

#[derive(Debug)]
pub struct Outcome<'a> {
    pub mode: Mode,
    pub entries: Vec<Entry<'a>>,
}

impl Outcome<'_> {
    pub fn count(&self, pred: impl Fn(&Status) -> bool) -> usize {
        self.entries.iter().filter(|e| pred(&e.status)).count()
    }

    pub fn has_failures(&self) -> bool {
        self.count(|s| matches!(s, Status::Failed(_))) > 0
    }

    /// True if a setting read at app launch differs: running apps need a relaunch.
    pub fn needs_relaunch(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.differs() && e.setting.effect == Effect::RelaunchApps)
    }

    /// True if a setting requiring a fresh login differs.
    pub fn needs_relogin(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.differs() && e.setting.effect == Effect::Relogin)
    }

    /// True if a setting requiring a reboot differs.
    pub fn needs_reboot(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.differs() && e.setting.effect == Effect::Reboot)
    }
}

fn reconcile(
    read: Result<Option<Value>>,
    setting: &Setting,
    mode: Mode,
    write: impl FnOnce() -> Result<()>,
) -> (Option<Value>, Status) {
    match read {
        Err(err) => (None, Status::Failed(err)),
        Ok(old) if old.as_ref().is_some_and(|v| setting.satisfied_by(v)) => {
            (old, Status::Unchanged)
        }
        Ok(old) if mode == Mode::DryRun => (old, Status::WouldChange),
        Ok(old) => match write() {
            Ok(()) => (old, Status::Changed),
            Err(err) => (old, Status::Failed(err)),
        },
    }
}

pub fn apply<'a>(prefs: &mut impl Prefs, settings: &'a [Setting], mode: Mode) -> Outcome<'a> {
    let entries = settings
        .iter()
        .map(|setting| {
            let (schema, key, desired) = (setting.schema, setting.key, &setting.value);
            if let Some(reason) = prefs.skip_reason(schema, key) {
                return Entry {
                    setting,
                    old: None,
                    status: Status::Skipped(reason),
                };
            }
            let (old, status) = reconcile(prefs.read(schema, key), setting, mode, || {
                prefs.write(schema, key, desired)
            });
            Entry {
                setting,
                old,
                status,
            }
        })
        .collect();

    Outcome { mode, entries }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::memory::MemoryPrefs;
    use crate::settings::Effect::{Immediate, RelaunchApps, Relogin};
    use crate::settings::Match;
    use Value::{Bool, Int, Uint};

    const KB: &str = "org.gnome.desktop.peripherals.keyboard";
    const IFACE: &str = "org.gnome.desktop.interface";

    const TABLE: &[Setting] = &[
        Setting {
            schema: KB,
            key: "repeat",
            value: Bool(true),
            matching: Match::Exact,
            effect: Immediate,
            description: "a",
        },
        Setting {
            schema: KB,
            key: "delay",
            value: Uint(225),
            matching: Match::Exact,
            effect: Immediate,
            description: "b",
        },
        Setting {
            schema: IFACE,
            key: "flag",
            value: Bool(false),
            matching: Match::Exact,
            effect: RelaunchApps,
            description: "c",
        },
        Setting {
            schema: IFACE,
            key: "session-opt",
            value: Int(1),
            matching: Match::Exact,
            effect: Relogin,
            description: "d",
        },
    ];

    fn all_set() -> MemoryPrefs {
        MemoryPrefs::default()
            .with(KB, "repeat", Bool(true))
            .with(KB, "delay", Uint(225))
            .with(IFACE, "flag", Bool(false))
            .with(IFACE, "session-opt", Int(1))
    }

    #[test]
    fn unchanged_writes_nothing() {
        let mut p = all_set();
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(o.entries.len(), 4);
        assert!(o.entries.iter().all(|e| e.status == Status::Unchanged));
        assert_eq!(p.writes, 0);
        assert!(!o.needs_relaunch() && !o.needs_relogin() && !o.has_failures());
    }

    #[test]
    fn changed_values_are_written() {
        let mut p = all_set()
            .with(KB, "delay", Uint(500))
            .with(IFACE, "flag", Bool(true));
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(o.entries[0].status, Status::Unchanged);
        assert_eq!(o.entries[1].status, Status::Changed);
        assert_eq!(o.entries[1].old, Some(Uint(500)));
        assert_eq!(o.entries[2].status, Status::Changed);
        assert_eq!(o.entries[3].status, Status::Unchanged);
        assert_eq!(p.get(KB, "delay"), Some(&Uint(225)));
        assert_eq!(p.get(IFACE, "flag"), Some(&Bool(false)));
        assert_eq!(p.writes, 2);
        assert!(o.needs_relaunch());
        assert!(!o.needs_relogin());
    }

    #[test]
    fn missing_key_is_a_change() {
        let mut p = MemoryPrefs::default();
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert!(
            o.entries
                .iter()
                .all(|e| e.old.is_none() && e.status == Status::Changed)
        );
        assert_eq!(p.writes, 4);
        assert!(o.needs_relaunch());
        assert!(o.needs_relogin());
    }

    #[test]
    fn type_mismatch_is_changed() {
        let mut p = all_set().with(KB, "delay", Int(225));
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(o.entries[1].status, Status::Changed);
        assert_eq!(p.get(KB, "delay"), Some(&Uint(225)));
    }

    #[test]
    fn dry_run_writes_nothing() {
        let mut p = all_set().with(KB, "delay", Uint(500));
        let before = p.values.clone();
        let o = apply(&mut p, TABLE, Mode::DryRun);
        assert_eq!(o.entries[1].status, Status::WouldChange);
        assert_eq!(p.values, before);
        assert_eq!(p.writes, 0);
    }

    #[test]
    fn write_and_read_failures_are_reported_and_others_continue() {
        let mut p = MemoryPrefs::default();
        p.failing_keys.insert("delay".into());
        p.failing_reads.insert("flag".into());
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(o.entries[0].status, Status::Changed);
        assert!(matches!(o.entries[1].status, Status::Failed(_)));
        assert!(matches!(o.entries[2].status, Status::Failed(_)));
        assert_eq!(o.entries[3].status, Status::Changed);
        assert!(o.has_failures());
    }

    #[test]
    fn at_least_leaves_higher_values_unchanged() {
        const MIN_TABLE: &[Setting] = &[Setting {
            schema: "sysctl",
            key: "fs.inotify.max_user_instances",
            value: Uint(1024),
            matching: Match::AtLeast,
            effect: Immediate,
            description: "min",
        }];

        let mut higher =
            MemoryPrefs::default().with("sysctl", "fs.inotify.max_user_instances", Uint(2048));
        let o = apply(&mut higher, MIN_TABLE, Mode::Apply);
        assert_eq!(o.entries[0].status, Status::Unchanged);
        assert_eq!(o.entries[0].old, Some(Uint(2048)));
        assert_eq!(higher.writes, 0);

        let mut lower =
            MemoryPrefs::default().with("sysctl", "fs.inotify.max_user_instances", Uint(128));
        let o = apply(&mut lower, MIN_TABLE, Mode::Apply);
        assert_eq!(o.entries[0].status, Status::Changed);
        assert_eq!(
            lower.get("sysctl", "fs.inotify.max_user_instances"),
            Some(&Uint(1024))
        );
        assert_eq!(lower.writes, 1);
    }

    #[test]
    fn skipped_settings_are_reported_and_not_written() {
        let mut p = all_set();
        p.skipped_keys
            .insert("delay".into(), "not applicable".into());
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(
            o.entries[1].status,
            Status::Skipped("not applicable".into())
        );
        assert_eq!(o.entries[1].old, None);
        assert!(!o.entries[1].differs());
        assert!(!o.has_failures());
        assert_eq!(p.writes, 0);
    }
}
