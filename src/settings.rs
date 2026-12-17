//! The opinionated settings table. Adding a setting is one line in `SETTINGS`.

use crate::value::Value;
use std::borrow::Cow;

/// What has to happen before a changed setting takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Takes effect at once (GSettings over D-Bus, or live sysctl write to `/proc/sys`).
    Immediate,
    /// Read by each app at launch: relaunch running apps.
    RelaunchApps,
    /// Takes effect on the next login.
    Relogin,
    /// Takes effect on the next reboot.
    Reboot,
}

/// How a stored value is checked against the desired value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    /// Strict, type-aware equality (`Value::satisfies`).
    Exact,
    /// Same integer type and at least the desired value; higher values are left untouched.
    AtLeast,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub schema: &'static str,
    pub key: &'static str,
    pub value: Value,
    pub matching: Match,
    pub effect: Effect,
    pub description: &'static str,
}

impl Setting {
    /// True when `actual` already satisfies this setting.
    pub fn satisfied_by(&self, actual: &Value) -> bool {
        match (self.matching, actual, &self.value) {
            (Match::AtLeast, Value::Uint(cur), Value::Uint(min)) => cur >= min,
            (Match::AtLeast, Value::Int(cur), Value::Int(min)) => cur >= min,
            _ => actual.satisfies(&self.value),
        }
    }
}

pub const SYSCTL_SCHEMA: &str = "sysctl";
pub const MODPROBE_SCHEMA: &str = "modprobe";
pub const SYSTEMD_SCHEMA: &str = "systemd";
pub const VCONSOLE_SCHEMA: &str = "vconsole";
pub const GROUPS_SCHEMA: &str = "groups";
pub const UDEV_SCHEMA: &str = "udev";
pub const FIREWALL_SCHEMA: &str = "firewall";
pub const FLATPAK_SCHEMA: &str = "flatpak";
pub const FEDORA_CODECS_SCHEMA: &str = "fedora-codecs";
pub const STARTUP_SCHEMA: &str = "startup";
pub const DISPLAY_SCHEMA: &str = "display";
pub const PAM_SCHEMA: &str = "pam";
pub const LOCAL_MAIL_SCHEMA: &str = "local-mail";
pub const VIEWER_3D_SCHEMA: &str = "3d-viewer";
pub const FIREFOX_SCHEMA: &str = "firefox";

const KEYBOARD_SCHEMA: &str = "org.gnome.desktop.peripherals.keyboard";
const TOUCHPAD_SCHEMA: &str = "org.gnome.desktop.peripherals.touchpad";
const SOUND_SCHEMA: &str = "org.gnome.desktop.sound";
const MEDIA_KEYS_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const POWER_SCHEMA: &str = "org.gnome.settings-daemon.plugins.power";
const TRACKER_MINER_FILES_SCHEMA: &str = "org.freedesktop.Tracker3.Miner.Files";
const MUTTER_SCHEMA: &str = "org.gnome.mutter";
const WM_PREFS_SCHEMA: &str = "org.gnome.desktop.wm.preferences";

const fn keyboard(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: KEYBOARD_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn touchpad(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: TOUCHPAD_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn sound(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: SOUND_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn media_keys(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: MEDIA_KEYS_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn power(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: POWER_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn tracker_miner_files(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: TRACKER_MINER_FILES_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn sysctl(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: SYSCTL_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn sysctl_min(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: SYSCTL_SCHEMA,
        key,
        value,
        matching: Match::AtLeast,
        effect,
        description,
    }
}

const fn modprobe(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: MODPROBE_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn systemd(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: SYSTEMD_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn vconsole(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: VCONSOLE_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn user_group(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: GROUPS_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn udev(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: UDEV_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn firewall(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: FIREWALL_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn flatpak(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: FLATPAK_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn fedora_codec(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: FEDORA_CODECS_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn mutter(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: MUTTER_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn display(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: DISPLAY_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn wm_pref_min(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: WM_PREFS_SCHEMA,
        key,
        value,
        matching: Match::AtLeast,
        effect,
        description,
    }
}

const fn startup(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: STARTUP_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn pam(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: PAM_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn local_mail(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: LOCAL_MAIL_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn viewer_3d(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: VIEWER_3D_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

const fn firefox(
    key: &'static str,
    value: Value,
    effect: Effect,
    description: &'static str,
) -> Setting {
    Setting {
        schema: FIREFOX_SCHEMA,
        key,
        value,
        matching: Match::Exact,
        effect,
        description,
    }
}

use Effect::{Immediate, Reboot, RelaunchApps, Relogin};
use Value::{Bool, Int, Str, StrArray, Uint};

const EMPTY_STR_ARRAY: &[Cow<'static, str>] = &[];

const VOLUME_UP_QUIET_KEYS: &[Cow<'static, str>] = &[
    Cow::Borrowed("XF86AudioRaiseVolume"),
    Cow::Borrowed("<Ctrl>XF86AudioRaiseVolume"),
    Cow::Borrowed("<Alt>XF86AudioRaiseVolume"),
    Cow::Borrowed("<Alt><Ctrl>XF86AudioRaiseVolume"),
];

const VOLUME_DOWN_QUIET_KEYS: &[Cow<'static, str>] = &[
    Cow::Borrowed("XF86AudioLowerVolume"),
    Cow::Borrowed("<Ctrl>XF86AudioLowerVolume"),
    Cow::Borrowed("<Alt>XF86AudioLowerVolume"),
    Cow::Borrowed("<Alt><Ctrl>XF86AudioLowerVolume"),
];

const VOLUME_MUTE_QUIET_KEYS: &[Cow<'static, str>] = &[
    Cow::Borrowed("XF86AudioMute"),
    Cow::Borrowed("<Alt>XF86AudioMute"),
];

#[rustfmt::skip]
pub const SETTINGS: &[Setting] = &[
    // Keyboard repeat: live in GNOME over dconf/GSettings, no logout needed.
    keyboard("repeat", Bool(true), Immediate, "Key repeat enabled"),
    keyboard("delay", Uint(225), Immediate, "Delay before repeat: 225 ms (GNOME default 500 ms)"),
    keyboard("repeat-interval", Uint(25), Immediate, "Key repeat interval: 25 ms (GNOME default 30 ms)"),

    // Touchpad: enable libinput disable-while-typing with a snappy 150 ms timeout so light
    // palm/thumb brushes while typing do not move or tap-click the cursor on touchpads that
    // omit contact size/pressure axes (such as Sensel haptic pads).
    touchpad("disable-while-typing", Bool(true), Immediate, "Disable touchpad while typing: on (prevents accidental palm movement and taps)"),
    touchpad("disable-while-typing-timeout", Uint(150), Immediate, "Disable-while-typing timeout: 150 ms (GNOME default 500 ms)"),

    // Sound and volume media keys:
    // - Disable desktop event feedback sounds (silences Quick Settings slider feedback).
    // - Clear noisy volume-*-static bindings before assigning the same keys to volume-*-quiet-static,
    //   because gsd-media-keys unconditionally plays libcanberra audio-volume-change on non-quiet bindings.
    sound("event-sounds", Bool(false), Immediate, "Disable desktop event feedback sounds"),
    media_keys("volume-up-static", StrArray(Cow::Borrowed(EMPTY_STR_ARRAY)), Immediate, "Unbind noisy volume-up static keybindings"),
    media_keys("volume-down-static", StrArray(Cow::Borrowed(EMPTY_STR_ARRAY)), Immediate, "Unbind noisy volume-down static keybindings"),
    media_keys("volume-mute-static", StrArray(Cow::Borrowed(EMPTY_STR_ARRAY)), Immediate, "Unbind noisy volume-mute static keybindings"),
    media_keys("volume-up-quiet-static", StrArray(Cow::Borrowed(VOLUME_UP_QUIET_KEYS)), Immediate, "Bind volume-up keys to quiet mode (no audio pop)"),
    media_keys("volume-down-quiet-static", StrArray(Cow::Borrowed(VOLUME_DOWN_QUIET_KEYS)), Immediate, "Bind volume-down keys to quiet mode (no audio pop)"),
    media_keys("volume-mute-quiet-static", StrArray(Cow::Borrowed(VOLUME_MUTE_QUIET_KEYS)), Immediate, "Bind volume-mute keys to quiet mode (no audio pop)"),

    // Power: never suspend automatically when idle; suspending is up to the user.
    power("sleep-inactive-ac-type", Str(Cow::Borrowed("nothing")), Immediate, "Disable automatic suspend on AC power"),
    power("sleep-inactive-battery-type", Str(Cow::Borrowed("nothing")), Immediate, "Disable automatic suspend on battery"),

    // LocalSearch / Tracker3: disable background filesystem indexing and inotify monitors.
    tracker_miner_files("index-recursive-directories", StrArray(Cow::Borrowed(EMPTY_STR_ARRAY)), Immediate, "Disable recursive LocalSearch/Tracker file indexing"),
    tracker_miner_files("index-single-directories", StrArray(Cow::Borrowed(EMPTY_STR_ARRAY)), Immediate, "Disable non-recursive LocalSearch/Tracker file indexing"),
    tracker_miner_files("enable-monitors", Bool(false), Immediate, "Disable LocalSearch/Tracker inotify directory monitors"),
    tracker_miner_files("crawling-interval", Int(-2), Immediate, "Disable LocalSearch/Tracker crawling (-2 = disabled)"),

    // Workspaces: fixed workspaces so startup apps have dedicated slots 1..4 on login.
    mutter("dynamic-workspaces", Bool(false), Immediate, "Use fixed workspaces instead of dynamic workspaces"),
    wm_pref_min("num-workspaces", Int(4), Immediate, "Fixed workspaces: at least 4"),

    // Display: enable Variable Refresh Rate (VRR) on VRR-capable monitors for smoother motion and lower idle power.
    display("variable-refresh-rate", Bool(true), Immediate, "Variable Refresh Rate (VRR): enabled on supported displays"),

    // Startup apps: launch at login and place on dedicated workspaces (login only).
    startup("kukka", Uint(1), Relogin, "Autostart kukka on workspace 1 at login"),
    startup("telegram", Uint(2), Relogin, "Autostart Telegram on workspace 2 at login"),
    startup("whatsapp", Uint(2), Relogin, "Autostart WhatsApp (Karere) on workspace 2 at login"),
    startup("slack", Uint(2), Relogin, "Autostart Slack on workspace 2 at login"),
    startup("vesktop", Uint(2), Relogin, "Autostart Vesktop (Discord) on workspace 2 at login"),
    startup("shotteri", Bool(true), Relogin, "Autostart Shotteri hidden in the background for instant capture"),
    startup("workspace-extension", Bool(true), Relogin, "Install and enable GNOME Shell workspace placement and brightness repeat extension"),

    // Kernel limits, networking, and recovery:
    // - Linux default 128 inotify instances is easily exhausted by terminals, IDEs and agents.
    // - SysRq 244 enables sync, remount-ro, reboot/poweroff, and kill (REISUB) if a driver locks up.
    // - TCP BBR handles variable-latency / noisy 5G and Wi-Fi links far better than cubic.
    // - Loose rp_filter (2) allows multi-uplink probes bound via SO_BINDTODEVICE (e.g. bestlinkd).
    // - Higher netdev_max_backlog prevents softnet RX packet drops on 500-800 Mbps 5G/Wi-Fi NTB bursts.
    sysctl_min("fs.inotify.max_user_instances", Uint(1024), Immediate, "Inotify instances per user: at least 1024 (Linux default 128)"),
    sysctl("kernel.sysrq", Uint(244), Immediate, "SysRq bitmask: 244 (enable emergency REISUB recovery)"),
    sysctl("kernel.panic_on_oops", Uint(1), Immediate, "Panic on kernel oops so efi_pstore captures crash traces instead of continuing corrupted"),
    sysctl("kernel.hardlockup_panic", Uint(1), Immediate, "Panic on NMI hard lockup so efi_pstore captures a stack trace instead of hanging silently"),
    sysctl("kernel.panic", Uint(10), Immediate, "Auto-reboot 10 seconds after a kernel panic once crash dumps are flushed to pstore"),
    sysctl("vm.page-cluster", Uint(0), Immediate, "Disable swap readahead (0 pages) for low-latency zram page-ins"),
    sysctl("vm.watermark_boost_factor", Uint(0), Immediate, "Disable watermark boost to avoid kswapd reclaim stalls"),
    sysctl("vm.watermark_scale_factor", Uint(100), Immediate, "Keep ~1% RAM free headroom so kswapd/kcompactd stay active without tripping MAX_RECLAIM_RETRIES"),
    sysctl("vm.min_free_kbytes", Uint(131_072), Immediate, "Reserve 128 MiB free RAM for atomic and GPU allocations without starving kswapd headroom"),
    sysctl("vm.vfs_cache_pressure", Uint(200), Immediate, "Reclaim dentry/inode slab caches aggressively (200) to curb Btrfs slab fragmentation"),
    sysctl("vm.compaction_proactiveness", Uint(40), Immediate, "Run background kcompactd more proactively (40) to preserve high-order contiguous pages"),
    sysctl("vm.dirty_background_bytes", Uint(67_108_864), Immediate, "Start background NVMe writeback at 64 MiB dirty data to prevent multi-GiB flush stalls"),
    sysctl("vm.dirty_bytes", Uint(268_435_456), Immediate, "Cap synchronous dirty page cache at 256 MiB to avoid Btrfs writeback freezes"),
    sysctl("vm.swappiness", Uint(10), Immediate, "Keep desktop apps and Intel xe shmem GPU buffers in RAM before swapping to zram0 (swappiness 10)"),
    sysctl("net.ipv4.tcp_congestion_control", Str(Cow::Borrowed("bbr")), Immediate, "TCP congestion control: bbr (better latency and throughput on noisy 5G/Wi-Fi)"),
    sysctl("net.ipv4.conf.default.rp_filter", Uint(2), Immediate, "Default reverse-path filter: 2 (loose mode for multi-uplink probing)"),
    sysctl_min("net.core.netdev_max_backlog", Uint(16384), Immediate, "Network device RX backlog: at least 16384 (prevents softnet drops on 5G/Wi-Fi bursts)"),

    // Kernel module parameters (persisted to /etc/modprobe.d/99-lnxmaster.conf and applied live):
    // - macOS KVM guests read unimplemented x86 MSRs during boot; ignoring them prevents guest panics
    //   and silencing ignored MSR logs prevents dmesg spam.
    modprobe("kvm.ignore_msrs", Bool(true), Immediate, "KVM ignore_msrs: enabled (required for macOS KVM guests)"),
    modprobe("kvm.report_ignored_msrs", Bool(false), Immediate, "KVM report_ignored_msrs: disabled (avoid dmesg spam from ignored guest MSRs)"),

    // Systemd shutdown and reboot reliability:
    // - Cap stop wait to 15s and arm hardware reboot watchdog at 30s (default 10min) so a wedged
    //   kernel driver cannot hang reboot indefinitely.
    // - Cap ModemManager stop wait to 10s without SIGABRT coredump (avoids 45s WWAN sleep timeout).
    systemd("default-timeout-stop", Str(Cow::Borrowed("15s")), Immediate, "Systemd default stop timeout: 15s (default 45s)"),
    systemd("reboot-watchdog", Str(Cow::Borrowed("30s")), Immediate, "Systemd hardware reboot watchdog: 30s (default 10min)"),
    systemd("kexec-watchdog", Str(Cow::Borrowed("30s")), Immediate, "Systemd hardware kexec watchdog: 30s"),
    systemd("modemsquasher", Bool(true), Immediate, "Install and enable the Foxconn WWAN recovery daemon"),
    systemd("bestlinkd-shaper", Bool(true), Immediate, "Grant CAP_NET_ADMIN and CAKE modules for bestlinkd WWAN shaping"),
    systemd("modemmanager-fast-stop", Bool(true), Immediate, "Cap ModemManager stop timeout to 10s without abort coredump"),
    systemd("irqbalance-ban-ioapic-level", Bool(true), Immediate, "Ban irqbalance from migrating IO-APIC level IRQs (Intel LPSS I2C, GPIO, ACPI, SMBus)"),
    systemd("vt2-gnome-no-kmscon", Bool(true), Immediate, "Mask kmsconvt@tty2 so autovt never hijacks GDM's GNOME vt2"),
    systemd("vt9-raw-getty", Bool(true), Immediate, "Dedicate vt9 (last VT) to raw agetty text rescue shell (no kmscon or graphics)"),
    systemd("vt3-bareland", Bool(true), Immediate, "Dedicate vt3 to bareland HMI compositor (mask kmsconvt@tty3)"),
    systemd("vt-placeholders", Bool(true), Immediate, "Show VT role placeholder banners on vt4..vt9 login consoles"),
    systemd("zram-zstd", Bool(true), Reboot, "Configure zram0 swap to full RAM size with zstd compression (priority 100)"),
    systemd("nvme-emergency-swap", Bool(true), Immediate, "Create and enable an 8 GiB low-priority NVMe emergency swapfile (/var/swap/swapfile, priority 10)"),
    systemd("desktop-input-priority", Bool(true), Relogin, "Protect GNOME Shell, lnxmac, and nippled from swap and CPU starvation via user cgroup v2 weights"),
    systemd("thp-defrag-defer", Bool(true), Immediate, "Set transparent_hugepage/defrag to defer so MADV_HUGEPAGE never stalls frames in direct compaction"),
    systemd("fprintd-no-timeout", Bool(true), Immediate, "Keep fprintd running without idle timeout to avoid unlock cold-start delay"),
    systemd("disable-localsearch", Bool(true), Immediate, "Mask and stop LocalSearch/Tracker3 user services and remove ~/.cache/tracker3 index"),
    systemd("efi-pstore-enable", Bool(true), Reboot, "Enable efi_pstore via kernel cmdline (efi_pstore.pstore_disable=0) so kernel panics persist to /sys/fs/pstore"),
    systemd("gdm-no-suspend", Bool(true), Immediate, "Disable automatic idle suspend on the GDM login screen (/etc/dconf/db/gdm.d/99-lnxmaster-power)"),

    // Virtual console: readable 16x32 HiDPI fallback font in /etc/vconsole.conf so raw fbcon
    // (rescue shell, SAK fallback, shutdown screen) is legible on high-DPI displays.
    vconsole("font", Str(Cow::Borrowed("latarcyrheb-sun32")), Immediate, "Virtual console font: latarcyrheb-sun32 (16x32 HiDPI fallback font)"),

    // PAM: print "ok" after successful sudo fingerprint authentication so long-running silent
    // commands give immediate feedback that the finger was accepted.
    pam("sudo-fingerprint-ok", Bool(true), Immediate, "Print ok after successful sudo fingerprint authentication"),

    // User groups: keep /dev/snd/* audio device access across VT switches so WirePlumber
    // does not tear down ALSA or flash a mic-mute OSD when returning from an unlogged-in VT,
    // and grant direct USB serial (/dev/ttyACM*, /dev/ttyUSB*) access for MCU flashing and consoles.
    user_group("audio", Bool(true), Relogin, "Add user to audio group (keep audio access across VT switches)"),
    user_group("dialout", Bool(true), Relogin, "Add user to dialout group (USB serial / MCU flashing access)"),

    // Hardware power-management and input quirks (auto-skipped when matching hardware is absent):
    // - Intel DesignWare I2C hosting Sensel haptic touchpad can lock up with controller timed out
    //   across runtime suspend / D3cold transitions.
    // - Goodix USB fingerprint sensor (27c6:659c) resets/re-enumerates across USB autosuspend.
    // - lnxmac virtual keyboard (uinput) needs ID_INTEGRATION=internal so libinput pairs it for DWT.
    udev("sensel-i2c-no-runtime-pm", Bool(true), Reboot, "Disable runtime PM and D3cold on Intel DesignWare I2C hosting Sensel touchpad"),
    udev("goodix-fprint-no-autosuspend", Bool(true), Immediate, "Disable USB autosuspend on Goodix fingerprint sensor (27c6:659c)"),
    udev("lnxmac-internal-keyboard", Bool(true), Immediate, "Mark lnxmac virtual keyboard as internal so libinput pairs it for disable-while-typing"),

    // Firewall: close FedoraWorkstation's open 1025-65535 and SSH ports on Wi-Fi and public-IP cellular links.
    firewall("enabled", Bool(true), Immediate, "Enable firewalld system firewall"),
    firewall("default-zone", Str(Cow::Borrowed("drop")), Immediate, "Firewall default zone: drop (closes FedoraWorkstation 1025-65535 and SSH)"),

    // Flatpak: prefer unfiltered Flathub over Fedora's codec-stripped Flatpaks.
    flatpak("flathub", Bool(true), Immediate, "Enable unfiltered Flathub system remote"),
    flatpak("fedora-remote", Bool(false), Immediate, "Disable Fedora Flatpaks remote (prefer Flathub codecs)"),

    // Fedora multimedia codecs: Fedora strips H.264/H.265/HEVC/VA-API from default repos.
    fedora_codec("rpmfusion", Bool(true), Immediate, "Enable RPM Fusion Free and Nonfree repositories"),
    fedora_codec("ffmpeg", Bool(true), RelaunchApps, "Install full FFmpeg (H.264/H.265/AAC codecs replacing ffmpeg-free)"),
    fedora_codec("gstreamer", Bool(true), RelaunchApps, "Install GStreamer full codec plugins (bad-freeworld, ugly, libav)"),
    fedora_codec("vaapi-intel", Bool(true), RelaunchApps, "Install Intel VA-API full hardware video driver (intel-media-driver)"),
    fedora_codec("vaapi-amd", Bool(true), RelaunchApps, "Install AMD VA-API full hardware video driver (mesa-va-drivers-freeworld)"),
    fedora_codec("gamescope-steam", Bool(true), Immediate, "Install Valve gamescope microcompositor and Steam client for VT10 Game Mode"),
    fedora_codec("networkmanager-secrets-fix", Bool(true), Reboot, "Install patched NetworkManager (matti/NetworkManager repo) preventing concurrent GetSecrets from canceling Wi-Fi password prompts"),

    // VT10 Steam Deck Game Mode: runs after gamescope-steam so a single lnxmaster run installs
    // the packages and immediately enables on-demand gamescope on tty10.
    systemd("vt10-gamescope", Bool(true), Immediate, "Dedicate vt10 to on-demand Steam Deck Game Mode (gamescope + steam -gamepadui)"),

    // Local Unix mail: s-nail (mail) + socket-only OpenSMTPD + root alias + zsh inbox banner.
    local_mail("packages", Bool(true), Immediate, "Install s-nail (mail) and opensmtpd for local system mail"),
    local_mail("opensmtpd-local-only", Bool(true), Immediate, "Configure socket-only OpenSMTPD Maildir delivery (~/Maildir/INBOX) and alias root mail to current user"),
    local_mail("zsh-inbox-banner", Bool(true), Immediate, "Set MAIL to ~/Maildir/INBOX and show local mail headers when opening an interactive zsh terminal"),

    // 3D model viewers: native f3d CLI/thumbnailers, Exhibit user Flatpak + wrapper + MIME defaults, and GNOME Sushi WebGL 2.0 plugin.
    viewer_3d("f3d", Bool(true), Immediate, "Install native f3d 3D viewer and GNOME Files 3D thumbnailers"),
    viewer_3d("exhibit", Bool(true), Immediate, "Install Exhibit 3D viewer Flatpak, ~/.local/bin/exhibit wrapper, and 3D MIME defaults"),
    viewer_3d("sushi-plugin", Bool(true), Immediate, "Install WebGL 2.0 + f3d 3D preview plugin for GNOME Sushi (Files Space preview)"),

    // Firefox: distinct low-poly profile themes and typographic toolbar profile badges across all profiles.
    firefox("profile-themes", Bool(true), RelaunchApps, "Install distinct faceted profile themes with toolbar profile badges for all Firefox profiles"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn keys_are_unique_per_schema() {
        let mut seen = HashSet::new();
        for s in SETTINGS {
            assert!(
                seen.insert((s.schema, s.key)),
                "duplicate setting {} {}",
                s.schema,
                s.key
            );
        }
    }

    #[test]
    fn keyboard_repeat_values_match_spec() {
        let get = |k| SETTINGS.iter().find(|s| s.key == k).map(|s| &s.value);
        assert_eq!(get("repeat"), Some(&Bool(true)));
        assert_eq!(get("delay"), Some(&Uint(225)));
        assert_eq!(get("repeat-interval"), Some(&Uint(25)));
    }

    #[test]
    fn touchpad_values_match_spec() {
        let get = |k| {
            SETTINGS
                .iter()
                .find(|s| s.schema == TOUCHPAD_SCHEMA && s.key == k)
                .map(|s| &s.value)
        };
        assert_eq!(get("disable-while-typing"), Some(&Bool(true)));
        assert_eq!(get("disable-while-typing-timeout"), Some(&Uint(150)));
    }

    #[test]
    fn power_values_match_spec() {
        let get = |k| {
            SETTINGS
                .iter()
                .find(|s| s.schema == POWER_SCHEMA && s.key == k)
                .map(|s| &s.value)
        };
        assert_eq!(
            get("sleep-inactive-ac-type"),
            Some(&Str(Cow::Borrowed("nothing")))
        );
        assert_eq!(
            get("sleep-inactive-battery-type"),
            Some(&Str(Cow::Borrowed("nothing")))
        );
    }

    #[test]
    fn sysctl_values_match_spec() {
        let setting = SETTINGS
            .iter()
            .find(|s| s.schema == SYSCTL_SCHEMA && s.key == "fs.inotify.max_user_instances")
            .expect("inotify setting present");
        assert_eq!(setting.value, Uint(1024));
        assert_eq!(setting.matching, Match::AtLeast);
        assert!(!setting.satisfied_by(&Uint(128)));
        assert!(setting.satisfied_by(&Uint(1024)));
        assert!(setting.satisfied_by(&Uint(2048)));
        assert!(!setting.satisfied_by(&Value::Int(2048)));

        let sysrq = SETTINGS
            .iter()
            .find(|s| s.schema == SYSCTL_SCHEMA && s.key == "kernel.sysrq")
            .expect("sysrq setting present");
        assert_eq!(sysrq.value, Uint(244));
        assert_eq!(sysrq.matching, Match::Exact);

        let bbr = SETTINGS
            .iter()
            .find(|s| s.schema == SYSCTL_SCHEMA && s.key == "net.ipv4.tcp_congestion_control")
            .expect("bbr setting present");
        assert_eq!(bbr.value, Str(Cow::Borrowed("bbr")));
        assert_eq!(bbr.matching, Match::Exact);

        let rp_filter = SETTINGS
            .iter()
            .find(|s| s.schema == SYSCTL_SCHEMA && s.key == "net.ipv4.conf.default.rp_filter")
            .expect("rp_filter setting present");
        assert_eq!(rp_filter.value, Uint(2));
        assert_eq!(rp_filter.matching, Match::Exact);

        let backlog = SETTINGS
            .iter()
            .find(|s| s.schema == SYSCTL_SCHEMA && s.key == "net.core.netdev_max_backlog")
            .expect("netdev_max_backlog setting present");
        assert_eq!(backlog.value, Uint(16384));
        assert_eq!(backlog.matching, Match::AtLeast);
        assert!(backlog.satisfied_by(&Uint(16384)));
        assert!(backlog.satisfied_by(&Uint(32768)));
        assert!(!backlog.satisfied_by(&Uint(1000)));

        for (key, expected) in [
            ("kernel.panic_on_oops", 1),
            ("kernel.hardlockup_panic", 1),
            ("kernel.panic", 10),
            ("vm.page-cluster", 0),
            ("vm.watermark_boost_factor", 0),
            ("vm.watermark_scale_factor", 100),
            ("vm.min_free_kbytes", 131_072),
            ("vm.vfs_cache_pressure", 200),
            ("vm.compaction_proactiveness", 40),
            ("vm.dirty_background_bytes", 67_108_864),
            ("vm.dirty_bytes", 268_435_456),
            ("vm.swappiness", 10),
        ] {
            let s = SETTINGS
                .iter()
                .find(|s| s.schema == SYSCTL_SCHEMA && s.key == key)
                .unwrap_or_else(|| panic!("{key} setting present"));
            assert_eq!(s.value, Uint(expected));
            assert_eq!(s.matching, Match::Exact);
        }

        for (key, expected_effect) in [
            ("zram-zstd", Reboot),
            ("nvme-emergency-swap", Immediate),
            ("desktop-input-priority", Relogin),
            ("thp-defrag-defer", Immediate),
            ("fprintd-no-timeout", Immediate),
            ("disable-localsearch", Immediate),
            ("efi-pstore-enable", Reboot),
            ("gdm-no-suspend", Immediate),
        ] {
            let s = SETTINGS
                .iter()
                .find(|s| s.schema == SYSTEMD_SCHEMA && s.key == key)
                .unwrap_or_else(|| panic!("{key} setting present"));
            assert_eq!(s.value, Bool(true));
            assert_eq!(s.matching, Match::Exact);
            assert_eq!(s.effect, expected_effect);
        }

        let kvm_ignore = SETTINGS
            .iter()
            .find(|s| s.schema == MODPROBE_SCHEMA && s.key == "kvm.ignore_msrs")
            .expect("kvm.ignore_msrs setting present");
        assert_eq!(kvm_ignore.value, Bool(true));
        assert_eq!(kvm_ignore.effect, Immediate);

        let kvm_report = SETTINGS
            .iter()
            .find(|s| s.schema == MODPROBE_SCHEMA && s.key == "kvm.report_ignored_msrs")
            .expect("kvm.report_ignored_msrs setting present");
        assert_eq!(kvm_report.value, Bool(false));
        assert_eq!(kvm_report.effect, Immediate);
    }

    #[test]
    fn systemd_and_udev_values_match_spec() {
        let find = |schema, key| {
            SETTINGS
                .iter()
                .find(|s| s.schema == schema && s.key == key)
                .unwrap_or_else(|| panic!("missing setting {schema} {key}"))
        };
        assert_eq!(
            find(SYSTEMD_SCHEMA, "default-timeout-stop").value,
            Str(Cow::Borrowed("15s"))
        );
        assert_eq!(
            find(SYSTEMD_SCHEMA, "reboot-watchdog").value,
            Str(Cow::Borrowed("30s"))
        );
        assert_eq!(
            find(SYSTEMD_SCHEMA, "kexec-watchdog").value,
            Str(Cow::Borrowed("30s"))
        );
        assert_eq!(
            find(SYSTEMD_SCHEMA, "modemmanager-fast-stop").value,
            Bool(true)
        );
        assert_eq!(
            find(SYSTEMD_SCHEMA, "irqbalance-ban-ioapic-level").value,
            Bool(true)
        );
        assert_eq!(
            find(SYSTEMD_SCHEMA, "vt2-gnome-no-kmscon").value,
            Bool(true)
        );

        let sensel = find(UDEV_SCHEMA, "sensel-i2c-no-runtime-pm");
        assert_eq!(sensel.value, Bool(true));
        assert_eq!(sensel.effect, Reboot);

        let goodix = find(UDEV_SCHEMA, "goodix-fprint-no-autosuspend");
        assert_eq!(goodix.value, Bool(true));
        assert_eq!(goodix.effect, Immediate);

        let vc_font = find(VCONSOLE_SCHEMA, "font");
        assert_eq!(vc_font.value, Str(Cow::Borrowed("latarcyrheb-sun32")));
        assert_eq!(vc_font.effect, Immediate);

        let sudo_fp_ok = find(PAM_SCHEMA, "sudo-fingerprint-ok");
        assert_eq!(sudo_fp_ok.value, Bool(true));
        assert_eq!(sudo_fp_ok.effect, Immediate);
    }

    #[test]
    fn flatpak_and_fedora_codecs_ordering_and_values() {
        let pos = |schema, key| {
            SETTINGS
                .iter()
                .position(|s| s.schema == schema && s.key == key)
                .unwrap_or_else(|| panic!("missing setting {schema} {key}"))
        };
        assert!(pos(FLATPAK_SCHEMA, "flathub") < pos(FLATPAK_SCHEMA, "fedora-remote"));
        let rpmfusion = pos(FEDORA_CODECS_SCHEMA, "rpmfusion");
        assert!(rpmfusion < pos(FEDORA_CODECS_SCHEMA, "ffmpeg"));
        assert!(rpmfusion < pos(FEDORA_CODECS_SCHEMA, "gstreamer"));
        assert!(rpmfusion < pos(FEDORA_CODECS_SCHEMA, "vaapi-intel"));
        assert!(rpmfusion < pos(FEDORA_CODECS_SCHEMA, "vaapi-amd"));
        assert!(rpmfusion < pos(FEDORA_CODECS_SCHEMA, "gamescope-steam"));
        assert_eq!(
            SETTINGS[pos(FEDORA_CODECS_SCHEMA, "networkmanager-secrets-fix")].effect,
            Reboot
        );
        assert!(
            pos(FEDORA_CODECS_SCHEMA, "gamescope-steam") < pos(SYSTEMD_SCHEMA, "vt10-gamescope")
        );
    }

    #[test]
    fn workspaces_and_startup_values_match_spec() {
        let find = |schema, key| {
            SETTINGS
                .iter()
                .find(|s| s.schema == schema && s.key == key)
                .unwrap_or_else(|| panic!("missing setting {schema} {key}"))
        };
        assert_eq!(find(MUTTER_SCHEMA, "dynamic-workspaces").value, Bool(false));
        let num_ws = find(WM_PREFS_SCHEMA, "num-workspaces");
        assert_eq!(num_ws.value, Int(4));
        assert_eq!(num_ws.matching, Match::AtLeast);
        assert!(num_ws.satisfied_by(&Int(4)));
        assert!(num_ws.satisfied_by(&Int(6)));
        assert!(!num_ws.satisfied_by(&Int(2)));

        assert_eq!(find(STARTUP_SCHEMA, "kukka").value, Uint(1));
        assert_eq!(find(STARTUP_SCHEMA, "telegram").value, Uint(2));
        assert_eq!(find(STARTUP_SCHEMA, "whatsapp").value, Uint(2));
        assert_eq!(find(STARTUP_SCHEMA, "slack").value, Uint(2));
        assert_eq!(find(STARTUP_SCHEMA, "vesktop").value, Uint(2));
        assert_eq!(find(STARTUP_SCHEMA, "shotteri").value, Bool(true));
        assert_eq!(
            find(STARTUP_SCHEMA, "workspace-extension").value,
            Bool(true)
        );
    }

    #[test]
    fn firewall_ordering_and_values_match_spec() {
        let pos = |key| {
            SETTINGS
                .iter()
                .position(|s| s.schema == FIREWALL_SCHEMA && s.key == key)
                .unwrap_or_else(|| panic!("missing firewall setting {key}"))
        };
        let enabled_pos = pos("enabled");
        let zone_pos = pos("default-zone");
        assert!(enabled_pos < zone_pos);
        assert_eq!(SETTINGS[enabled_pos].value, Bool(true));
        assert_eq!(SETTINGS[zone_pos].value, Str(Cow::Borrowed("drop")));
    }

    #[test]
    fn sound_and_quiet_volume_bindings_ordering_and_values() {
        let find = |schema, key| {
            SETTINGS
                .iter()
                .position(|s| s.schema == schema && s.key == key)
                .unwrap_or_else(|| panic!("missing setting {schema} {key}"))
        };

        let event_sounds = find(SOUND_SCHEMA, "event-sounds");
        assert_eq!(SETTINGS[event_sounds].value, Bool(false));
        assert_eq!(SETTINGS[event_sounds].effect, Immediate);

        for (noisy, quiet, expected) in [
            (
                "volume-up-static",
                "volume-up-quiet-static",
                VOLUME_UP_QUIET_KEYS,
            ),
            (
                "volume-down-static",
                "volume-down-quiet-static",
                VOLUME_DOWN_QUIET_KEYS,
            ),
            (
                "volume-mute-static",
                "volume-mute-quiet-static",
                VOLUME_MUTE_QUIET_KEYS,
            ),
        ] {
            let noisy_pos = find(MEDIA_KEYS_SCHEMA, noisy);
            let quiet_pos = find(MEDIA_KEYS_SCHEMA, quiet);
            assert!(
                noisy_pos < quiet_pos,
                "{noisy} must precede {quiet} so gsd-media-keys ungrabs before grabbing"
            );
            assert_eq!(
                SETTINGS[noisy_pos].value,
                StrArray(Cow::Borrowed(EMPTY_STR_ARRAY))
            );
            assert_eq!(SETTINGS[quiet_pos].value, StrArray(Cow::Borrowed(expected)));
            assert_eq!(SETTINGS[noisy_pos].effect, Immediate);
            assert_eq!(SETTINGS[quiet_pos].effect, Immediate);
        }
    }

    #[test]
    fn local_mail_ordering_and_values() {
        let pos = |key| {
            SETTINGS
                .iter()
                .position(|s| s.schema == LOCAL_MAIL_SCHEMA && s.key == key)
                .unwrap_or_else(|| panic!("missing local-mail setting {key}"))
        };
        let packages_pos = pos("packages");
        let opensmtpd_pos = pos("opensmtpd-local-only");
        let zsh_pos = pos("zsh-inbox-banner");
        assert!(packages_pos < opensmtpd_pos);
        for idx in [packages_pos, opensmtpd_pos, zsh_pos] {
            assert_eq!(SETTINGS[idx].value, Bool(true));
            assert_eq!(SETTINGS[idx].matching, Match::Exact);
            assert_eq!(SETTINGS[idx].effect, Immediate);
        }
    }

    #[test]
    fn localsearch_values_match_spec() {
        let find = |key| {
            SETTINGS
                .iter()
                .find(|s| s.schema == TRACKER_MINER_FILES_SCHEMA && s.key == key)
                .unwrap_or_else(|| panic!("missing tracker setting {key}"))
        };
        for (key, expected) in [
            (
                "index-recursive-directories",
                StrArray(Cow::Borrowed(EMPTY_STR_ARRAY)),
            ),
            (
                "index-single-directories",
                StrArray(Cow::Borrowed(EMPTY_STR_ARRAY)),
            ),
            ("enable-monitors", Bool(false)),
            ("crawling-interval", Int(-2)),
        ] {
            let s = find(key);
            assert_eq!(s.value, expected);
            assert_eq!(s.matching, Match::Exact);
            assert_eq!(s.effect, Immediate);
        }
    }

    #[test]
    fn viewer_3d_values_match_spec() {
        for key in ["f3d", "exhibit", "sushi-plugin"] {
            let s = SETTINGS
                .iter()
                .find(|s| s.schema == VIEWER_3D_SCHEMA && s.key == key)
                .unwrap_or_else(|| panic!("missing 3d-viewer setting {key}"));
            assert_eq!(s.value, Bool(true));
            assert_eq!(s.matching, Match::Exact);
            assert_eq!(s.effect, Immediate);
        }
    }

    #[test]
    fn firefox_values_match_spec() {
        let s = SETTINGS
            .iter()
            .find(|s| s.schema == FIREFOX_SCHEMA && s.key == "profile-themes")
            .expect("missing firefox profile-themes setting");
        assert_eq!(s.value, Bool(true));
        assert_eq!(s.matching, Match::Exact);
        assert_eq!(s.effect, RelaunchApps);
    }
}
