//! In-memory fake backend for unit tests.

use super::Prefs;
use crate::error::{Error, Result};
use crate::value::Value;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct MemoryPrefs {
    pub values: HashMap<(String, String), Value>,
    /// Keys whose writes fail, to exercise error paths.
    pub failing_keys: HashSet<String>,
    /// Keys whose reads fail, to exercise read error paths.
    pub failing_reads: HashSet<String>,
    /// Keys skipped with a reason, to exercise non-applicable setting paths.
    pub skipped_keys: HashMap<String, String>,
    pub writes: usize,
}

impl MemoryPrefs {
    pub fn with(mut self, schema: &str, key: &str, value: Value) -> Self {
        self.values
            .insert((schema.to_owned(), key.to_owned()), value);
        self
    }

    pub fn get(&self, schema: &str, key: &str) -> Option<&Value> {
        self.values.get(&(schema.to_owned(), key.to_owned()))
    }
}

impl Prefs for MemoryPrefs {
    fn skip_reason(&self, _schema: &str, key: &str) -> Option<String> {
        self.skipped_keys.get(key).cloned()
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if self.failing_reads.contains(key) {
            return Err(Error(format!("simulated read error: {key}")));
        }
        Ok(self.get(schema, key).cloned())
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if self.failing_keys.contains(key) {
            return Err(Error(format!("simulated error: {key}")));
        }
        self.writes += 1;
        self.values
            .insert((schema.to_owned(), key.to_owned()), value.clone());
        Ok(())
    }
}
