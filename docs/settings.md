# Settings

Desktop settings are stored in GSettings (dconf for the current user) and take effect immediately in
GNOME over D-Bus. Kernel settings (`sysctl`) are applied live to `/proc/sys` and persisted in
`/etc/sysctl.d/99-lnxmaster.conf` (using `sudo` only when a value needs to change).

## Keyboard (`org.gnome.desktop.peripherals.keyboard`)

| Key | Type | Value | What and why |
|---|---|---|---|
| `repeat` | `b` (bool) | `true` | Keep key repeat enabled. |
| `delay` | `u` (uint32) | `225` | Initial delay before a held key starts repeating, in milliseconds. GNOME's default is 500 ms (too sluggish); 225 ms feels snappy without accidental double-triggers. |
| `repeat-interval` | `u` (uint32) | `25` | Delay between repeated key events, in milliseconds (40 chars/s). Matches macmaster's `KeyRepeat = 1.5` (25 ms); GNOME's default is 30 ms. |

## Touchpad (`org.gnome.desktop.peripherals.touchpad`)

| Key | Type | Value | What and why |
|---|---|---|---|
| `disable-while-typing` | `b` (bool) | `false` | Turn off libinput's disable-while-typing lockout (GNOME default `true`, 500 ms timeout). When enabled, any touch starting even 1 ms before the timeout expires is tagged as a palm and ignored permanently until the finger is lifted and placed down again. Modern touchpads (such as Sensel haptic pads) report firmware palm detection (`MT_TOOL_PALM`), and libinput keeps edge-zone palm detection active on its own. |

## Power (`org.gnome.settings-daemon.plugins.power`)

| Key | Type | Value | What and why |
|---|---|---|---|
| `sleep-inactive-ac-type` | `s` (enum) | `'nothing'` | Never suspend automatically when idle on AC power (GNOME default `'suspend'` after 15 min). Suspending is left to the user. |
| `sleep-inactive-battery-type` | `s` (enum) | `'nothing'` | Never suspend automatically when idle on battery (GNOME default `'suspend'` after 15 min). Suspending is left to the user (e.g. closing the lid or pressing the power button). |

## Kernel (`sysctl`)

| Key | Type | Value | What and why |
|---|---|---|---|
| `fs.inotify.max_user_instances` | `u` (uint64) | `>= 1024` | Maximum inotify instances per user (Linux kernel default `128`). Modern desktops running terminals, IDEs, file watchers and agents easily exceed 128 instances and fail with `Too many open files (os error 24)`. Higher values already configured on the system are left untouched. Persisted in `/etc/sysctl.d/99-lnxmaster.conf` and applied live to `/proc/sys/fs/inotify/max_user_instances`. |

## Verification on Fedora Linux 45 (Workstation Edition, GNOME Wayland), 2026-12

Checked live on the workstation:

- Schema: `org.gnome.desktop.peripherals.keyboard`
  - `gsettings range org.gnome.desktop.peripherals.keyboard delay` -> `type u` (uint32, default `500`)
  - `gsettings range org.gnome.desktop.peripherals.keyboard repeat-interval` -> `type u` (uint32, default `30`)
  - `gsettings range org.gnome.desktop.peripherals.keyboard repeat` -> `type b` (boolean, default `true`)
- Schema: `org.gnome.desktop.peripherals.touchpad`
  - `gsettings range org.gnome.desktop.peripherals.touchpad disable-while-typing` -> `type b` (boolean, default `true`)
- Schema: `org.gnome.settings-daemon.plugins.power`
  - `gsettings range org.gnome.settings-daemon.plugins.power sleep-inactive-ac-type` -> `enum` (`'blank'`, `'suspend'`, `'shutdown'`, `'hibernate'`, `'interactive'`, `'nothing'`, `'logout'`)
  - `gsettings range org.gnome.settings-daemon.plugins.power sleep-inactive-battery-type` -> `enum` (same values)
- Changes via `gsettings set` take effect immediately in the active Wayland session without logging
  out or restarting GNOME Shell.
