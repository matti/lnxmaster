//! Preference storage abstraction. The real backends talk to GSettings, Linux sysctl,
//! Flatpak, Fedora multimedia codecs, and startup apps; unit tests use the in-memory fake.

pub mod fedora_codecs;
pub mod flatpak;
mod gsettings;
#[cfg(test)]
pub mod memory;
pub mod startup;
pub mod sysctl;

pub use fedora_codecs::FedoraCodecs;
pub use flatpak::Flatpak;
pub use gsettings::GSettings;
pub use startup::Startup;
pub use sysctl::Sysctl;

use crate::error::Result;
use crate::settings::{FEDORA_CODECS_SCHEMA, FLATPAK_SCHEMA, STARTUP_SCHEMA, SYSCTL_SCHEMA};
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

/// Dispatches `sysctl`, `flatpak`, `fedora-codecs`, and `startup` settings to their
/// dedicated backends and all other schemas to [`GSettings`].
#[derive(Debug, Default)]
pub struct SystemPrefs {
    gsettings: GSettings,
    sysctl: Sysctl,
    flatpak: Flatpak,
    fedora_codecs: FedoraCodecs,
    startup: Startup,
}

impl SystemPrefs {
    pub fn new() -> Self {
        Self {
            gsettings: GSettings::new(),
            sysctl: Sysctl::new(),
            flatpak: Flatpak::new(),
            fedora_codecs: FedoraCodecs::new(),
            startup: Startup::new(),
        }
    }

    pub fn with_backends(
        gsettings: GSettings,
        sysctl: Sysctl,
        flatpak: Flatpak,
        fedora_codecs: FedoraCodecs,
        startup: Startup,
    ) -> Self {
        Self {
            gsettings,
            sysctl,
            flatpak,
            fedora_codecs,
            startup,
        }
    }
}

impl Prefs for SystemPrefs {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        match schema {
            SYSCTL_SCHEMA => self.sysctl.skip_reason(schema, key),
            FLATPAK_SCHEMA => self.flatpak.skip_reason(schema, key),
            FEDORA_CODECS_SCHEMA => self.fedora_codecs.skip_reason(schema, key),
            STARTUP_SCHEMA => self.startup.skip_reason(schema, key),
            _ => self.gsettings.skip_reason(schema, key),
        }
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        match schema {
            SYSCTL_SCHEMA => self.sysctl.read(schema, key),
            FLATPAK_SCHEMA => self.flatpak.read(schema, key),
            FEDORA_CODECS_SCHEMA => self.fedora_codecs.read(schema, key),
            STARTUP_SCHEMA => self.startup.read(schema, key),
            _ => self.gsettings.read(schema, key),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        match schema {
            SYSCTL_SCHEMA => self.sysctl.write(schema, key, value),
            FLATPAK_SCHEMA => self.flatpak.write(schema, key, value),
            FEDORA_CODECS_SCHEMA => self.fedora_codecs.write(schema, key, value),
            STARTUP_SCHEMA => self.startup.write(schema, key, value),
            _ => self.gsettings.write(schema, key, value),
        }
    }
}
