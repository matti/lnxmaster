# Adding a setting

Add one line to `SETTINGS` in `src/settings.rs`:

```rust
keyboard("delay", Uint(225), Immediate, "Delay before repeat: 225 ms (GNOME default 500 ms)"),
```

For another GSettings schema, construct `Setting` directly (or add a small `const fn` helper next
to `keyboard` if several settings share a schema):

```rust
Setting {
    schema: "org.gnome.desktop.interface",
    key: "clock-show-seconds",
    value: Bool(true),
    matching: Match::Exact,
    effect: Immediate,
    description: "Show seconds in clock",
},
```

For a Linux kernel `sysctl` parameter (persisted to `/etc/sysctl.d/99-lnxmaster.conf` and applied live
to `/proc/sys`), use `sysctl_min(...)` (with `Match::AtLeast` so higher limits are not lowered) or
set `schema: SYSCTL_SCHEMA`.

Fields:

- `schema`: GSettings schema ID (for example `org.gnome.desktop.peripherals.keyboard`),
  `SYSCTL_SCHEMA` (`"sysctl"`) for a kernel parameter, `MODPROBE_SCHEMA` (`"modprobe"`) for
  kernel module parameters in `/etc/modprobe.d/99-lnxmaster.conf` and `/sys/module`,
  `SYSTEMD_SCHEMA` (`"systemd"`) for systemd
  drop-ins, `VCONSOLE_SCHEMA` (`"vconsole"`) for `/etc/vconsole.conf`, `PAM_SCHEMA` (`"pam"`) for `/etc/pam.d/sudo`, `GROUPS_SCHEMA` (`"groups"`)
  for supplementary user groups in `/etc/group`, `UDEV_SCHEMA` (`"udev"`)
  for hardware-gated udev rules, `FIREWALL_SCHEMA` (`"firewall"`) for `firewalld`,
  `FLATPAK_SCHEMA` (`"flatpak"`) for Flatpak remotes, `FEDORA_CODECS_SCHEMA` (`"fedora-codecs"`)
  for Fedora multimedia codecs, `LOCAL_MAIL_SCHEMA` (`"local-mail"`) for local Unix mail,
  `VIEWER_3D_SCHEMA` (`"3d-viewer"`) for 3D model viewers, `FIREFOX_SCHEMA` (`"firefox"`) for Firefox profile themes, or
  `STARTUP_SCHEMA` (`"startup"`) for login autostart apps and workspace placement.
- `key`: key name inside that schema (or dotted sysctl key such as `fs.inotify.max_user_instances`).
- `value`: `Bool`, `Int`, `Uint`, `Float`, `Str(Cow::Borrowed("..."))`, or
  `StrArray(Cow::Borrowed(&[...]))`. Use the exact schema type; check with
  `gsettings range <schema> <key>` and `gsettings get <schema> <key>`.
- `matching`: `Match::Exact` (strict equality) or `Match::AtLeast` (integer minimum; higher values
  stay unchanged).
- `effect`: what makes it take effect.
  - `Immediate`: GNOME picks up the GSettings change live over D-Bus.
  - `RelaunchApps`: read by each app at launch. Summary notes that running apps need a relaunch.
  - `Relogin`: read at session start. Summary asks the user to log out and back in.
- `description`: short English description shown on every output line.

Then document the setting in `docs/settings.md` (what it does and why) and run the test gate.
