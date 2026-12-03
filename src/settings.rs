//! The opinionated settings table. Adding a setting is one line in `SETTINGS`.

use crate::value::Value;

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
    pub description_fi: &'static str,
}

const KEYBOARD_SCHEMA: &str = "org.gnome.desktop.peripherals.keyboard";

const fn keyboard(
    key: &'static str,
    value: Value,
    effect: Effect,
    description_fi: &'static str,
) -> Setting {
    Setting {
        schema: KEYBOARD_SCHEMA,
        key,
        value,
        effect,
        description_fi,
    }
}

use Effect::Immediate;
use Value::{Bool, Uint};

#[rustfmt::skip]
pub const SETTINGS: &[Setting] = &[
    // Keyboard repeat: live in GNOME over dconf/GSettings, no logout needed.
    keyboard("repeat", Bool(true), Immediate, "Näppäintoisto päällä"),
    keyboard("delay", Uint(225), Immediate, "Viive ennen toistoa: 225 ms (GNOMEn oletus 500 ms)"),
    keyboard("repeat-interval", Uint(25), Immediate, "Näppäimen toistoväli: 25 ms (GNOMEn oletus 30 ms)"),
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
}
