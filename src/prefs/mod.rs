//! Preference storage abstraction. The real backends talk to GSettings, Linux sysctl,
//! systemd drop-ins, virtual console (`vconsole.conf`), user groups (`/etc/group`), udev rules,
//! firewalld, Flatpak, Fedora multimedia codecs, and startup apps; unit tests use the in-memory
//! fake.

pub mod display;
pub mod fedora_codecs;
pub mod firefox;
pub mod firewall;
pub mod flatpak;
pub mod groups;
pub mod gsettings;
pub mod local_mail;
#[cfg(test)]
pub mod memory;
pub mod modprobe;
pub mod pam;
pub mod startup;
pub mod sysctl;
pub mod systemd;
pub mod udev;
pub mod vconsole;
pub mod viewer_3d;

pub use display::Display;
pub use fedora_codecs::FedoraCodecs;
pub use firefox::Firefox;
pub use firewall::Firewall;
pub use flatpak::Flatpak;
pub use groups::Groups;
pub use gsettings::GSettings;
pub use local_mail::LocalMail;
pub use modprobe::Modprobe;
pub use pam::Pam;
pub use startup::Startup;
pub use sysctl::Sysctl;
pub use systemd::Systemd;
pub use udev::Udev;
pub use vconsole::Vconsole;
pub use viewer_3d::Viewer3d;

use crate::error::Result;
use crate::settings::{
    DISPLAY_SCHEMA, FEDORA_CODECS_SCHEMA, FIREFOX_SCHEMA, FIREWALL_SCHEMA, FLATPAK_SCHEMA,
    GROUPS_SCHEMA, LOCAL_MAIL_SCHEMA, MODPROBE_SCHEMA, PAM_SCHEMA, STARTUP_SCHEMA, SYSCTL_SCHEMA,
    SYSTEMD_SCHEMA, UDEV_SCHEMA, VCONSOLE_SCHEMA, VIEWER_3D_SCHEMA,
};
use crate::value::Value;

/// Minimal preferences backend.
pub trait Prefs {
    /// Optional reason why this setting does not apply to the current system.
    fn skip_reason(&self, _schema: &str, _key: &str) -> Option<String> {
        None
    }
    /// Current value, or `None` if the key is not set.
    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>>;
    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()>;
}

/// Dispatches `sysctl`, `modprobe`, `systemd`, `vconsole`, `groups`, `udev`, `firewall`,
/// `flatpak`, `fedora-codecs`, and `startup` settings to their dedicated backends and all other
/// schemas to [`GSettings`].
#[derive(Debug, Default)]
pub struct SystemPrefs {
    gsettings: GSettings,
    sysctl: Sysctl,
    modprobe: Modprobe,
    systemd: Systemd,
    vconsole: Vconsole,
    groups: Groups,
    udev: Udev,
    firewall: Firewall,
    flatpak: Flatpak,
    fedora_codecs: FedoraCodecs,
    startup: Startup,
    display: Display,
    pam: Pam,
    local_mail: LocalMail,
    viewer_3d: Viewer3d,
    firefox: Firefox,
}

impl SystemPrefs {
    pub fn new() -> Self {
        Self {
            gsettings: GSettings::new(),
            sysctl: Sysctl::new(),
            modprobe: Modprobe::new(),
            systemd: Systemd::new(),
            vconsole: Vconsole::new(),
            groups: Groups::new(),
            udev: Udev::new(),
            firewall: Firewall::new(),
            flatpak: Flatpak::new(),
            fedora_codecs: FedoraCodecs::new(),
            startup: Startup::new(),
            display: Display::new(),
            pam: Pam::new(),
            local_mail: LocalMail::new(),
            viewer_3d: Viewer3d::new(),
            firefox: Firefox::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_backends(
        gsettings: GSettings,
        sysctl: Sysctl,
        modprobe: Modprobe,
        systemd: Systemd,
        vconsole: Vconsole,
        groups: Groups,
        udev: Udev,
        firewall: Firewall,
        flatpak: Flatpak,
        fedora_codecs: FedoraCodecs,
        startup: Startup,
        display: Display,
        pam: Pam,
        local_mail: LocalMail,
        viewer_3d: Viewer3d,
        firefox: Firefox,
    ) -> Self {
        Self {
            gsettings,
            sysctl,
            modprobe,
            systemd,
            vconsole,
            groups,
            udev,
            firewall,
            flatpak,
            fedora_codecs,
            startup,
            display,
            pam,
            local_mail,
            viewer_3d,
            firefox,
        }
    }
}

impl Prefs for SystemPrefs {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        match schema {
            SYSCTL_SCHEMA => self.sysctl.skip_reason(schema, key),
            MODPROBE_SCHEMA => self.modprobe.skip_reason(schema, key),
            SYSTEMD_SCHEMA => self.systemd.skip_reason(schema, key),
            VCONSOLE_SCHEMA => self.vconsole.skip_reason(schema, key),
            GROUPS_SCHEMA => self.groups.skip_reason(schema, key),
            UDEV_SCHEMA => self.udev.skip_reason(schema, key),
            FIREWALL_SCHEMA => self.firewall.skip_reason(schema, key),
            FLATPAK_SCHEMA => self.flatpak.skip_reason(schema, key),
            FEDORA_CODECS_SCHEMA => self.fedora_codecs.skip_reason(schema, key),
            STARTUP_SCHEMA => self.startup.skip_reason(schema, key),
            DISPLAY_SCHEMA => self.display.skip_reason(schema, key),
            PAM_SCHEMA => self.pam.skip_reason(schema, key),
            LOCAL_MAIL_SCHEMA => self.local_mail.skip_reason(schema, key),
            VIEWER_3D_SCHEMA => self.viewer_3d.skip_reason(schema, key),
            FIREFOX_SCHEMA => self.firefox.skip_reason(schema, key),
            _ => self.gsettings.skip_reason(schema, key),
        }
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        match schema {
            SYSCTL_SCHEMA => self.sysctl.read(schema, key),
            MODPROBE_SCHEMA => self.modprobe.read(schema, key),
            SYSTEMD_SCHEMA => self.systemd.read(schema, key),
            VCONSOLE_SCHEMA => self.vconsole.read(schema, key),
            GROUPS_SCHEMA => self.groups.read(schema, key),
            UDEV_SCHEMA => self.udev.read(schema, key),
            FIREWALL_SCHEMA => self.firewall.read(schema, key),
            FLATPAK_SCHEMA => self.flatpak.read(schema, key),
            FEDORA_CODECS_SCHEMA => self.fedora_codecs.read(schema, key),
            STARTUP_SCHEMA => self.startup.read(schema, key),
            DISPLAY_SCHEMA => self.display.read(schema, key),
            PAM_SCHEMA => self.pam.read(schema, key),
            LOCAL_MAIL_SCHEMA => self.local_mail.read(schema, key),
            VIEWER_3D_SCHEMA => self.viewer_3d.read(schema, key),
            FIREFOX_SCHEMA => self.firefox.read(schema, key),
            _ => self.gsettings.read(schema, key),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        match schema {
            SYSCTL_SCHEMA => self.sysctl.write(schema, key, value),
            MODPROBE_SCHEMA => self.modprobe.write(schema, key, value),
            SYSTEMD_SCHEMA => self.systemd.write(schema, key, value),
            VCONSOLE_SCHEMA => self.vconsole.write(schema, key, value),
            GROUPS_SCHEMA => self.groups.write(schema, key, value),
            UDEV_SCHEMA => self.udev.write(schema, key, value),
            FIREWALL_SCHEMA => self.firewall.write(schema, key, value),
            FLATPAK_SCHEMA => self.flatpak.write(schema, key, value),
            FEDORA_CODECS_SCHEMA => self.fedora_codecs.write(schema, key, value),
            STARTUP_SCHEMA => self.startup.write(schema, key, value),
            DISPLAY_SCHEMA => self.display.write(schema, key, value),
            PAM_SCHEMA => self.pam.write(schema, key, value),
            LOCAL_MAIL_SCHEMA => self.local_mail.write(schema, key, value),
            VIEWER_3D_SCHEMA => self.viewer_3d.write(schema, key, value),
            FIREFOX_SCHEMA => self.firefox.write(schema, key, value),
            _ => self.gsettings.write(schema, key, value),
        }
    }
}
