# lnxmaster

One command that configures a Linux desktop (GNOME) the way we like it. No config file, no
questions.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/matti/lnxmaster/main/install.sh | sh
```

See `distribution.md` for what the installer does and how releases are built.

## Usage

```sh
lnxmaster            # apply every setting for the current user
lnxmaster --dry-run  # (-n) show what would change, write nothing
lnxmaster --help
```

Running it again is safe: settings already in place are reported as `ennallaan`.

## Output

One line per setting, in Finnish:

```
ennallaan  org.gnome.desktop.peripherals.keyboard repeat = tosi  - Näppäintoisto päällä
muutettu   org.gnome.desktop.peripherals.keyboard delay: 500 -> 225  - Viive ennen toistoa: 225 ms (GNOMEn oletus 500 ms)
muuttuisi  org.gnome.desktop.peripherals.keyboard repeat-interval: 30 -> 25  - Näppäimen toistoväli: 25 ms (GNOMEn oletus 30 ms)
VIRHE      <schema> <key>: <reason>  - <description>
```

Types are shown only when a change also changes the stored type. After the lines comes a summary
and any notes that apply (such as relaunching open apps or logging out and back in if a future
setting requires it).

## Exit status

- `0`: everything applied (or dry-run finished).
- `1`: at least one read or write failed.

## How it works

- Settings are a static table in `src/settings.rs` (see `adding-a-setting.md`).
- Each value is read with `gsettings get <schema> <key>`, parsed from GVariant text format
  (`src/gvariant.rs`), compared with `Value::satisfies`, and written with
  `gsettings set <schema> <key> <value>` only if it differs.
- Each write is read back to catch silently rejected writes (for example dconf system locks).
- GSettings persists changes to dconf and notifies GNOME Shell / Mutter immediately over D-Bus, so
  keyboard repeat changes apply live without logging out.

## Development

```sh
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
cargo install --path .
```

Unit tests run against an in-memory fake (`src/prefs/memory.rs`). The integration test
(`tests/gsettings_backend.rs`) runs against real `gsettings` using `GSETTINGS_BACKEND=keyfile` in a
throwaway temp directory and cleans it up afterwards. No test touches the user's real dconf database.
