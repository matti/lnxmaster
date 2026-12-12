//! Startup applications and login workspace placement backend.
//!
//! Manages XDG autostart entries under `~/.config/autostart` and installs/enables
//! lnxmaster's lightweight GNOME Shell extension (`lnxmaster@matti.github.io`) that
//! places each configured app onto its assigned workspace once at login.

use super::Prefs;
use crate::error::{Error, Result};
use crate::gvariant;
use crate::settings::STARTUP_SCHEMA;
use crate::value::Value;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const EXTENSION_UUID: &str = "lnxmaster@matti.github.io";
pub const EXTENSION_KEY: &str = "workspace-extension";

const GNOME_SHELL_SCHEMA: &str = "org.gnome.shell";

pub const EXTENSION_METADATA: &str = include_str!("../../gnome-extension/metadata.json");
pub const EXTENSION_JS: &str = include_str!("../../gnome-extension/extension.js");
pub const EXTENSION_IMPL_JS: &str = include_str!("../../gnome-extension/impl.js");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupApp {
    pub key: &'static str,
    pub name: &'static str,
    pub app_id: &'static str,
    pub desktop_id: &'static str,
    pub wm_classes: &'static [&'static str],
    /// Extra command-line arguments appended to the resolved `Exec` (e.g. `"--hidden"`).
    /// Non-empty `extra_args` with empty `wm_classes` denotes a windowless background autostart
    /// app configured with `Value::Bool(true)` instead of a workspace number.
    pub extra_args: &'static str,
}

impl StartupApp {
    pub const fn is_background(&self) -> bool {
        self.wm_classes.is_empty()
    }
}

pub const STARTUP_APPS: &[StartupApp] = &[
    StartupApp {
        key: "kukka",
        name: "kukka",
        app_id: "dev.kukka.Kukka",
        desktop_id: "dev.kukka.Kukka.desktop",
        wm_classes: &["dev.kukka.Kukka", "kukka"],
        extra_args: "",
    },
    StartupApp {
        key: "telegram",
        name: "Telegram",
        app_id: "org.telegram.desktop",
        desktop_id: "org.telegram.desktop.desktop",
        wm_classes: &["org.telegram.desktop", "TelegramDesktop"],
        extra_args: "",
    },
    StartupApp {
        key: "whatsapp",
        name: "Karere",
        app_id: "io.github.tobagin.karere",
        desktop_id: "io.github.tobagin.karere.desktop",
        wm_classes: &["io.github.tobagin.karere", "karere"],
        extra_args: "",
    },
    StartupApp {
        key: "slack",
        name: "Slack",
        app_id: "com.slack.Slack",
        desktop_id: "com.slack.Slack.desktop",
        wm_classes: &["com.slack.Slack", "Slack"],
        extra_args: "",
    },
    StartupApp {
        key: "vesktop",
        name: "Vesktop",
        app_id: "dev.vencord.Vesktop",
        desktop_id: "dev.vencord.Vesktop.desktop",
        wm_classes: &["dev.vencord.Vesktop", "vesktop"],
        extra_args: "",
    },
    StartupApp {
        key: "shotteri",
        name: "Shotteri",
        app_id: "software.finerthings.Shotteri",
        desktop_id: "software.finerthings.Shotteri.desktop",
        wm_classes: &[],
        extra_args: "--hidden",
    },
];

pub fn find_startup_app(key: &str) -> Option<&'static StartupApp> {
    STARTUP_APPS.iter().find(|a| a.key == key)
}

#[derive(Debug)]
pub struct Startup {
    autostart_dir: PathBuf,
    extensions_dir: PathBuf,
    app_dirs: Vec<PathBuf>,
    gsettings_keyfile_dir: Option<PathBuf>,
    gsettings_schema_dir: Option<PathBuf>,
    run_gnome_extensions: bool,
}

impl Default for Startup {
    fn default() -> Self {
        Self::new()
    }
}

impl Startup {
    pub fn new() -> Self {
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let config_home = env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let data_home = env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));

        Self {
            autostart_dir: config_home.join("autostart"),
            extensions_dir: data_home.join("gnome-shell/extensions"),
            app_dirs: vec![
                data_home.join("applications"),
                data_home.join("flatpak/exports/share/applications"),
                PathBuf::from("/var/lib/flatpak/exports/share/applications"),
                PathBuf::from("/usr/share/applications"),
            ],
            gsettings_keyfile_dir: None,
            gsettings_schema_dir: None,
            run_gnome_extensions: true,
        }
    }

    /// Creates a backend isolated to test directories and a test GSettings environment,
    /// never touching the user's real autostart files, GNOME extensions, or dconf database.
    pub fn with_test_env(
        autostart_dir: impl Into<PathBuf>,
        extensions_dir: impl Into<PathBuf>,
        app_dirs: Vec<PathBuf>,
        gsettings_keyfile_dir: Option<PathBuf>,
        gsettings_schema_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            autostart_dir: autostart_dir.into(),
            extensions_dir: extensions_dir.into(),
            app_dirs,
            gsettings_keyfile_dir,
            gsettings_schema_dir,
            run_gnome_extensions: false,
        }
    }

    pub fn extension_dir(&self) -> PathBuf {
        self.extensions_dir.join(EXTENSION_UUID)
    }

    fn find_installed_desktop(&self, desktop_id: &str) -> Option<PathBuf> {
        self.app_dirs
            .iter()
            .map(|dir| dir.join(desktop_id))
            .find(|path| path.is_file())
    }

    fn resolve_app_exec(&self, app: &StartupApp) -> Result<String> {
        let desktop_path = self
            .find_installed_desktop(app.desktop_id)
            .ok_or_else(|| Error(format!("{} is not installed", app.app_id)))?;
        let contents = fs::read_to_string(&desktop_path)
            .map_err(|err| Error(format!("failed to read {}: {err}", desktop_path.display())))?;
        let base = resolve_exec_from_desktop(&contents, app.app_id);
        if app.extra_args.is_empty() {
            Ok(base)
        } else {
            Ok(format!("{base} {}", app.extra_args))
        }
    }

    fn run_gsettings(&self, args: &[&str]) -> Result<String> {
        let mut cmd = Command::new("gsettings");
        cmd.args(args);
        if let Some(dir) = &self.gsettings_keyfile_dir {
            cmd.env("GSETTINGS_BACKEND", "keyfile")
                .env("XDG_CONFIG_HOME", dir);
        }
        if let Some(schema_dir) = &self.gsettings_schema_dir {
            cmd.env("GSETTINGS_SCHEMA_DIR", schema_dir);
        }

        let output = cmd.output().map_err(|err| {
            if err.kind() == ErrorKind::NotFound {
                Error("gsettings command not found (install glib2 / libglib2.0-bin)".into())
            } else {
                Error(format!("failed to run gsettings: {err}"))
            }
        })?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if stderr.is_empty() {
                Err(Error(format!("gsettings exited with {}", output.status)))
            } else {
                Err(Error(stderr))
            }
        }
    }

    fn has_gnome_shell_schema(&self) -> bool {
        self.run_gsettings(&["list-keys", GNOME_SHELL_SCHEMA])
            .is_ok()
    }

    fn extension_files_match(&self) -> bool {
        let dir = self.extension_dir();
        let meta_ok =
            fs::read_to_string(dir.join("metadata.json")).is_ok_and(|s| s == EXTENSION_METADATA);
        let js_ok = fs::read_to_string(dir.join("extension.js")).is_ok_and(|s| s == EXTENSION_JS);
        let impl_ok = fs::read_to_string(dir.join("impl.js")).is_ok_and(|s| s == EXTENSION_IMPL_JS);
        meta_ok && js_ok && impl_ok
    }

    fn read_extension_enabled(&self) -> Result<bool> {
        if !self.extension_files_match() {
            return Ok(false);
        }
        let user_disabled_raw =
            self.run_gsettings(&["get", GNOME_SHELL_SCHEMA, "disable-user-extensions"])?;
        if gvariant::parse(&user_disabled_raw) != Value::Bool(false) {
            return Ok(false);
        }

        let enabled_raw = self.run_gsettings(&["get", GNOME_SHELL_SCHEMA, "enabled-extensions"])?;
        let enabled = gvariant::parse_str_array(&enabled_raw)?;
        if !enabled.iter().any(|u| u == EXTENSION_UUID) {
            return Ok(false);
        }

        let disabled_raw =
            self.run_gsettings(&["get", GNOME_SHELL_SCHEMA, "disabled-extensions"])?;
        let disabled = gvariant::parse_str_array(&disabled_raw)?;
        Ok(!disabled.iter().any(|u| u == EXTENSION_UUID))
    }

    fn write_extension(&self, desired: bool) -> Result<()> {
        let ext_dir = self.extension_dir();
        if desired {
            fs::create_dir_all(&ext_dir)
                .map_err(|err| Error(format!("failed to create {}: {err}", ext_dir.display())))?;
            write_file(&ext_dir.join("metadata.json"), EXTENSION_METADATA)?;
            write_file(&ext_dir.join("extension.js"), EXTENSION_JS)?;
            write_file(&ext_dir.join("impl.js"), EXTENSION_IMPL_JS)?;

            let user_disabled_raw =
                self.run_gsettings(&["get", GNOME_SHELL_SCHEMA, "disable-user-extensions"])?;
            if gvariant::parse(&user_disabled_raw) != Value::Bool(false) {
                self.run_gsettings(&[
                    "set",
                    GNOME_SHELL_SCHEMA,
                    "disable-user-extensions",
                    "false",
                ])?;
            }

            let disabled_raw =
                self.run_gsettings(&["get", GNOME_SHELL_SCHEMA, "disabled-extensions"])?;
            let disabled = gvariant::parse_str_array(&disabled_raw)?;
            let updated_disabled = remove_extension_uuid(&disabled, EXTENSION_UUID);
            if updated_disabled != disabled {
                let literal = gvariant::format_str_array(&updated_disabled);
                self.run_gsettings(&["set", GNOME_SHELL_SCHEMA, "disabled-extensions", &literal])?;
            }

            let enabled_raw =
                self.run_gsettings(&["get", GNOME_SHELL_SCHEMA, "enabled-extensions"])?;
            let enabled = gvariant::parse_str_array(&enabled_raw)?;
            let updated_enabled = add_extension_uuid(&enabled, EXTENSION_UUID);
            if updated_enabled != enabled {
                let literal = gvariant::format_str_array(&updated_enabled);
                self.run_gsettings(&["set", GNOME_SHELL_SCHEMA, "enabled-extensions", &literal])?;
            }

            if self.run_gnome_extensions {
                // Best effort: if the extension is already active in the running Wayland
                // session, disable it first so extension.js hot-reloads the updated impl.js
                // via its cache-busting dynamic import. On a brand-new install, GNOME Shell
                // discovers user extensions only at the next login.
                let enabled_now = Command::new("gnome-extensions")
                    .args(["list", "--enabled"])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .is_some_and(|o| {
                        String::from_utf8_lossy(&o.stdout)
                            .lines()
                            .any(|line| line.trim() == EXTENSION_UUID)
                    });
                if enabled_now {
                    let _ = Command::new("gnome-extensions")
                        .args(["disable", EXTENSION_UUID])
                        .output();
                }
                let _ = Command::new("gnome-extensions")
                    .args(["enable", EXTENSION_UUID])
                    .output();
            }
        } else {
            let enabled_raw =
                self.run_gsettings(&["get", GNOME_SHELL_SCHEMA, "enabled-extensions"])?;
            let enabled = gvariant::parse_str_array(&enabled_raw)?;
            let updated_enabled = remove_extension_uuid(&enabled, EXTENSION_UUID);
            if updated_enabled != enabled {
                let literal = gvariant::format_str_array(&updated_enabled);
                self.run_gsettings(&["set", GNOME_SHELL_SCHEMA, "enabled-extensions", &literal])?;
            }

            if ext_dir.exists() {
                fs::remove_dir_all(&ext_dir).map_err(|err| {
                    Error(format!("failed to remove {}: {err}", ext_dir.display()))
                })?;
            }
        }

        Ok(())
    }
}

impl Prefs for Startup {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != STARTUP_SCHEMA {
            return None;
        }
        if key == EXTENSION_KEY {
            return if self.has_gnome_shell_schema() {
                None
            } else {
                Some("GNOME Shell not installed".into())
            };
        }
        if let Some(app) = find_startup_app(key) {
            return if self.find_installed_desktop(app.desktop_id).is_some() {
                None
            } else {
                Some(format!("{} not installed", app.app_id))
            };
        }
        None
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != STARTUP_SCHEMA {
            return Err(Error(format!("unsupported startup schema: {schema}")));
        }
        if key == EXTENSION_KEY {
            return Ok(Some(Value::Bool(self.read_extension_enabled()?)));
        }
        let app = find_startup_app(key)
            .ok_or_else(|| Error(format!("unknown startup setting: {key}")))?;
        let expected_exec = self.resolve_app_exec(app)?;
        let path = self.autostart_dir.join(app.desktop_id);
        let contents = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Ok(if app.is_background() {
                    Some(Value::Bool(false))
                } else {
                    None
                });
            }
            Err(err) => {
                return Err(Error(format!("failed to read {}: {err}", path.display())));
            }
        };
        if app.is_background() {
            Ok(Some(Value::Bool(parse_background_autostart(
                &contents,
                &expected_exec,
                app,
            ))))
        } else {
            Ok(parse_autostart_workspace(&contents, &expected_exec, app).map(Value::Uint))
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != STARTUP_SCHEMA {
            return Err(Error(format!("unsupported startup schema: {schema}")));
        }
        if key == EXTENSION_KEY {
            let Value::Bool(desired) = value else {
                return Err(Error(format!(
                    "startup setting {key} requires a boolean value"
                )));
            };
            self.write_extension(*desired)?;
        } else {
            let app = find_startup_app(key)
                .ok_or_else(|| Error(format!("unknown startup setting: {key}")))?;
            let path = self.autostart_dir.join(app.desktop_id);
            if app.is_background() {
                let Value::Bool(desired) = *value else {
                    return Err(Error(format!(
                        "startup setting {key} requires a boolean value"
                    )));
                };
                if desired {
                    let exec = self.resolve_app_exec(app)?;
                    fs::create_dir_all(&self.autostart_dir).map_err(|err| {
                        Error(format!(
                            "failed to create {}: {err}",
                            self.autostart_dir.display()
                        ))
                    })?;
                    let contents = render_background_autostart_desktop(app, &exec);
                    write_file(&path, &contents)?;
                } else if path.exists() {
                    fs::remove_file(&path).map_err(|err| {
                        Error(format!("failed to remove {}: {err}", path.display()))
                    })?;
                }
            } else {
                let Value::Uint(workspace) = *value else {
                    return Err(Error(format!(
                        "startup setting {key} requires an unsigned integer workspace number"
                    )));
                };
                if workspace == 0 {
                    return Err(Error("workspace number must be at least 1".into()));
                }
                let exec = self.resolve_app_exec(app)?;
                fs::create_dir_all(&self.autostart_dir).map_err(|err| {
                    Error(format!(
                        "failed to create {}: {err}",
                        self.autostart_dir.display()
                    ))
                })?;
                let contents = render_autostart_desktop(app, &exec, workspace);
                write_file(&path, &contents)?;
            }
        }

        match self.read(schema, key)? {
            Some(actual) if actual.satisfies(value) => Ok(()),
            Some(actual) => Err(Error(format!(
                "write did not take effect (read back: {actual})"
            ))),
            None => Err(Error("write did not take effect (value missing)".into())),
        }
    }
}

fn write_file(path: &Path, contents: &str) -> Result<()> {
    fs::write(path, contents)
        .map_err(|err| Error(format!("failed to write {}: {err}", path.display())))
}

/// Resolves the command used to launch an app at login from its installed `.desktop` file.
pub fn resolve_exec_from_desktop(desktop_contents: &str, app_id: &str) -> String {
    let mut in_entry = false;
    let mut is_flatpak = false;
    let mut exec_line: Option<&str> = None;

    for raw_line in desktop_contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "X-Flatpak" if !v.trim().is_empty() => is_flatpak = true,
                "Exec" if exec_line.is_none() => exec_line = Some(v.trim()),
                _ => {}
            }
        }
    }

    if is_flatpak {
        return format!("flatpak run {app_id}");
    }

    if let Some(raw_exec) = exec_line {
        let cleaned: Vec<&str> = raw_exec
            .split_whitespace()
            .filter(|tok| !matches!(*tok, "%u" | "%U" | "%f" | "%F" | "%i" | "%c" | "%k"))
            .collect();
        if !cleaned.is_empty() {
            return cleaned.join(" ");
        }
    }

    format!("flatpak run {app_id}")
}

fn format_wm_classes(wm_classes: &[&str]) -> String {
    let mut out = String::new();
    for cls in wm_classes {
        out.push_str(cls);
        out.push(';');
    }
    out
}

/// Renders an XDG autostart `.desktop` file managed by lnxmaster.
pub fn render_autostart_desktop(app: &StartupApp, exec: &str, workspace: u64) -> String {
    let wm_classes = format_wm_classes(app.wm_classes);
    format!(
        "# Managed by lnxmaster\n\
         [Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         Exec={exec}\n\
         Icon={app_id}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n\
         X-Lnxmaster-AppId={app_id}\n\
         X-Lnxmaster-WMClasses={wm_classes}\n\
         X-Lnxmaster-Workspace={workspace}\n",
        name = app.name,
        app_id = app.app_id,
    )
}

/// Renders an XDG autostart `.desktop` file for a windowless background app managed by lnxmaster.
pub fn render_background_autostart_desktop(app: &StartupApp, exec: &str) -> String {
    format!(
        "# Managed by lnxmaster\n\
         [Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         Exec={exec}\n\
         Icon={app_id}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n\
         X-Lnxmaster-AppId={app_id}\n",
        name = app.name,
        app_id = app.app_id,
    )
}

/// Returns true if an autostart `.desktop` file is enabled and matches a managed background app.
pub fn parse_background_autostart(contents: &str, expected_exec: &str, app: &StartupApp) -> bool {
    let mut in_entry = false;
    let mut hidden = false;
    let mut gnome_enabled = true;
    let mut exec: Option<&str> = None;
    let mut app_id: Option<&str> = None;

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let val = v.trim();
            match k.trim() {
                "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
                "X-GNOME-Autostart-enabled" => {
                    gnome_enabled = !val.eq_ignore_ascii_case("false");
                }
                "Exec" => exec = Some(val),
                "X-Lnxmaster-AppId" => app_id = Some(val),
                _ => {}
            }
        }
    }

    !hidden && gnome_enabled && exec == Some(expected_exec) && app_id == Some(app.app_id)
}

/// Reads the workspace number from an autostart `.desktop` file if it is enabled and matches
/// the expected launch command and lnxmaster metadata.
pub fn parse_autostart_workspace(
    contents: &str,
    expected_exec: &str,
    app: &StartupApp,
) -> Option<u64> {
    let mut in_entry = false;
    let mut hidden = false;
    let mut gnome_enabled = true;
    let mut exec: Option<&str> = None;
    let mut app_id: Option<&str> = None;
    let mut wm_classes: Option<&str> = None;
    let mut workspace: Option<u64> = None;

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let val = v.trim();
            match k.trim() {
                "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
                "X-GNOME-Autostart-enabled" => {
                    gnome_enabled = !val.eq_ignore_ascii_case("false");
                }
                "Exec" => exec = Some(val),
                "X-Lnxmaster-AppId" => app_id = Some(val),
                "X-Lnxmaster-WMClasses" => wm_classes = Some(val),
                "X-Lnxmaster-Workspace" => workspace = val.parse::<u64>().ok().filter(|&w| w >= 1),
                _ => {}
            }
        }
    }

    if hidden || !gnome_enabled {
        return None;
    }
    if exec != Some(expected_exec) {
        return None;
    }
    if app_id != Some(app.app_id) {
        return None;
    }
    if wm_classes != Some(format_wm_classes(app.wm_classes).as_str()) {
        return None;
    }
    workspace
}

pub fn add_extension_uuid(list: &[String], uuid: &str) -> Vec<String> {
    let mut out = list.to_vec();
    if !out.iter().any(|item| item == uuid) {
        out.push(uuid.to_owned());
    }
    out
}

pub fn remove_extension_uuid(list: &[String], uuid: &str) -> Vec<String> {
    list.iter()
        .filter(|item| item.as_str() != uuid)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_flatpak_and_native_exec() {
        let flatpak_desktop = "[Desktop Entry]\nType=Application\nName=Slack\nExec=/usr/bin/flatpak run --branch=stable com.slack.Slack @@u %U @@\nX-Flatpak=com.slack.Slack\n";
        assert_eq!(
            resolve_exec_from_desktop(flatpak_desktop, "com.slack.Slack"),
            "flatpak run com.slack.Slack"
        );

        let native_desktop =
            "[Desktop Entry]\nType=Application\nName=Slack\nExec=/usr/bin/slack %U\n";
        assert_eq!(
            resolve_exec_from_desktop(native_desktop, "com.slack.Slack"),
            "/usr/bin/slack"
        );
    }

    #[test]
    fn renders_and_parses_autostart_desktop() {
        let app = find_startup_app("telegram").unwrap();
        let exec = "flatpak run org.telegram.desktop";
        let rendered = render_autostart_desktop(app, exec, 2);
        assert_eq!(parse_autostart_workspace(&rendered, exec, app), Some(2));
        assert_eq!(
            parse_autostart_workspace(
                &rendered,
                "flatpak run org.telegram.desktop -autostart",
                app
            ),
            None
        );

        let unmanaged = "[Desktop Entry]\nType=Application\nName=Telegram\nExec=flatpak run --command=/app/bin/Telegram org.telegram.desktop -autostart\n";
        assert_eq!(parse_autostart_workspace(unmanaged, exec, app), None);

        let hidden = format!("{rendered}Hidden=true\n");
        assert_eq!(parse_autostart_workspace(&hidden, exec, app), None);

        let bg = find_startup_app("shotteri").unwrap();
        assert!(bg.is_background());
        let bg_exec = "/home/user/.local/bin/shotteri --hidden";
        let bg_rendered = render_background_autostart_desktop(bg, bg_exec);
        assert!(parse_background_autostart(&bg_rendered, bg_exec, bg));
        assert!(!parse_background_autostart(
            &bg_rendered,
            "/home/user/.local/bin/shotteri",
            bg
        ));
        assert!(!parse_background_autostart(
            &format!("{bg_rendered}Hidden=true\n"),
            bg_exec,
            bg
        ));
    }

    #[test]
    fn extension_uuid_list_helpers_are_idempotent() {
        let base = vec!["a@example.org".to_owned(), "b@example.org".to_owned()];
        let added = add_extension_uuid(&base, EXTENSION_UUID);
        assert_eq!(
            added,
            vec!["a@example.org", "b@example.org", EXTENSION_UUID]
        );
        assert_eq!(add_extension_uuid(&added, EXTENSION_UUID), added);
        assert_eq!(remove_extension_uuid(&added, EXTENSION_UUID), base);
    }
}
