//! The opinionated settings table. Adding a setting is one line in `SETTINGS`.

use crate::value::Value;
use std::borrow::Cow;

/// What has to happen before a changed setting takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// GSettings notifies the running session over D-Bus; takes effect at once.
    Immediate,
    /// Read by each app at launch: relaunch running apps.
    RelaunchApps,
    /// Takes effect on the next login.
    Relogin,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub schema: &'static str,
    pub key: &'static str,
    pub value: Value,
    pub effect: Effect,
    pub description: &'static str,
}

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
}
