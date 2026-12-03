# Adding a setting

Add one line to `SETTINGS` in `src/settings.rs`:

```rust
keyboard("delay", Uint(225), Immediate, "Viive ennen toistoa: 225 ms (GNOMEn oletus 500 ms)"),
```

For another GSettings schema, construct `Setting` directly (or add a small `const fn` helper next
to `keyboard` if several settings share a schema):

```rust
Setting {
    schema: "org.gnome.desktop.interface",
    key: "clock-show-seconds",
    value: Bool(true),
    effect: Immediate,
    description_fi: "Näytä sekunnit kellossa",
},
```

Fields:

- `schema`: GSettings schema ID (for example `org.gnome.desktop.peripherals.keyboard`).
- `key`: key name inside that schema.
- `value`: `Bool`, `Int`, `Uint`, `Float` or `Str(Cow::Borrowed("..."))`. Use the exact schema
  type; check with `gsettings range <schema> <key>` and `gsettings get <schema> <key>`.
- `effect`: what makes it take effect.
  - `Immediate`: GNOME picks up the GSettings change live over D-Bus.
  - `RelaunchApps`: read by each app at launch. Summary notes that running apps need a relaunch.
  - `Relogin`: read at session start. Summary asks the user to log out and back in.
- `description_fi`: short Finnish description shown on every output line.

Then document the setting in `docs/settings.md` (what it does and why) and run the test gate.
