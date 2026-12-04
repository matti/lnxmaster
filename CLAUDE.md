# lnxmaster

- Rust CLI, edition 2024. `lnxmaster` applies built-in GNOME/Linux desktop settings; `-n/--dry-run` writes nothing.
- NEVER run `lnxmaster` without `--dry-run` on a dev machine: it changes live settings.
- Tests must never touch the user's real dconf database, `/proc/sys`, or `/etc/sysctl.d`; integration tests use `GSettings::with_keyfile_dir` (`GSETTINGS_BACKEND=keyfile`) and `Sysctl::with_dirs` in temp directories only.
- Zero config: no config files, no prompts, settings live in `src/settings.rs` (`SETTINGS`, one line each).
- Prefs via `gsettings` CLI (`src/prefs/gsettings.rs`) and Linux `/proc/sys` + `/etc/sysctl.d/99-lnxmaster.conf` (`src/prefs/sysctl.rs`, using `sudo` only when a sysctl write needs root) so release binaries can be statically linked with musl and work across Linux distros without `libgio` / `glibc` ABI coupling. Each write is read back to verify it took effect.
- Comparison via `Value::satisfies`: strict and type-aware (`Int(225)` does not satisfy `Uint(225)`, `Int(0)` does not satisfy `Bool(false)`).
- User-facing output in English. No em/en dashes anywhere.
- Gate: `cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test`.
- Layout: `src/settings.rs` table, `src/apply.rs` diff/apply, `src/gvariant.rs` GVariant parser/formatter, `src/prefs/` backend trait + real + fake, `src/report.rs` output.
- Release: push tag `v*`; CI builds static musl binaries for `x86_64` and `aarch64`, `install.sh` fetches latest release. See `docs/distribution.md`.
- Docs: `docs/README.md` (usage), `docs/settings.md` (what and why, Fedora 45 GNOME verification), `docs/adding-a-setting.md`, `docs/distribution.md`, `docs/alternatives.md`.
