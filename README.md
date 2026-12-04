# lnxmaster

One command that configures a fresh Linux desktop (GNOME): fast key repeat, responsive touchpad,
no automatic suspend, and higher inotify limits, with no config file and no questions. The Linux
counterpart to [macmaster](https://github.com/matti/macmaster).

```sh
curl -fsSL https://raw.githubusercontent.com/matti/lnxmaster/main/install.sh | sh
```

This installs `lnxmaster` to `~/.local/bin` and runs it. Afterwards, run `lnxmaster` again any time
(it is idempotent) or `lnxmaster --dry-run` to see what would change. Changes take effect
immediately.

Details: [docs/README.md](docs/README.md), the setting list: [docs/settings.md](docs/settings.md).
