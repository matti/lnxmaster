//! Finnish, human-readable output.

use crate::apply::{Entry, Mode, Outcome, Status};
use crate::value::Value;

fn target(e: &Entry) -> String {
    format!("{} {}", e.setting.schema, e.setting.key)
}

/// Shows types only when a change also changes the type.
fn transition(old: Option<&Value>, new: &Value) -> String {
    match old {
        None => format!("ei asetettu -> {new}"),
        Some(old) if old.same_type(new) => format!("{old} -> {new}"),
        Some(old) => format!(
            "{old} ({}) -> {new} ({})",
            old.type_name_fi(),
            new.type_name_fi()
        ),
    }
}

pub fn line(e: &Entry) -> String {
    let desired = &e.setting.value;
    let (label, detail) = match &e.status {
        Status::Unchanged => ("ennallaan", format!("{} = {desired}", target(e))),
        Status::WouldChange => (
            "muuttuisi",
            format!("{}: {}", target(e), transition(e.old.as_ref(), desired)),
        ),
        Status::Changed => (
            "muutettu",
            format!("{}: {}", target(e), transition(e.old.as_ref(), desired)),
        ),
        Status::Failed(err) => ("VIRHE", format!("{}: {err}", target(e))),
    };
    format!("{label:<10} {detail}  - {}", e.setting.description_fi)
}

pub fn summary(o: &Outcome) -> Vec<String> {
    let dry = o.mode == Mode::DryRun;
    let differ = o.count(|s| matches!(s, Status::Changed | Status::WouldChange));
    let same = o.count(|s| *s == Status::Unchanged);
    let failed = o.count(|s| matches!(s, Status::Failed(_)));
    let mut out = vec![if dry {
        format!(
            "Kuivaharjoitus, mitään ei kirjoitettu. Muuttuisi: {differ}, ennallaan: {same}, virheitä: {failed}."
        )
    } else {
        format!("Valmis. Muutettu: {differ}, ennallaan: {same}, virheitä: {failed}.")
    }];
    if o.needs_relogin() {
        out.push(
            "Osa muutoksista tulee voimaan vasta, kun kirjaudut ulos ja takaisin sisään.".into(),
        );
    }
    if o.needs_relaunch() {
        out.push(
            "Jo auki olevat ohjelmat näkevät muutokset vasta, kun ne käynnistetään uudelleen."
                .into(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::apply;
    use crate::prefs::memory::MemoryPrefs;
    use crate::settings::{Effect, Setting};

    const KB: &str = "org.gnome.desktop.peripherals.keyboard";

    const TABLE: &[Setting] = &[Setting {
        schema: KB,
        key: "delay",
        value: Value::Uint(225),
        effect: Effect::Immediate,
        description_fi: "Viive ennen toistoa: 225 ms",
    }];

    #[test]
    fn dry_run_line_and_summary() {
        let mut p = MemoryPrefs::default().with(KB, "delay", Value::Uint(500));
        let o = apply(&mut p, TABLE, Mode::DryRun);
        assert_eq!(
            line(&o.entries[0]),
            "muuttuisi  org.gnome.desktop.peripherals.keyboard delay: 500 -> 225  - Viive ennen toistoa: 225 ms"
        );
        assert_eq!(
            summary(&o),
            vec!["Kuivaharjoitus, mitään ei kirjoitettu. Muuttuisi: 1, ennallaan: 0, virheitä: 0."]
        );
    }

    #[test]
    fn type_change_shows_finnish_type_names() {
        let mut p = MemoryPrefs::default().with(KB, "delay", Value::Int(500));
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(
            line(&o.entries[0]),
            "muutettu   org.gnome.desktop.peripherals.keyboard delay: 500 (kokonaisluku) -> 225 (etumerkitön kokonaisluku)  - Viive ennen toistoa: 225 ms"
        );
    }

    #[test]
    fn unchanged_has_no_notes() {
        let mut p = MemoryPrefs::default().with(KB, "delay", Value::Uint(225));
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(
            line(&o.entries[0]),
            "ennallaan  org.gnome.desktop.peripherals.keyboard delay = 225  - Viive ennen toistoa: 225 ms"
        );
        assert_eq!(
            summary(&o),
            vec!["Valmis. Muutettu: 0, ennallaan: 1, virheitä: 0."]
        );
    }

    #[test]
    fn failed_write_is_formatted_as_virhe() {
        let mut p = MemoryPrefs::default().with(KB, "delay", Value::Uint(500));
        p.failing_keys.insert("delay".into());
        let o = apply(&mut p, TABLE, Mode::Apply);
        assert_eq!(
            line(&o.entries[0]),
            "VIRHE      org.gnome.desktop.peripherals.keyboard delay: simuloitu virhe: delay  - Viive ennen toistoa: 225 ms"
        );
    }
}
