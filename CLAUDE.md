# lnxmaster

- Rust CLI, edition 2024. `lnxmaster` applies built-in GNOME/Linux desktop settings; `-n/--dry-run` writes nothing.
- NEVER run `lnxmaster` without `--dry-run` on a dev machine: it changes live settings.
- Tests must never touch the user's real dconf database, `~/.config/autostart`, GNOME Shell extensions, `/proc/sys`, `/etc/sysctl.d`, `/etc/systemd`, `/etc/vconsole.conf`, `/etc/udev`, `firewalld`, Flatpak remotes, or system RPM/DNF packages; integration tests use `GSettings::with_keyfile_dir` (`GSETTINGS_BACKEND=keyfile`), `Sysctl::with_dirs`, `Systemd::with_test_env`, `Vconsole::with_test_env`, `Udev::with_test_env`, `Firewall::with_bins`, `Flatpak::with_bin`, `FedoraCodecs::with_test_env`, and `Startup::with_test_env` in temp directories only.
- Zero config: no config files, no prompts, settings live in `src/settings.rs` (`SETTINGS`, one line each).
- Prefs via `gsettings` CLI (`src/prefs/gsettings.rs`), XDG autostart + embedded GNOME Shell extension (`src/prefs/startup.rs`, `gnome-extension/`), Linux `/proc/sys` + `/etc/sysctl.d/99-lnxmaster.conf` (`src/prefs/sysctl.rs`), systemd drop-ins (`src/prefs/systemd.rs`), virtual console config `/etc/vconsole.conf` (`src/prefs/vconsole.rs`), hardware-gated udev rules (`src/prefs/udev.rs`), `firewalld` (`src/prefs/firewall.rs`), `flatpak` CLI (`src/prefs/flatpak.rs`), and Fedora `rpm`/`dnf` (`src/prefs/fedora_codecs.rs`, using `sudo` only when a write needs root) so release binaries can be statically linked with musl and work across Linux distros without `libgio` / `glibc` ABI coupling. Each write is read back to verify it took effect. Non-applicable settings (such as Fedora codecs on Ubuntu, AMD VA-API on Intel, Sensel I2C rules on non-Sensel machines, or uninstalled startup apps) are reported as `skipped`.
- Comparison via `Value::satisfies`: strict and type-aware (`Int(225)` does not satisfy `Uint(225)`, `Int(0)` does not satisfy `Bool(false)`).
- User-facing output in English. No em/en dashes anywhere.
- Gate: `cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test`.
- Layout: `src/settings.rs` table, `src/apply.rs` diff/apply, `src/gvariant.rs` GVariant parser/formatter, `src/prefs/` backend trait + real + fake, `src/report.rs` output.
- Release: push tag `v*`; CI builds static musl binaries for `x86_64` and `aarch64`, `install.sh` fetches latest release. See `docs/distribution.md`.
- Docs: `docs/README.md` (usage), `docs/settings.md` (what and why, Fedora 45 GNOME verification), `docs/adding-a-setting.md`, `docs/distribution.md`, `docs/alternatives.md`.
