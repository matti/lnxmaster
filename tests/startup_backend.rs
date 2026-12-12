//! Integration tests for the startup apps and GNOME Shell login workspace extension backend.
//! Never touches the user's real `~/.config/autostart`, GNOME extensions, or dconf database.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::gvariant;
use lnxmaster::prefs::startup::{
    EXTENSION_IMPL_JS, EXTENSION_JS, EXTENSION_METADATA, EXTENSION_UUID,
};
use lnxmaster::prefs::{GSettings, Prefs, Startup};
use lnxmaster::settings::{Effect, Match, SETTINGS, STARTUP_SCHEMA, Setting};
use lnxmaster::value::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lnxmaster-startup-test-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn compile_test_schemas(schema_dir: &Path) {
    fs::create_dir_all(schema_dir).expect("create schema dir");
    let xml = r#"<schemalist>
  <schema id="org.gnome.shell" path="/org/gnome/shell/">
    <key name="enabled-extensions" type="as">
      <default>['existing@example.org']</default>
    </key>
    <key name="disabled-extensions" type="as">
      <default>['lnxmaster@matti.github.io']</default>
    </key>
    <key name="disable-user-extensions" type="b">
      <default>true</default>
    </key>
  </schema>
  <schema id="org.gnome.mutter" path="/org/gnome/mutter/">
    <key name="dynamic-workspaces" type="b">
      <default>true</default>
    </key>
  </schema>
</schemalist>
"#;
    fs::write(schema_dir.join("org.lnxmaster.test.gschema.xml"), xml).expect("write schema xml");
    let status = Command::new("glib-compile-schemas")
        .arg(schema_dir)
        .status()
        .expect("run glib-compile-schemas");
    assert!(status.success(), "glib-compile-schemas failed");
}

fn seed_flatpak_desktop(dir: &Path, desktop_id: &str, name: &str, app_id: &str) {
    fs::create_dir_all(dir).expect("create apps dir");
    let contents = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/flatpak run --branch=stable {app_id} @@u %U @@\nX-Flatpak={app_id}\n"
    );
    fs::write(dir.join(desktop_id), contents).expect("write desktop file");
}

fn startup_settings() -> Vec<Setting> {
    SETTINGS
        .iter()
        .filter(|s| s.schema == STARTUP_SCHEMA)
        .cloned()
        .collect()
}

#[test]
fn startup_apps_and_extension_round_trip_and_idempotency() {
    let dir = TempDir::new("roundtrip");
    let autostart = dir.0.join("autostart");
    let extensions = dir.0.join("extensions");
    let apps = dir.0.join("apps");
    let gsettings_cfg = dir.0.join("gsettings-cfg");
    let schemas = dir.0.join("schemas");
    compile_test_schemas(&schemas);

    seed_flatpak_desktop(&apps, "dev.kukka.Kukka.desktop", "kukka", "dev.kukka.Kukka");
    seed_flatpak_desktop(
        &apps,
        "org.telegram.desktop.desktop",
        "Telegram",
        "org.telegram.desktop",
    );
    seed_flatpak_desktop(
        &apps,
        "io.github.tobagin.karere.desktop",
        "Karere",
        "io.github.tobagin.karere",
    );
    seed_flatpak_desktop(&apps, "com.slack.Slack.desktop", "Slack", "com.slack.Slack");
    seed_flatpak_desktop(
        &apps,
        "dev.vencord.Vesktop.desktop",
        "Vesktop",
        "dev.vencord.Vesktop",
    );
    fs::write(
        apps.join("software.finerthings.Shotteri.desktop"),
        "[Desktop Entry]\nType=Application\nName=Shotteri\nExec=/usr/local/bin/shotteri %F\n",
    )
    .expect("write shotteri desktop file");

    // Seed Telegram's and Vesktop's unmanaged XDG portal autostart entries; lnxmaster should upgrade them.
    fs::create_dir_all(&autostart).expect("create autostart dir");
    fs::write(
        autostart.join("org.telegram.desktop.desktop"),
        "[Desktop Entry]\nType=Application\nName=Telegram\nExec=flatpak run --command=/app/bin/Telegram org.telegram.desktop -autostart\n",
    )
    .expect("seed old telegram autostart");
    fs::write(
        autostart.join("dev.vencord.Vesktop.desktop"),
        "[Desktop Entry]\nType=Application\nName=Vesktop\nX-XDP-Autostart=dev.vencord.Vesktop\nExec=flatpak run --command=startvesktop dev.vencord.Vesktop --enable-speech-dispatcher\nX-Flatpak=dev.vencord.Vesktop\n",
    )
    .expect("seed old vesktop autostart");

    let mut prefs = Startup::with_test_env(
        &autostart,
        &extensions,
        vec![apps],
        Some(gsettings_cfg.clone()),
        Some(schemas.clone()),
    );
    let table = startup_settings();

    // Dry-run reports changes without writing any files or GSettings keys.
    let dry = apply(&mut prefs, &table, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert!(
        dry.entries.iter().all(|e| e.status == Status::WouldChange),
        "expected all WouldChange, got: {:?}",
        dry.entries
    );
    assert!(!autostart.join("dev.kukka.Kukka.desktop").exists());
    assert!(!extensions.join(EXTENSION_UUID).exists());
    assert!(!gsettings_cfg.join("glib-2.0/settings/keyfile").exists());

    // Real apply writes all 5 visible autostart files, shotteri, and installs/enables the extension.
    let first = apply(&mut prefs, &table, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert!(
        first.entries.iter().all(|e| e.status == Status::Changed),
        "expected all Changed, got: {:?}",
        first.entries
    );
    assert!(first.needs_relogin());

    assert_eq!(
        prefs.read(STARTUP_SCHEMA, "kukka").unwrap(),
        Some(Value::Uint(1))
    );
    assert_eq!(
        prefs.read(STARTUP_SCHEMA, "telegram").unwrap(),
        Some(Value::Uint(2))
    );
    assert_eq!(
        prefs.read(STARTUP_SCHEMA, "whatsapp").unwrap(),
        Some(Value::Uint(2))
    );
    assert_eq!(
        prefs.read(STARTUP_SCHEMA, "slack").unwrap(),
        Some(Value::Uint(2))
    );
    assert_eq!(
        prefs.read(STARTUP_SCHEMA, "vesktop").unwrap(),
        Some(Value::Uint(2))
    );
    assert_eq!(
        prefs.read(STARTUP_SCHEMA, "shotteri").unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        prefs.read(STARTUP_SCHEMA, "workspace-extension").unwrap(),
        Some(Value::Bool(true))
    );

    let shotteri_file =
        fs::read_to_string(autostart.join("software.finerthings.Shotteri.desktop")).unwrap();
    assert!(shotteri_file.contains("Exec=/usr/local/bin/shotteri --hidden\n"));
    assert!(!shotteri_file.contains("X-Lnxmaster-Workspace="));

    let telegram_file = fs::read_to_string(autostart.join("org.telegram.desktop.desktop")).unwrap();
    assert!(telegram_file.contains("Exec=flatpak run org.telegram.desktop\n"));
    assert!(telegram_file.contains("X-Lnxmaster-Workspace=2\n"));
    assert!(!telegram_file.contains("-autostart"));

    let vesktop_file = fs::read_to_string(autostart.join("dev.vencord.Vesktop.desktop")).unwrap();
    assert!(vesktop_file.contains("Exec=flatpak run dev.vencord.Vesktop\n"));
    assert!(vesktop_file.contains("X-Lnxmaster-Workspace=2\n"));
    assert!(!vesktop_file.contains("X-XDP-Autostart"));

    let ext_dir = extensions.join(EXTENSION_UUID);
    assert_eq!(
        fs::read_to_string(ext_dir.join("metadata.json")).unwrap(),
        EXTENSION_METADATA
    );
    assert_eq!(
        fs::read_to_string(ext_dir.join("extension.js")).unwrap(),
        EXTENSION_JS
    );
    assert_eq!(
        fs::read_to_string(ext_dir.join("impl.js")).unwrap(),
        EXTENSION_IMPL_JS
    );

    // Verify GSettings preserved existing enabled extension and cleared disabled-extensions.
    let enabled_out = Command::new("gsettings")
        .args(["get", "org.gnome.shell", "enabled-extensions"])
        .env("GSETTINGS_BACKEND", "keyfile")
        .env("XDG_CONFIG_HOME", &gsettings_cfg)
        .env("GSETTINGS_SCHEMA_DIR", &schemas)
        .output()
        .expect("read enabled-extensions");
    let enabled = gvariant::parse_str_array(&String::from_utf8_lossy(&enabled_out.stdout)).unwrap();
    assert_eq!(enabled, vec!["existing@example.org", EXTENSION_UUID]);

    let disabled_out = Command::new("gsettings")
        .args(["get", "org.gnome.shell", "disabled-extensions"])
        .env("GSETTINGS_BACKEND", "keyfile")
        .env("XDG_CONFIG_HOME", &gsettings_cfg)
        .env("GSETTINGS_SCHEMA_DIR", &schemas)
        .output()
        .expect("read disabled-extensions");
    let disabled =
        gvariant::parse_str_array(&String::from_utf8_lossy(&disabled_out.stdout)).unwrap();
    assert!(disabled.is_empty());

    // Running again is a no-op.
    let second = apply(&mut prefs, &table, Mode::Apply);
    assert!(
        second.entries.iter().all(|e| e.status == Status::Unchanged),
        "expected all Unchanged, got: {:?}",
        second.entries
    );

    // Modifying impl.js is detected and repaired.
    fs::write(ext_dir.join("impl.js"), "// stale\n").expect("corrupt impl.js");
    let repair = apply(&mut prefs, &table, Mode::Apply);
    assert_eq!(
        repair
            .entries
            .iter()
            .find(|e| e.setting.key == "workspace-extension")
            .unwrap()
            .status,
        Status::Changed
    );
    assert_eq!(
        fs::read_to_string(ext_dir.join("impl.js")).unwrap(),
        EXTENSION_IMPL_JS
    );
}

#[test]
fn missing_apps_and_missing_gnome_shell_are_skipped() {
    let dir = TempDir::new("skipped");
    let mut prefs = Startup::with_test_env(
        dir.0.join("autostart"),
        dir.0.join("extensions"),
        vec![dir.0.join("empty-apps")],
        Some(dir.0.join("gsettings-cfg")),
        Some(dir.0.join("empty-schemas")),
    );
    let table = startup_settings();

    let outcome = apply(&mut prefs, &table, Mode::Apply);
    assert!(!outcome.has_failures());
    assert!(
        outcome
            .entries
            .iter()
            .all(|e| matches!(e.status, Status::Skipped(_))),
        "expected all Skipped, got: {:?}",
        outcome.entries
    );
}

#[test]
fn mutter_dynamic_workspaces_round_trip_with_schema() {
    let dir = TempDir::new("mutter");
    let schemas = dir.0.join("schemas");
    compile_test_schemas(&schemas);

    let mut prefs = GSettings::with_keyfile_and_schema_dir(&dir.0, &schemas);
    const MUTTER_SETTING: &[Setting] = &[Setting {
        schema: "org.gnome.mutter",
        key: "dynamic-workspaces",
        value: Value::Bool(false),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Use fixed workspaces",
    }];

    let first = apply(&mut prefs, MUTTER_SETTING, Mode::Apply);
    assert_eq!(first.entries[0].status, Status::Changed);
    assert_eq!(
        prefs
            .read("org.gnome.mutter", "dynamic-workspaces")
            .unwrap(),
        Some(Value::Bool(false))
    );

    let second = apply(&mut prefs, MUTTER_SETTING, Mode::Apply);
    assert_eq!(second.entries[0].status, Status::Unchanged);
}
