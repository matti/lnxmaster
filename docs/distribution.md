# Getting lnxmaster onto a fresh Linux desktop

A fresh Linux machine has no Rust toolchain, so users install a prebuilt static binary:

```sh
curl -fsSL https://raw.githubusercontent.com/matti/lnxmaster/main/install.sh | sh
```

`install.sh` detects `x86_64` or `aarch64`, downloads the matching static binary and its SHA-256
file from the latest GitHub release, verifies the checksum with `sha256sum`, installs to
`~/.local/bin/lnxmaster` (no sudo), adds that directory to `PATH` in `~/.profile` if missing, and
runs `lnxmaster` with any arguments passed (`| sh -s -- --dry-run`).

## Why static musl binaries + `gsettings` CLI

Linking dynamically against `libgio-2.0` would couple release binaries to both the build runner's
`glibc` version and the target system's GLib shared libraries. Calling the `gsettings` CLI from a
statically linked musl binary means:

- Zero shared library dependencies (`ldd` reports a static executable).
- One `x86_64` binary and one `aarch64` binary run across Fedora, Ubuntu, Debian, Arch, NixOS and
  immutable desktops (Silverblue/Bazzite) alike.
- `gsettings` is shipped by `glib2` / `libglib2.0-bin` on every GNOME desktop.

## Releasing

`.github/workflows/ci.yml` runs fmt, clippy, unit and integration tests, and `shellcheck` on every
push. On a `v*` tag it builds static musl binaries for `x86_64-unknown-linux-musl` and
`aarch64-unknown-linux-musl` and attaches them along with `.sha256` files to a GitHub release.

```sh
# bump version in Cargo.toml, commit, then:
git tag v0.x.y && git push origin main v0.x.y
```

## Developer machine

```sh
cargo install --path .
```
