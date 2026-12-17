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
| `disable-while-typing` | `b` (bool) | `true` | Enable libinput's disable-while-typing palm rejection (GNOME default `true`). Touchpads that omit contact size/pressure axes (such as the ThinkPad X1 Carbon Gen 14 Sensel haptic pad, which only reports `ABS_MT_TOOL_TYPE`) cannot reject light resting palm or thumb brushes while typing via size/pressure thresholds alone. |
| `disable-while-typing-timeout` | `u` (uint32) | `150` | Timeout in milliseconds before the touchpad re-enables after typing stops (GNOME default `500`, range `100..5000`). 150 ms covers typing palm brushes without feeling sluggish when reaching for the pad. Skipped on older GNOME schemas that lack this key. |

## Sound (`org.gnome.desktop.sound`)

| Key | Type | Value | What and why |
|---|---|---|---|
| `event-sounds` | `b` (bool) | `false` | Disable desktop event feedback sounds (GNOME default `true`), silencing `MetaSoundPlayer` feedback such as the Quick Settings volume slider pop. |

## Media keys (`org.gnome.settings-daemon.plugins.media-keys`)

`gsd-media-keys` ignores `event-sounds` and unconditionally plays `audio-volume-change` via `libcanberra` for the standard `volume-*-static` bindings. Clearing `volume-*-static` before assigning the keys to `volume-*-quiet-static` keeps all volume shortcuts active with zero pop sound.

| Key | Type | Value | What and why |
|---|---|---|---|
| `volume-up-static` | `as` (string array) | `@as []` | Clear noisy default volume-up static keybindings before rebinding to quiet mode. |
| `volume-down-static` | `as` (string array) | `@as []` | Clear noisy default volume-down static keybindings before rebinding to quiet mode. |
| `volume-mute-static` | `as` (string array) | `@as []` | Clear noisy default volume-mute static keybindings before rebinding to quiet mode. |
| `volume-up-quiet-static` | `as` (string array) | `['XF86AudioRaiseVolume', '<Ctrl>XF86AudioRaiseVolume', '<Alt>XF86AudioRaiseVolume', '<Alt><Ctrl>XF86AudioRaiseVolume']` | Bind volume-up keys to quiet mode (no audio feedback). |
| `volume-down-quiet-static` | `as` (string array) | `['XF86AudioLowerVolume', '<Ctrl>XF86AudioLowerVolume', '<Alt>XF86AudioLowerVolume', '<Alt><Ctrl>XF86AudioLowerVolume']` | Bind volume-down keys to quiet mode (no audio feedback). |
| `volume-mute-quiet-static` | `as` (string array) | `['XF86AudioMute', '<Alt>XF86AudioMute']` | Bind volume-mute keys to quiet mode (no audio feedback). |

## Power (`org.gnome.settings-daemon.plugins.power`)

| Key | Type | Value | What and why |
|---|---|---|---|
| `sleep-inactive-ac-type` | `s` (enum) | `'nothing'` | Never suspend automatically when idle on AC power (GNOME default `'suspend'` after 15 min). Suspending is left to the user. |
| `sleep-inactive-battery-type` | `s` (enum) | `'nothing'` | Never suspend automatically when idle on battery (GNOME default `'suspend'` after 15 min). Suspending is left to the user (e.g. closing the lid or pressing the power button). |

## LocalSearch / Tracker3 (`org.freedesktop.Tracker3.Miner.Files`)

Fedora 45 defaults `index-recursive-directories` to `['$HOME']`, causing `localsearch-3` to crawl and index multi-million-file archives (such as `~/Migration`) and code repositories, burning CPU, RAM, and kernel dentry/inode slab caches. Disabling it stops background filesystem indexing while keeping app search, GNOME Settings search, and direct Nautilus folder search working.

| Key | Type | Value | What and why |
|---|---|---|---|
| `index-recursive-directories` | `as` (string array) | `@as []` | Disable recursive LocalSearch/Tracker file indexing (Fedora default `['$HOME']`). |
| `index-single-directories` | `as` (string array) | `@as []` | Disable non-recursive LocalSearch/Tracker file indexing. |
| `enable-monitors` | `b` (bool) | `false` | Disable LocalSearch/Tracker inotify directory monitors (default `true`). |
| `crawling-interval` | `i` (int32) | `-2` | Disable LocalSearch/Tracker crawling (`-2` disables crawling; range `-2..365`, default `-1`). |

## Workspaces (`org.gnome.mutter`, `org.gnome.desktop.wm.preferences`)

| Key | Type | Value | What and why |
|---|---|---|---|
| `org.gnome.mutter` `dynamic-workspaces` | `b` (bool) | `false` | Use fixed workspaces instead of dynamic workspaces so startup apps always have dedicated workspaces available at login. Skipped if GNOME Mutter schema is not installed. |
| `org.gnome.desktop.wm.preferences` `num-workspaces` | `i` (int32) | `>= 4` | Ensure at least 4 fixed workspaces exist (higher counts already configured by the user are left untouched). |

## Startup apps (`startup`)

Launches installed desktop apps at login via `~/.config/autostart/*.desktop` and places each app's initial window onto its assigned workspace once during login (within a 90-second login window) using an embedded GNOME Shell extension (`lnxmaster@matti.github.io` in `~/.local/share/gnome-shell/extensions/`). Visible unmanaged `~/.config/autostart/*.desktop` entries (without `X-Lnxmaster-Workspace` and without background flags like `--hidden` or `--silent`) default to workspace 2 at login, and non-workspace-1 apps use a 20-second startup settle window so Electron splash-to-main transitions stay on workspace 2. For apps moved to inactive workspaces, the extension keeps a temporary imperceptible 1x1 `Clutter.Clone` for up to 15 seconds (removed early if you visit that workspace) so Mutter keeps them unsuspended long enough to render their startup UI into Overview thumbnails without ongoing battery impact. After initial login placement, new windows open normally on the active workspace. Missing apps are skipped automatically; the extension is skipped if GNOME Shell is not installed.

| Key | Type | Value | What and why |
|---|---|---|---|
| `kukka` | `u` (uint64) | `1` | Autostart kukka (`dev.kukka.Kukka`) and place it on workspace 1 at login. |
| `telegram` | `u` (uint64) | `2` | Autostart Telegram (`org.telegram.desktop`) and place it on workspace 2 at login. |
| `whatsapp` | `u` (uint64) | `2` | Autostart WhatsApp via Karere (`io.github.tobagin.karere`) and place it on workspace 2 at login. |
| `slack` | `u` (uint64) | `2` | Autostart Slack (`com.slack.Slack`) and place it on workspace 2 at login. |
| `vesktop` | `u` (uint64) | `2` | Autostart Vesktop (`dev.vencord.Vesktop`) and place it on workspace 2 at login. |
| `shotteri` | `b` (bool) | `true` | Autostart Shotteri (`software.finerthings.Shotteri`) hidden in the background (`--hidden`) so capture shortcuts trigger instantaneously without cold GTK startup. |
| `workspace-extension` | `b` (bool) | `true` | Install and enable `lnxmaster@matti.github.io` in GNOME Shell so autostart entries with `X-Lnxmaster-Workspace` are placed onto their workspaces at login (takes effect on next login on Wayland), slow ACPI brightness key repeats are smoothly accelerated to match fast keyboard repeat speed, any window can be pinned from its titlebar context menu (`Summon with Double F11`) to summon it to the current workspace and focus via D-Bus, and GNOME Shell's `WindowAttentionHandler` (`window-demands-attention` / `window-marked-urgent`) is disconnected to suppress spurious `"<Window> is ready"` notifications (such as Karere/CEF background reloads or `wl-clipboard`) without stealing focus or affecting real app notifications. |

## Display (`display`)

Uses `gdbus` to query and apply monitor modes via `org.gnome.Mutter.DisplayConfig` (persisted to `~/.config/monitors.xml`). Skipped automatically when `DisplayConfig` is unavailable or no connected monitor advertises a VRR mode.

| Key | Type | Value | What and why |
|---|---|---|---|
| `variable-refresh-rate` | `b` (bool) | `true` | Enable Variable Refresh Rate (VRR) on connected VRR-capable displays (such as 120 Hz OLED laptop panels) for smoother motion and lower idle refresh power without touching non-VRR monitors. |

## Kernel (`sysctl`)

| Key | Type | Value | What and why |
|---|---|---|---|
| `fs.inotify.max_user_instances` | `u` (uint64) | `>= 1024` | Maximum inotify instances per user (Linux kernel default `128`). Modern desktops running terminals, IDEs, file watchers and agents easily exceed 128 instances and fail with `Too many open files (os error 24)`. Higher values already configured on the system are left untouched. Persisted in `/etc/sysctl.d/99-lnxmaster.conf` and applied live to `/proc/sys/fs/inotify/max_user_instances`. |
| `kernel.sysrq` | `u` (uint64) | `244` | SysRq bitmask enabling emergency `REISUB` recovery (`sync`, `remount-ro`, `reboot`/`poweroff`, and `kill` signals; Fedora default is `16`, sync only) in case a kernel driver deadlocks. |
| `kernel.panic_on_oops` | `u` (uint64) | `1` | Trigger a kernel panic immediately on oops (`1` instead of default `0`) so `efi_pstore` flushes the stack trace before the system continues in a corrupted state. |
| `kernel.hardlockup_panic` | `u` (uint64) | `1` | Trigger a kernel panic on NMI hard lockup (`1` instead of default `0`) so `efi_pstore` captures a stack trace instead of hanging silently. |
| `kernel.panic` | `u` (uint64) | `10` | Automatically reboot 10 seconds after a kernel panic once `efi_pstore` has flushed the crash log (`0` hangs forever after panic). |
| `vm.page-cluster` | `u` (uint64) | `0` | Disable swap readahead (`0` pages instead of kernel default `3`, 8 pages). Zram lives in RAM so readahead wastes CPU decompressing unrelated swap pages and adds page-fault latency spikes. |
| `vm.watermark_boost_factor` | `u` (uint64) | `0` | Disable `kswapd` watermark boosting (kernel default `15000`) to prevent sudden memory-reclaim bursts from stalling interactive desktop rendering. |
| `vm.watermark_scale_factor` | `u` (uint64) | `100` | Keep ~1% RAM free headroom (kernel default `10`, ~0.1%) so `kswapd` and `kcompactd` reclaim in the background without pushing the `high` watermark above 2 GiB (which at `300` with `262144` `min_free_kbytes` tripped `kswapd` `MAX_RECLAIM_RETRIES`). |
| `vm.min_free_kbytes` | `u` (uint64) | `131072` | Reserve 128 MiB free RAM for atomic and Intel `xe`/TTM allocations without starving `kswapd` headroom. |
| `vm.vfs_cache_pressure` | `u` (uint64) | `200` | Reclaim dentry/inode slab caches aggressively (`200` instead of default `100`) to curb Btrfs metadata slab growth and memory fragmentation during heavy file transfers. |
| `vm.compaction_proactiveness` | `u` (uint64) | `40` | Run background `kcompactd` more proactively (`40` instead of default `20`) to preserve order-6+ contiguous pages for GPU buffers. |
| `vm.dirty_background_bytes` | `u` (uint64) | `67108864` | Start background NVMe writeback at 64 MiB dirty data instead of 10% of RAM (~3 GiB), preventing multi-GiB dirty page build-ups that stall Btrfs metadata locks. |
| `vm.dirty_bytes` | `u` (uint64) | `268435456` | Cap synchronous dirty page cache at 256 MiB instead of 20% of RAM (~6 GiB) so bulk copies throttle before starving interactive frames. |
| `vm.swappiness` | `u` (uint64) | `10` | Bias memory reclaim toward clean file page cache instead of anonymous/shmem pages and Intel `xe` GPU buffer objects (`GPUReclaim`), avoiding synchronous `zram0` swap-ins under `dma_resv_lock` (`drm_exec_lock_contended` compositor stalls) while keeping `zram0` available under real memory pressure. |
| `net.ipv4.tcp_congestion_control` | `s` (string) | `'bbr'` | Switch TCP congestion control from `cubic` to `bbr` (kernel auto-loads `tcp_bbr`). Improves throughput stability and lowers bufferbloat latency on variable-latency, noisy, or asymmetric cellular (5G/LTE) and Wi-Fi links. |
| `net.ipv4.conf.default.rp_filter` | `u` (uint64) | `2` | Set default reverse-path filtering to loose mode (`2`, RFC 3704 feasible path) so multi-uplink probes bound via `SO_BINDTODEVICE` (such as `bestlinkd` probing a secondary Wi-Fi or WWAN link) receive replies reliably across distros. |
| `net.core.netdev_max_backlog` | `u` (uint64) | `>= 16384` | Per-CPU softnet receive queue backlog (Linux default `1000`). Prevents `rx_dropped` / `softnet_stat` packet drops when `mhi_wwan_mbim` (5G) or Wi-Fi 7 delivers aggregated 32 KB bursts at 500-800+ Mbps via `netif_rx()`. Higher values already configured on the system are left untouched. |

## Kernel module parameters (`modprobe`)

Persisted in `/etc/modprobe.d/99-lnxmaster.conf` and applied live to `/sys/module/<module>/parameters/<param>`. Skipped automatically when the kernel module parameter is not present.

| Key | Type | Value | What and why |
|---|---|---|---|
| `kvm.ignore_msrs` | `b` (bool) | `true` | Ignore reads/writes to unimplemented x86 MSRs in KVM guests (Linux default `false`). Required for macOS KVM guests so boot does not panic on Apple-specific MSR probes. |
| `kvm.report_ignored_msrs` | `b` (bool) | `false` | Silence kernel log warnings for ignored guest MSR accesses so `dmesg` is not flooded when running macOS KVM guests. |

## Systemd (`systemd`)

Persisted as drop-in files in `/etc/systemd/system.conf.d/99-lnxmaster.conf` and `/etc/systemd/system/ModemManager.service.d/99-lnxmaster.conf`, reloaded via `systemctl daemon-reload`, and verified live via `systemctl show`. Skipped automatically when `systemd` (or `ModemManager.service`) is not installed.

| Key | Type | Value | What and why |
|---|---|---|---|
| `default-timeout-stop` | `s` (string) | `'15s'` | Cap systemd's default stop timeout to 15 seconds (Fedora default `45s`) so hanging services or scopes do not stall shutdown/reboot for 90 seconds. |
| `reboot-watchdog` | `s` (string) | `'30s'` | Arm the hardware watchdog (`iTCO_wdt`) for 30 seconds during reboot (default `10min`). If a wedged kernel driver deadlocks inside `device_shutdown()`, the hardware watchdog forces a reset automatically in 30 seconds instead of hanging indefinitely. |
| `kexec-watchdog` | `s` (string) | `'30s'` | Arm the hardware watchdog for 30 seconds during `kexec` transitions as well. |
| `modemmanager-fast-stop` | `b` (bool) | `true` | Cap `ModemManager.service` `TimeoutStopSec=10s` and set `TimeoutStopFailureMode=terminate` so WWAN sleep-preparation timeouts during reboot do not burn 45 seconds and dump a core file. |
| `modemsquasher` | `b` (bool) | `true` | When ModemManager and `~/.local/bin/modemsquasher` are installed, deploy a root-owned copy in `/usr/local/bin`, install its system service, and verify that it is enabled and active. The watchdog uses the journal and MBIM control probes to recover the Foxconn T99W696.02. |
| `bestlinkd-shaper` | `b` (bool) | `true` | When `~/.local/bin/bestlinkd` is installed, persist `ifb`, `sch_cake`, and `act_mirred` in `/etc/modules-load.d/99-lnxmaster-cake.conf`, load them live, grant `cap_net_admin=ep` to `~/.local/bin/bestlinkd`, and restart `bestlinkd.service` so adaptive CAKE WWAN shaping is active. |
| `irqbalance-ban-ioapic-level` | `b` (bool) | `true` | Install `/etc/systemd/system/irqbalance.service.d/99-lnxmaster.conf` appending `--banmod` for `intel-lpss`, `i2c_designware`, `i801_smbus`, `acpi`, `INTC`, and `INT34`, then `daemon-reload` and `try-restart irqbalance.service`. Prevents `irqbalance` from migrating high-frequency `IR-IO-APIC` level-triggered `fasteoi` interrupts (such as the Intel LPSS DesignWare I2C controller hosting Sensel touchpads) across CPU cores, avoiding stuck IO-APIC `Remote IRR` lockups (`controller timed out`). Skipped automatically when `irqbalance.service` is not installed. |
| `vt2-gnome-no-kmscon` | `b` (bool) | `true` | Mask `kmsconvt@tty2.service` so `autovt@tty2` never spawns `kmscon` on GDM's GNOME desktop VT (`tty2`). If `kmscon` starts on GDM's `user_tty_device_t`-labeled `/dev/tty2`, SELinux blocks VT open and `kmscon` falls back to VT-less mode holding DRM master permanently across VT switches. Skipped automatically when `kmsconvt@.service` is not installed. |
| `vt9-raw-getty` | `b` (bool) | `true` | Mask `kmsconvt@tty9.service` and enable `getty@tty9.service` so `vt9` (the rightmost VT) is guaranteed to remain a pure kernel text TTY rescue shell with zero `kmscon`, DRM, or Wayland dependencies. |
| `vt3-bareland` | `b` (bool) | `true` | When `~/.local/bin/bareland` is installed, install it to `/usr/local/bin/bareland` (with system `bin_t` SELinux context) and `/usr/local/bin/bareland-vt3` (on-demand standby launcher), enable `/etc/systemd/system/bareland-vt3.service`, and mask `kmsconvt@tty3.service` so `vt3` runs the minimalist `bareland` Wayland HMI compositor on demand. Registers `Type=tty` with `systemd-logind` so GDM never mistakes `vt3` for an existing graphical session, then exports `XDG_SESSION_TYPE=wayland` inside the launcher once you switch to `vt3`. Skipped automatically when `bareland` is not installed. |
| `vt10-gamescope` | `b` (bool) | `true` | When `gamescope` and `steam` are installed, install `/usr/local/bin/gamescope-vt10`, `/usr/local/bin/steamos-session-select`, and `/etc/systemd/system/gamescope-vt10.service`, and mask `kmsconvt@tty10.service`. Registers `Type=tty` with `systemd-logind` so GDM still starts GNOME on `vt2`, stays in 0% CPU standby until you switch to `vt10` (`Ctrl+Alt+F10`), then exports `XDG_SESSION_TYPE=wayland` and launches Steam Deck Game Mode (`gamescope --backend drm -e -f -- steam -gamepadui -steamos3 -steampal -steamdeck`) with 2x HiDPI integer scaling and returns to `vt2` GNOME when exiting via Switch to Desktop. |
| `vt-placeholders` | `b` (bool) | `true` | Install `/etc/bareland-vt/vt4.issue` through `vt9.issue` and systemd drop-ins for `kmsconvt@tty4..tty8` and `getty@tty9` so each VT clearly displays its assigned role and navigation map before login. |
| `zram-zstd` | `b` (bool) | `true` | Write `/etc/systemd/zram-generator.conf` with `zram-size = ram`, `compression-algorithm = zstd`, and `swap-priority = 100` (takes effect on reboot or `dev-zram0.swap` restart; skipped automatically when `zram-generator` is absent). Fedora's default `min(ram, 8192)` with `lzo-rle` caps `zram0` at 8 GiB even on 32 GiB laptops; sizing to full RAM with `zstd` expands compressed swap headroom to ~30 GiB with higher compression ratios. |
| `nvme-emergency-swap` | `b` (bool) | `true` | Create and enable an 8 GiB low-priority NVMe emergency swapfile at `/var/swap/swapfile` (`Priority=10` in `/etc/systemd/system/var-swap-swapfile.swap`). Together with `zram-zstd` (`Priority=100`), normal swapping stays in fast RAM-backed `zram0` while NVMe acts purely as an OOM safety net when uncompressible memory spikes occur. Uses `btrfs subvolume create` + `btrfs filesystem mkswapfile` on Btrfs (excluding the swapfile from root snapshots), applies SELinux `swapfile_t` context, and skips automatically when `mkswap` is missing or free disk space is below 12 GiB. |
| `desktop-input-priority` | `b` (bool) | `true` | Install user systemd cgroup v2 drop-ins (`/etc/systemd/user/{org.gnome.Shell@.service,lnxmac.service,nippled.service}.d/99-lnxmaster.conf`) setting `CPUWeight=500`, `IOWeight=500`, `MemoryMin=1G`/`MemoryLow=2G` (GNOME Shell, covering its compositor and Intel `xe` `shmem` buffers), and `Slice=session.slice` + `MemoryMin=16M`/`MemoryLow=32M` (`lnxmac`, `nippled`). Also configures `/etc/uresourced.conf` (`MaxMemoryMin=15%`, `MaxMemoryLow=20%`, `MemoryMin=1536M`, `MemoryLow=2560M` on `ActiveUser` and `SessionSlice`) and removes stale `/etc/systemd/system.control/user.slice.d/50-Memory{Min,Low}.conf` so cgroup v2 hierarchical memory protection actually reaches the compositor and input daemons without setting negative `Nice=` in unprivileged user units. |
| `thp-defrag-defer` | `b` (bool) | `true` | Set `/sys/kernel/mm/transparent_hugepage/defrag` to `defer` and persist it via `/etc/tmpfiles.d/99-lnxmaster-thp.conf`. Prevents `MADV_HUGEPAGE` allocations (such as Mesa/SpiderMonkey/Firefox) from stalling frames in synchronous direct compaction while holding GPU/compositor locks. Skipped automatically when the sysfs file is absent. |
| `fprintd-no-timeout` | `b` (bool) | `true` | Install `/etc/systemd/system/fprintd.service.d/99-lnxmaster.conf` running `/usr/libexec/fprintd --no-timeout`, reload systemd, and restart `fprintd.service`. Avoids the ~450 ms D-Bus cold-start and USB sensor reset on every screen unlock and `sudo`. Skipped automatically when `fprintd.service` is not installed. |
| `disable-localsearch` | `b` (bool) | `true` | Mask and stop the user `localsearch-3.service`, `localsearch-control-3.service`, and `localsearch-writeback-3.service` units (`systemctl --user mask --now`) and delete `~/.cache/tracker3` so the indexer never runs or consumes disk/RAM. Skipped automatically when none of those user units are installed and `~/.cache/tracker3` is absent. |
| `efi-pstore-enable` | `b` (bool) | `true` | Persist `efi_pstore.pstore_disable=0` in the kernel command line via `grubby --update-kernel=ALL` (takes effect on next reboot). Fedora disables `efi_pstore` by default (`pstore_disable=Y`), leaving `/sys/fs/pstore` empty after oops/lockup panics. Skipped automatically when `efi_pstore` parameter, `/etc/kernel/cmdline`, or `grubby` is absent. |
| `gdm-no-suspend` | `b` (bool) | `true` | Write `/etc/dconf/db/gdm.d/99-lnxmaster-power` setting `sleep-inactive-ac-type='nothing'` and `sleep-inactive-battery-type='nothing'` and run `dconf update` so the GDM login greeter does not auto-suspend after 15 minutes if the desktop session crashes while background agents run. Skipped automatically when `/etc/dconf/db/gdm.d` or `dconf` is absent. |

## Virtual console (`vconsole`)

Updates `/etc/vconsole.conf` while preserving existing keys (such as `KEYMAP`) and restarts `systemd-vconsole-setup.service` so kernel `fbcon` consoles pick up the font immediately. Skipped automatically when `systemd-vconsole-setup.service` or the configured console font is not installed.

| Key | Type | Value | What and why |
|---|---|---|---|
| `font` | `s` (string) | `'latarcyrheb-sun32'` | Use the 16x32 `latarcyrheb-sun32` console font instead of Fedora's tiny 8x16 `eurlatgr` so raw kernel `fbcon` (rescue shell, SAK fallback after killing `kmscon`, shutdown screen) stays legible on high-DPI 2.8K/4K panels. |

## PAM (`pam`)

Updates `/etc/pam.d/sudo` when it uses Fedora's default `auth include system-auth` stack and `system-auth` enables `pam_fprintd.so`. Skipped automatically if `pam_fprintd.so`/`pam_exec.so` are missing, fingerprint auth is not enabled in `system-auth`, or `/etc/pam.d/sudo` already has custom `auth` rules.

| Key | Type | Value | What and why |
|---|---|---|---|
| `sudo-fingerprint-ok` | `b` (bool) | `true` | Run `pam_exec.so quiet stdout /usr/bin/echo ok` right after `pam_fprintd.so` succeeds in `/etc/pam.d/sudo`, then stop auth with `pam_permit.so` and fall back to `password-auth` on failure. Prints `ok` to the terminal once the fingerprint is accepted so long-running silent `sudo` commands give immediate feedback without leaking into command `stdout`/`stderr`. |

## User groups (`groups`)

Reads supplementary group membership from `/etc/group` (no root required) and adds missing memberships via `usermod -aG` (falling back to `sudo` when root is required; takes effect on the next login). Skipped automatically for `root`, when `usermod` is missing, or when the group does not exist.

| Key | Type | Value | What and why |
|---|---|---|---|
| `audio` | `b` (bool) | `true` | Add the desktop user to the `audio` group so `/dev/snd/*` remains accessible across virtual terminal (`vt`) switches. Without this, switching to an unlogged-in VT causes `systemd-logind` to revoke `uaccess` ACLs, making WirePlumber drop the sound card and GNOME flash a microphone-mute OSD on return. |
| `dialout` | `b` (bool) | `true` | Add the desktop user to the `dialout` group so USB serial adapters and microcontroller debug units (`/dev/ttyACM*`, `/dev/ttyUSB*`, such as ESP32 USB-Serial/JTAG) can be flashed and monitored without root or ad-hoc ACLs. |

## Hardware power management and input quirks (`udev`)

Hardware-gated udev rules in `/etc/udev/rules.d/` reloaded with `udevadm control --reload-rules`. Skipped automatically on machines without matching hardware.

| Key | Type | Value | What and why |
|---|---|---|---|
| `sensel-i2c-no-runtime-pm` | `b` (bool) | `true` | When a Sensel I2C-HID touchpad (`i2c-SNSL*`) is attached to an Intel DesignWare I2C controller (`0x8086` PCI parent + `i2c_designware.*`), installs `/etc/udev/rules.d/99-lnxmaster-sensel-i2c.rules` setting `power/control="on"` and `d3cold_allowed="0"` to prevent `i2c_designware` `controller timed out` lockups across D3/runtime-PM transitions. |
| `goodix-fprint-no-autosuspend` | `b` (bool) | `true` | When a Goodix USB fingerprint sensor (`27c6:659c`) is present, installs `/etc/udev/rules.d/99-lnxmaster-goodix-fprint.rules` setting `ATTR{power/control}="on"` and triggers a `change` uevent so USB autosuspend is disabled immediately without waiting for a reboot. |
| `lnxmac-internal-keyboard` | `b` (bool) | `true` | When `lnxmac` (`99-lnxmac-uinput.rules` or `lnxmac virtual keyboard`) is present, installs `/etc/udev/rules.d/99-lnxmaster-lnxmac-kbd.rules` setting `ENV{ID_INTEGRATION}="internal"` on the uinput device and restarts `lnxmac.service` (`systemctl --user try-restart`). Because `lnxmac` grabs the physical internal keyboard (`EVIOCGRAB`) and uinput virtual devices lack `ID_BUS`, libinput otherwise fails to pair the virtual keyboard with the built-in touchpad for disable-while-typing. |

## Firewall (`firewall`)

Uses `firewall-cmd` and `systemctl` (skipped automatically when `firewalld` is not installed). Reads need no root; writes fall back to `sudo` when authorization is required.

| Key | Type | Value | What and why |
|---|---|---|---|
| `enabled` | `b` (bool) | `true` | Ensure `firewalld.service` is enabled and running (`systemctl enable --now firewalld`). |
| `default-zone` | `s` (string) | `'drop'` | Switch the default `firewalld` zone from Fedora Workstation's `FedoraWorkstation` (which exposes ports `1025-65535/tcp+udp` and `ssh` on every interface) to `drop`. Silently drops all unsolicited inbound traffic on Wi-Fi and direct public-IP cellular links (such as Telia `prointernet` 5G) while allowing all outbound connections normally. |

## Flatpak (`flatpak`)

Skipped automatically if `flatpak` is not installed (and `fedora-remote` is skipped if no `fedora` remote is configured).

| Key | Type | Value | What and why |
|---|---|---|---|
| `flathub` | `b` (bool) | `true` | Ensure the system `flathub` remote exists, is enabled, and is unfiltered (`--no-filter`) so full upstream apps (including multimedia codecs) are available. |
| `fedora-remote` | `b` (bool) | `false` | Disable the `fedora` Flatpak remote (`--disable fedora`). Fedora's own Flatpak builds (such as `org.videolan.vlc`) strip patented video codecs like H.264 and H.265; disabling it makes GNOME Software and `flatpak install` use Flathub instead. |

## Fedora multimedia codecs (`fedora-codecs`)

Applied on mutable Fedora installations (`ID=fedora` in `/etc/os-release`, not `rpm-ostree`) using read-only `rpm -q` checks and `sudo dnf` only when packages need installing or swapping. Automatically skipped on non-Fedora distros, immutable Fedora, and non-matching GPU vendors.

| Key | Type | Value | What and why |
|---|---|---|---|
| `rpmfusion` | `b` (bool) | `true` | Install `rpmfusion-free-release` and `rpmfusion-nonfree-release` for the current Fedora `VERSION_ID`. |
| `ffmpeg` | `b` (bool) | `true` | Swap Fedora's codec-stripped `ffmpeg-free` for full `ffmpeg` (from RPM Fusion Free, `--allowerasing`). Restores H.264, H.265/HEVC, AAC and other codecs for GNOME Video Player (Showtime), browsers, Nautilus video thumbnails, and `ffmpeg` CLI. |
| `gstreamer` | `b` (bool) | `true` | Install `gstreamer1-plugins-bad-freeworld`, `gstreamer1-plugins-ugly`, and `gstreamer1-plugin-libav` so GStreamer apps play common video formats without missing-plugin errors. |
| `vaapi-intel` | `b` (bool) | `true` | When an Intel display controller (`0x8086`) is present in `/sys/bus/pci/devices`, swap `libva-intel-media-driver` for RPM Fusion Nonfree's `intel-media-driver` to enable hardware-accelerated H.264/H.265 VA-API decoding. |
| `vaapi-amd` | `b` (bool) | `true` | When an AMD display controller (`0x1002`) is present in `/sys/bus/pci/devices`, swap `mesa-va-drivers` for `mesa-va-drivers-freeworld` to enable hardware-accelerated H.264/H.265 VA-API decoding. |
| `gamescope-steam` | `b` (bool) | `true` | Install Valve's `gamescope` Wayland microcompositor (Fedora) and `steam` client (RPM Fusion Nonfree) for on-demand Steam Deck Game Mode on `vt10`. |
| `networkmanager-secrets-fix` | `b` (bool) | `true` | Enable `/etc/yum.repos.d/lnxmaster-networkmanager.repo` (`https://matti.github.io/NetworkManager/fedora/$releasever/$basearch/`) and upgrade `NetworkManager` to the `.lnxmaster1` build so concurrent non-interactive `Connection.GetSecrets` calls skip busy agents instead of canceling active Wi-Fi password prompts. |

## Local Unix mail (`local-mail`)

Sets up standard Unix local mail (`s-nail` + socket-only `opensmtpd`) so scripts, daemons, cron jobs, and `root` alerts deliver to `~/Maildir/INBOX` with zero open network ports and surface quietly whenever an interactive terminal opens.

| Key | Type | Value | What and why |
|---|---|---|---|
| `packages` | `b` (bool) | `true` | On mutable Fedora (`rpm`/`dnf`), install `s-nail` (`mail`) and `opensmtpd` (`sendmail`). |
| `opensmtpd-local-only` | `b` (bool) | `true` | Create `~/Maildir/INBOX/{cur,new,tmp}` (with SELinux `restorecon`), write `/etc/opensmtpd/smtpd.conf` for local socket Maildir delivery (`action "local" maildir "~/Maildir/INBOX"`, no `listen on` TCP sockets and no outbound `relay`), install `/etc/systemd/system/opensmtpd.service.d/99-lnxmaster.conf` (`ProtectHome=false`, `ReadWritePaths=-/home`) so `mail.maildir` can write into `~/Maildir/INBOX` under Fedora's `ProtectSystem=strict` unit, alias `root` to the active user in `/etc/aliases`, validate with `smtpd -n`, `daemon-reload`, and enable/restart `opensmtpd.service`. |
| `zsh-inbox-banner` | `b` (bool) | `true` | Install `$ZSH_CUSTOM/99-lnxmaster-mail.zsh` to export `MAIL="$HOME/Maildir/INBOX"` and print `mail -H` headers in interactive zsh terminals whenever `new/` or `cur/` contains messages (completely silent when empty). Compatible with Maildir readers such as `aerc` (`maildir://~/Maildir`). |

## 3D model viewers (`3d-viewer`)

Installs and wires up 3D CAD/mesh viewing and previewing across CLI, desktop, and GNOME Files (`Space` quick preview and thumbnails).

| Key | Type | Value | What and why |
|---|---|---|---|
| `f3d` | `b` (bool) | `true` | On mutable Fedora (`rpm`/`dnf`), install the native `f3d` package, providing the `f3d` CLI/GUI viewer and GNOME Files thumbnailers for `.stl`, `.3mf`, `.step`, `.iges`, `.obj`, `.ply`, `.glb`, and related formats. |
| `exhibit` | `b` (bool) | `true` | Install Flathub `io.github.nokse22.Exhibit` (native GNOME GTK4/Libadwaita 3D viewer) as a user Flatpak, install the `~/.local/bin/exhibit` `--file-forwarding` wrapper (which transparently flattens Bambu Studio / OrcaSlicer 3MF Production Extension `p:path` `.gcode.3mf` and `.3mf` files into cached Core 3MF archives for Exhibit's Assimp 6.0.2), override `~/.local/share/applications/io.github.nokse22.Exhibit.desktop` to launch via `~/.local/bin/exhibit %U`, and register Exhibit as the default handler (`xdg-mime default`) for 3D model MIME types (excluding `text/plain`). |
| `sushi-plugin` | `b` (bool) | `true` | When GNOME Sushi (`/usr/libexec/org.gnome.NautilusPreviewer`) is installed, install lnxmaster's user plugin in `~/.local/share/sushi/plugins-1/` (`f3d.js` + `assets/viewer.html`) for real-time WebGL 2.0 `Space` quick previews of `.stl`, `.3mf`, `.obj`, `.ply`, `.off`, and `.glb` (with headless `f3d` EGL fallback for `.step`/`.iges`/`.fbx` and other formats). |

## Firefox (`firefox`)

Discovers all Firefox profiles under `~/.config/mozilla/firefox` (or `~/.mozilla/firefox`) by reading `Profile Groups/*.sqlite` read-only (with `profiles.ini` fallback) and gives each profile a distinct, deterministic low-poly crystalline SVG header background (`chrome/lnxmaster-profile-theme.svg`), dark-toned URL bar/sidebar styling (`chrome/lnxmaster-profile-theme.css` imported from `chrome/userChrome.css`), and a pill-shaped uppercase typographic profile badge in the top toolbar (`Montserrat` bold + faceted diamond glyph), enabled via a managed block in `user.js` (`toolkit.legacyUserProfileCustomizations.stylesheets = true`). Running Firefox instances pick up the theme on their next restart without touching `prefs.js` or locking `Profile Groups/*.sqlite`.

| Key | Type | Value | What and why |
|---|---|---|---|
| `profile-themes` | `b` (bool) | `true` | Install distinct faceted profile themes with toolbar profile badges for all Firefox profiles. |

## Verification on Fedora Linux 45 (Workstation Edition, GNOME Wayland), 2026-12

Checked live on the workstation:

- Schema: `org.gnome.desktop.peripherals.keyboard`
  - `gsettings range org.gnome.desktop.peripherals.keyboard delay` -> `type u` (uint32, default `500`)
  - `gsettings range org.gnome.desktop.peripherals.keyboard repeat-interval` -> `type u` (uint32, default `30`)
  - `gsettings range org.gnome.desktop.peripherals.keyboard repeat` -> `type b` (boolean, default `true`)
- Schema: `org.gnome.desktop.peripherals.touchpad`
  - `gsettings range org.gnome.desktop.peripherals.touchpad disable-while-typing` -> `type b` (boolean, default `true`)
  - `gsettings range org.gnome.desktop.peripherals.touchpad disable-while-typing-timeout` -> `range u 100 5000` (uint32, default `500`)
- Schema: `org.gnome.settings-daemon.plugins.power`
  - `gsettings range org.gnome.settings-daemon.plugins.power sleep-inactive-ac-type` -> `enum` (`'blank'`, `'suspend'`, `'shutdown'`, `'hibernate'`, `'interactive'`, `'nothing'`, `'logout'`)
  - `gsettings range org.gnome.settings-daemon.plugins.power sleep-inactive-battery-type` -> `enum` (same values)
- Schema: `org.freedesktop.Tracker3.Miner.Files`
  - `gsettings range org.freedesktop.Tracker3.Miner.Files index-recursive-directories` -> `type as` (default `['$HOME']`)
  - `gsettings range org.freedesktop.Tracker3.Miner.Files index-single-directories` -> `type as` (default `[]`)
  - `gsettings range org.freedesktop.Tracker3.Miner.Files enable-monitors` -> `type b` (default `true`)
  - `gsettings range org.freedesktop.Tracker3.Miner.Files crawling-interval` -> `range i -2 365` (default `-1`)
- Changes via `gsettings set` take effect immediately in the active Wayland session without logging
  out or restarting GNOME Shell.

## ADHD user services

The explicit command `lnxmaster --adhd` manages only these jobs. It does not apply the desktop settings. Use `lnxmaster --adhd --dry-run` to preview unit changes. The default desktop command never opts a machine in. Install only after stopping the previous consumer and migrating the state. The private file `~/.config/adhd/linux-active` signals that the old consumer is stopped. Keep it absent on standby machines.

The bot runs in the user manager with a bounded slice. Timers use Helsinki local time with no automatic backlog replay. The bot itself recovers missed morning and night jobs. Kia maintenance jobs require their own binary and project configuration. Logs are private under `~/.local/state/adhd/logs`. For rollback, stop and disable the timers and bot, stop any remaining jobs in the slice, and remove the activation marker before transferring current state back. Never run two Telegram consumers.

These units use the authenticated Claude CLI in `~/.local/bin/claude`. The interactive account chooser can request a browser login on the service input stream. Use `claude auth status` to check the local account. This setup assumes a single Claude login and no account-specific Gmail connector restrictions. Restart the bot when idle after changing its environment. Scheduled services pick up the change on their next run.

## Optional Kia service

After installing the Kia CLI, `lnxmaster --kia` manages only
`kiad.service`. It starts the local server with the graphical session and
restarts it after failures. The unit contains no account data. Use
`lnxmaster --kia --dry-run` to preview changes. The default settings
pass leaves this opt-in service alone.
