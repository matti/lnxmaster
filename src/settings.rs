//! The opinionated settings table. Adding a setting is one line in `SETTINGS`.

use crate::value::Value;
use std::borrow::Cow;

/// What has to happen before a changed setting takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Takes effect at once (GSettings over D-Bus, or live sysctl write to `/proc/sys`).
    Immediate,
    /// Read by each app at launch: relaunch running apps.
    RelaunchApps,
    /// Takes effect on the next login.
    Relogin,
}

/// How a stored value is checked against the desired value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    /// Strict, type-aware equality (`Value::satisfies`).
    Exact,
    /// Same integer type and at least the desired value; higher values are left untouched.
    AtLeast,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub schema: &'static str,
    pub key: &'static str,
    pub value: Value,
    pub matching: Match,
    pub effect: Effect,
    pub description: &'static str,
}

impl Setting {
    /// True when `actual` already satisfies this setting.
    pub fn satisfied_by(&self, actual: &Value) -> bool {
        match (self.matching, actual, &self.value) {
            (Match::AtLeast, Value::Uint(cur), Value::Uint(min)) => cur >= min,
            (Match::AtLeast, Value::Int(cur), Value::Int(min)) => cur >= min,
            _ => actual.satisfies(&self.value),
        }
    }
}

pub const SYSCTL_SCHEMA: &str = "sysctl";

const KEYBOARD_SCHEMA: &str = "org.gnome.desktop.peripherals.keyboard";
const TOUCHPAD_SCHEMA: &str = "org.gnome.desktop.peripherals.touchpad";
const POWER_SCHEMA: &str = "org.gnome.settings-daemon.plugins.power";

const fn keyboard(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: KEYBOARD_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn touchpad(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: TOUCHPAD_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn power(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: POWER_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn sysctl_min(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: SYSCTL_SCHEMA,
        key,
        value,
        matching: Match::AtLeast,
        effect,
        description,
    }
}

use Effect::Immediate;
use Value::{Bool, Str, Uint};

#[rustfmt::skip]
pub const SETTINGS: &[Setting] = &[
    // Keyboard repeat: live in GNOME over dconf/GSettings, no logout needed.
    keyboard("repeat", Bool(true), Immediate, "Key repeat enabled"),
    keyboard("delay", Uint(225), Immediate, "Delay before repeat: 225 ms (GNOME default 500 ms)"),
    keyboard("repeat-interval", Uint(25), Immediate, "Key repeat interval: 25 ms (GNOME default 30 ms)"),

    // Touchpad: modern pads have firmware palm detection; libinput DWT locks touches until lift.
    touchpad("disable-while-typing", Bool(false), Immediate, "Disable touchpad while typing: off (GNOME default true)"),

    // Power: never suspend automatically when idle; suspending is up to the user.
    power("sleep-inactive-ac-type", Str(Cow::Borrowed("nothing")), Immediate, "Disable automatic suspend on AC power"),
    power("sleep-inactive-battery-type", Str(Cow::Borrowed("nothing")), Immediate, "Disable automatic suspend on battery"),

    // Kernel limits: Linux default 128 inotify instances is easily exhausted by terminals, IDEs and agents.
    sysctl_min("fs.inotify.max_user_instances", Uint(1024), Immediate, "Inotify instances per user: at least 1024 (Linux default 128)"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn keys_are_unique_per_schema() {
        let mut seen = HashSet::new();
        for s in SETTINGS {
            assert!(
                seen.insert((s.schema, s.key)),
                "duplicate setting {} {}",
                s.schema,
                s.key
            );
        }
    }

    #[test]
    fn keyboard_repeat_values_match_spec() {
        let get = |k| SETTINGS.iter().find(|s| s.key == k).map(|s| &s.value);
        assert_eq!(get("repeat"), Some(&Bool(true)));
        assert_eq!(get("delay"), Some(&Uint(225)));
        assert_eq!(get("repeat-interval"), Some(&Uint(25)));
    }

    #[test]
    fn touchpad_values_match_spec() {
        let get = |k| {
            SETTINGS
                .iter()
                .find(|s| s.schema == TOUCHPAD_SCHEMA && s.key == k)
                .map(|s| &s.value)
        };
        assert_eq!(get("disable-while-typing"), Some(&Bool(false)));
    }

    #[test]
    fn power_values_match_spec() {
        let get = |k| {
            SETTINGS
                .iter()
                .find(|s| s.schema == POWER_SCHEMA && s.key == k)
                .map(|s| &s.value)
        };
        assert_eq!(
            get("sleep-inactive-ac-type"),
            Some(&Str(Cow::Borrowed("nothing")))
        );
        assert_eq!(
            get("sleep-inactive-battery-type"),
            Some(&Str(Cow::Borrowed("nothing")))
        );
    }

    #[test]
    fn sysctl_values_match_spec() {
        let setting = SETTINGS
            .iter()
            .find(|s| s.schema == SYSCTL_SCHEMA && s.key == "fs.inotify.max_user_instances")
            .expect("inotify setting present");
        assert_eq!(setting.value, Uint(1024));
        assert_eq!(setting.matching, Match::AtLeast);
        assert!(!setting.satisfied_by(&Uint(128)));
        assert!(setting.satisfied_by(&Uint(1024)));
        assert!(setting.satisfied_by(&Uint(2048)));
        assert!(!setting.satisfied_by(&Value::Int(2048)));
    }
}
