//! Preference storage abstraction. The real backend talks to GSettings;
//! unit tests use the in-memory fake.

mod gsettings;
#[cfg(test)]
pub mod memory;

pub use gsettings::GSettings;

use crate::error::Result;
use crate::value::Value;

/// Minimal preferences backend.
pub trait Prefs {
    /// Current value, or `None` if the key is not set.
    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>>;
    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()>;
}
