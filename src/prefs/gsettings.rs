//! Real GSettings backend using the `gsettings` CLI.
//!
//! Each write is verified by reading the key back so silently rejected writes
//! (such as dconf system locks) are caught and reported.

use super::Prefs;
use crate::error::{Error, Result};
use crate::gvariant;
use crate::value::Value;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Default)]
pub struct GSettings {
    /// Optional isolated directory for tests (`GSETTINGS_BACKEND=keyfile`, `XDG_CONFIG_HOME=<dir>`).
    /// When `None`, `gsettings` uses the current desktop session's default backend (dconf).
    keyfile_dir: Option<PathBuf>,
}

impl GSettings {
    pub fn new() -> Self {
        Self { keyfile_dir: None }
    }

    /// Creates a backend isolated to a keyfile under `dir`, never touching the user's dconf database.
    pub fn with_keyfile_dir(dir: impl Into<PathBuf>) -> Self {
        Self {
            keyfile_dir: Some(dir.into()),
        }
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let mut cmd = Command::new("gsettings");
        cmd.args(args);
        if let Some(dir) = &self.keyfile_dir {
            cmd.env("GSETTINGS_BACKEND", "keyfile")
                .env("XDG_CONFIG_HOME", dir);
        }

        let output = cmd.output().map_err(|err| {
            if err.kind() == ErrorKind::NotFound {
                Error("gsettings-komentoa ei löytynyt (asenna glib2 / libglib2.0-bin)".into())
            } else {
                Error(format!("gsettings-komennon ajo epäonnistui: {err}"))
            }
        })?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if stderr.is_empty() {
                Err(Error(format!(
                    "gsettings palautti virheen {}",
                    output.status
                )))
            } else {
                Err(Error(stderr))
            }
        }
    }
}

impl Prefs for GSettings {
    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        let stdout = self.run(&["get", schema, key])?;
        Ok(Some(gvariant::parse(&stdout)))
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        let literal = gvariant::format(value)?;
        self.run(&["set", schema, key, &literal])?;

        match self.read(schema, key)? {
            Some(actual) if actual.satisfies(value) => Ok(()),
            Some(actual) => Err(Error(format!(
                "kirjoitus ei jäänyt voimaan (arvo lukiessa: {actual})"
            ))),
            None => Err(Error("kirjoitus ei jäänyt voimaan (arvo puuttuu)".into())),
        }
    }
}
