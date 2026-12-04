//! Preference storage abstraction. The real backends talk to GSettings and Linux sysctl;
//! unit tests use the in-memory fake.

mod gsettings;
#[cfg(test)]
pub mod memory;
pub mod sysctl;

pub use gsettings::GSettings;
pub use sysctl::Sysctl;

use crate::error::Result;
use crate::settings::SYSCTL_SCHEMA;
use crate::value::Value;

/// Minimal preferences backend.
pub trait Prefs {
    /// Current value, or `None` if the key is not set.
    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>>;
    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()>;
}

/// Dispatches `sysctl` settings to [`Sysctl`] and all other schemas to [`GSettings`].
#[derive(Debug, Default)]
pub struct SystemPrefs {
    gsettings: GSettings,
    sysctl: Sysctl,
}

impl SystemPrefs {
    pub fn new() -> Self {
        Self {
            gsettings: GSettings::new(),
            sysctl: Sysctl::new(),
        }
    }

    pub fn with_backends(gsettings: GSettings, sysctl: Sysctl) -> Self {
        Self { gsettings, sysctl }
    }
}

impl Prefs for SystemPrefs {
    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema == SYSCTL_SCHEMA {
            self.sysctl.read(schema, key)
        } else {
            self.gsettings.read(schema, key)
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema == SYSCTL_SCHEMA {
            self.sysctl.write(schema, key, value)
        } else {
            self.gsettings.write(schema, key, value)
        }
    }
}
