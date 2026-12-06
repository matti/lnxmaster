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

const KEYBOARD_SCHEMA: &str = "org.gnome.desktop.peripherals.keyboard";
const TOUCHPAD_SCHEMA: &str = "org.gnome.desktop.peripherals.touchpad";
const POWER_SCHEMA: &str = "org.gnome.settings-daemon.plugins.power";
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

use Effect::{Immediate, Reboot, RelaunchApps, Relogin};
use Value::{Bool, Int, Str, Uint};

#[rustfmt::skip]
pub const SETTINGS: &[Setting] = &[
    // Keyboard repeat: live in GNOME over dconf/GSettings, no logout needed.
    keyboard("repeat", Bool(true), Immediate, "Key repeat enabled"),
    keyboard("delay", Uint(225), Immediate, "Delay before repeat: 225 ms (GNOME default 500 ms)"),
    keyboard("repeat-interval", Uint(25), Immediate, "Key repeat interval: 25 ms (GNOME default 30 ms)"),

    // Touchpad: modern pads have firmware palm detection; libinput DWT locks touches until lift.
    touchpad("disable-while-typing", Bool(false), Immediate, "Disable touchpad while typing: off (GNOME default true)"),

    // Power: never suspend automatically when idle; suspending is up to the user.
    power("sleep-inactive-ac-type", Str(Cow::Borrowed("nothing")), Immediate, "Disable automatic suspend on AC power"),
    power("sleep-inactive-battery-type", Str(Cow::Borrowed("nothing")), Immediate, "Disable automatic suspend on battery"),

    // Workspaces: fixed workspaces so startup apps have dedicated slots 1..4 on login.
    mutter("dynamic-workspaces", Bool(false), Immediate, "Use fixed workspaces instead of dynamic workspaces"),
    wm_pref_min("num-workspaces", Int(4), Immediate, "Fixed workspaces: at least 4"),

    // Startup apps: launch at login and place on dedicated workspaces (login only).
    startup("kukka", Uint(1), Relogin, "Autostart kukka on workspace 1 at login"),
    startup("telegram", Uint(2), Relogin, "Autostart Telegram on workspace 2 at login"),
    startup("whatsapp", Uint(3), Relogin, "Autostart WhatsApp (Karere) on workspace 3 at login"),
    startup("slack", Uint(4), Relogin, "Autostart Slack on workspace 4 at login"),
    startup("shotteri", Bool(true), Relogin, "Autostart Shotteri hidden in the background for instant capture"),
    startup("workspace-extension", Bool(true), Relogin, "Install and enable GNOME Shell login workspace placement extension"),

    // Kernel limits and recovery:
    // - Linux default 128 inotify instances is easily exhausted by terminals, IDEs and agents.
    // - SysRq 244 enables sync, remount-ro, reboot/poweroff, and kill (REISUB) if a driver locks up.
    sysctl_min("fs.inotify.max_user_instances", Uint(1024), Immediate, "Inotify instances per user: at least 1024 (Linux default 128)"),
    sysctl("kernel.sysrq", Uint(244), Immediate, "SysRq bitmask: 244 (enable emergency REISUB recovery)"),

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
    systemd("modemmanager-fast-stop", Bool(true), Immediate, "Cap ModemManager stop timeout to 10s without abort coredump"),
    systemd("vt9-raw-getty", Bool(true), Immediate, "Dedicate vt9 (last VT) to raw agetty text rescue shell (no kmscon or graphics)"),
    systemd("vt3-bareland", Bool(true), Immediate, "Dedicate vt3 to bareland HMI compositor (mask kmsconvt@tty3)"),
    systemd("vt-placeholders", Bool(true), Immediate, "Show VT role placeholder banners on vt4..vt9 login consoles"),

    // Virtual console: readable 16x32 HiDPI fallback font in /etc/vconsole.conf so raw fbcon
    // (rescue shell, SAK fallback, shutdown screen) is legible on high-DPI displays.
    vconsole("font", Str(Cow::Borrowed("latarcyrheb-sun32")), Immediate, "Virtual console font: latarcyrheb-sun32 (16x32 HiDPI fallback font)"),

    // User groups: keep /dev/snd/* audio device access across VT switches so WirePlumber
    // does not tear down ALSA or flash a mic-mute OSD when returning from an unlogged-in VT.
    user_group("audio", Bool(true), Relogin, "Add user to audio group (keep audio access across VT switches)"),

    // Hardware power-management quirks (auto-skipped when matching hardware is absent):
    // - Intel DesignWare I2C hosting Sensel haptic touchpad can lock up with controller timed out
    //   across runtime suspend / D3cold transitions.
    udev("sensel-i2c-no-runtime-pm", Bool(true), Reboot, "Disable runtime PM and D3cold on Intel DesignWare I2C hosting Sensel touchpad"),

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

    // VT10 Steam Deck Game Mode: runs after gamescope-steam so a single lnxmaster run installs
    // the packages and immediately enables on-demand gamescope on tty10.
    systemd("vt10-gamescope", Bool(true), Immediate, "Dedicate vt10 to on-demand Steam Deck Game Mode (gamescope + steam -gamepadui)"),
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
        assert_eq!(get("disable-while-typing"), Some(&Bool(false)));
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

        let sensel = find(UDEV_SCHEMA, "sensel-i2c-no-runtime-pm");
        assert_eq!(sensel.value, Bool(true));
        assert_eq!(sensel.effect, Reboot);

        let vc_font = find(VCONSOLE_SCHEMA, "font");
        assert_eq!(vc_font.value, Str(Cow::Borrowed("latarcyrheb-sun32")));
        assert_eq!(vc_font.effect, Immediate);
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
        assert_eq!(find(STARTUP_SCHEMA, "whatsapp").value, Uint(3));
        assert_eq!(find(STARTUP_SCHEMA, "slack").value, Uint(4));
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
}
