# Settings

All settings are stored in GSettings (dconf for the current user) and take effect immediately in
GNOME over D-Bus.

## Keyboard (`org.gnome.desktop.peripherals.keyboard`)

| Key | Type | Value | What and why |
|---|---|---|---|
| `repeat` | `b` (bool) | `true` | Keep key repeat enabled. |
| `delay` | `u` (uint32) | `225` | Initial delay before a held key starts repeating, in milliseconds. GNOME's default is 500 ms (too sluggish); 225 ms feels snappy without accidental double-triggers. |
| `repeat-interval` | `u` (uint32) | `25` | Delay between repeated key events, in milliseconds (40 chars/s). Matches macmaster's `KeyRepeat = 1.5` (25 ms); GNOME's default is 30 ms. |

## Verification on Fedora Linux 45 (Workstation Edition, GNOME Wayland), 2026-12

Checked live on the workstation:

- Schema: `org.gnome.desktop.peripherals.keyboard`
- `gsettings range org.gnome.desktop.peripherals.keyboard delay` -> `type u` (uint32, default `500`)
- `gsettings range org.gnome.desktop.peripherals.keyboard repeat-interval` -> `type u` (uint32, default `30`)
- `gsettings range org.gnome.desktop.peripherals.keyboard repeat` -> `type b` (boolean, default `true`)
- Changes via `gsettings set` take effect immediately in the active Wayland session without logging
  out or restarting GNOME Shell.
