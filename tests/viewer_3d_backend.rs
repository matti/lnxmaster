//! Integration tests for the 3D model viewer backend (`3d-viewer`) against isolated temp
//! directories and mock `rpm`/`dnf`/`flatpak`/`xdg-mime` scripts. Never touches the host OS.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::Prefs;
use lnxmaster::prefs::viewer_3d::{
    CORE_3D_MIME_TYPES, EXHIBIT_APP_ID, EXHIBIT_DESKTOP_ID, EXHIBIT_MIME_TYPES,
    EXHIBIT_WRAPPER_SCRIPT, SUSHI_PLUGIN_JS, SUSHI_VIEWER_HTML, Viewer3d,
    render_exhibit_desktop_entry,
};
use lnxmaster::settings::{Effect, Match, Setting, VIEWER_3D_SCHEMA};
use lnxmaster::value::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lnxmaster-viewer3d-{label}-{}-{id}",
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

const VIEWER_SETTINGS: &[Setting] = &[
    Setting {
        schema: VIEWER_3D_SCHEMA,
        key: "f3d",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Install f3d",
    },
    Setting {
        schema: VIEWER_3D_SCHEMA,
        key: "exhibit",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Install Exhibit",
    },
    Setting {
        schema: VIEWER_3D_SCHEMA,
        key: "sushi-plugin",
        value: Value::Bool(true),
        matching: Match::Exact,
        effect: Effect::Immediate,
        description: "Install Sushi plugin",
    },
];

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
}

fn write_mock_rpm_dnf(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let db = dir.join("rpmdb.txt");
    let log = dir.join("dnf.log");
    fs::write(&db, "").unwrap();
    fs::write(&log, "").unwrap();

    let rpm = dir.join("rpm");
    write_executable(
        &rpm,
        &format!(
            r#"#!/bin/sh
set -eu
DB="{}"
[ "$1" = "-q" ] || exit 2
shift
for pkg in "$@"; do
  grep -Fxq "$pkg" "$DB" || exit 1
done
"#,
            db.display()
        ),
    );

    let dnf = dir.join("dnf");
    write_executable(
        &dnf,
        &format!(
            r#"#!/bin/sh
set -eu
DB="{}"
LOG="{}"
printf '%s\n' "$*" >> "$LOG"
if [ "$1" = "install" ]; then
  shift
  for arg in "$@"; do
    case "$arg" in
      -*) ;;
      *) printf '%s\n' "$arg" >> "$DB" ;;
    esac
  done
  exit 0
fi
exit 2
"#,
            db.display(),
            log.display()
        ),
    );

    (rpm, dnf, log)
}

fn write_mock_flatpak_xdg_mime(dir: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf, PathBuf) {
    let fp_db = dir.join("flatpak.db");
    let fp_log = dir.join("flatpak.log");
    let mime_db = dir.join("mime.db");
    let mime_log = dir.join("mime.log");
    fs::write(&fp_db, "").unwrap();
    fs::write(&fp_log, "").unwrap();
    fs::write(&mime_db, "").unwrap();
    fs::write(&mime_log, "").unwrap();

    let flatpak = dir.join("flatpak");
    write_executable(
        &flatpak,
        &format!(
            r#"#!/bin/sh
set -eu
DB="{}"
LOG="{}"
printf '%s\n' "$*" >> "$LOG"
cmd="$1"
shift
case "$cmd" in
  info)
    app=""
    for arg in "$@"; do
      case "$arg" in
        -*) ;;
        *) app="$arg" ;;
      esac
    done
    grep -Fxq "$app" "$DB"
    ;;
  remote-add)
    exit 0
    ;;
  install)
    for arg in "$@"; do
      case "$arg" in
        -*) ;;
        *) last="$arg" ;;
      esac
    done
    printf '%s\n' "$last" >> "$DB"
    ;;
  *)
    exit 2
    ;;
esac
"#,
            fp_db.display(),
            fp_log.display()
        ),
    );

    let xdg_mime = dir.join("xdg-mime");
    write_executable(
        &xdg_mime,
        &format!(
            r#"#!/bin/sh
set -eu
DB="{}"
LOG="{}"
if [ "$1" = "query" ] && [ "$2" = "default" ]; then
  mime="$3"
  line=$(grep -E "^$mime=" "$DB" | tail -n1 || true)
  if [ -n "$line" ]; then
    printf '%s\n' "${{line#*=}}"
  fi
  exit 0
fi
if [ "$1" = "default" ]; then
  printf '%s\n' "$*" >> "$LOG"
  desktop="$2"
  shift 2
  for mime in "$@"; do
    printf '%s=%s\n' "$mime" "$desktop" >> "$DB"
  done
  exit 0
fi
exit 2
"#,
            mime_db.display(),
            mime_log.display()
        ),
    );

    (flatpak, fp_log, xdg_mime, mime_db, mime_log)
}

fn write_mock_update_desktop_database(dir: &Path) -> (PathBuf, PathBuf) {
    let log = dir.join("update-desktop-db.log");
    fs::write(&log, "").unwrap();
    let bin = dir.join("update-desktop-database");
    write_executable(
        &bin,
        &format!(
            r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "{}"
"#,
            log.display()
        ),
    );
    (bin, log)
}

#[test]
fn f3d_exhibit_and_sushi_apply_and_stay_idempotent() {
    let dir = TempDir::new("all-ok");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=fedora\nVERSION_ID=45\n").unwrap();

    let (rpm, dnf, dnf_log) = write_mock_rpm_dnf(&dir.0);
    let (flatpak, fp_log, xdg_mime, mime_db, mime_log) = write_mock_flatpak_xdg_mime(&dir.0);
    let (update_desktop_db, update_desktop_db_log) = write_mock_update_desktop_database(&dir.0);
    let wrapper = dir.0.join("bin/exhibit");
    let desktop = dir.0.join("applications").join(EXHIBIT_DESKTOP_ID);
    let sushi_bin = dir.0.join("org.gnome.NautilusPreviewer");
    fs::write(&sushi_bin, "#!/bin/sh\n").unwrap();
    let sushi_plugins = dir.0.join("sushi/plugins-1");

    let mut prefs = Viewer3d::with_test_env(
        &os_release,
        dir.0.join("no-ostree"),
        &rpm,
        &dnf,
        &flatpak,
        &xdg_mime,
        &update_desktop_db,
        &wrapper,
        &desktop,
        &sushi_bin,
        &sushi_plugins,
    );

    // Dry-run reports changes without executing installers or creating files.
    let dry = apply(&mut prefs, VIEWER_SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert!(
        dry.entries.iter().all(|e| e.status == Status::WouldChange),
        "expected WouldChange, got {:?}",
        dry.entries
    );
    assert!(!wrapper.exists());
    assert!(!desktop.exists());
    assert!(!sushi_plugins.exists());
    assert!(fs::read_to_string(&dnf_log).unwrap().is_empty());
    assert!(
        fs::read_to_string(&update_desktop_db_log)
            .unwrap()
            .is_empty()
    );

    // Real apply installs f3d, Exhibit + wrapper + desktop entry + MIMEs, and Sushi plugin.
    let first = apply(&mut prefs, VIEWER_SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert!(
        first.entries.iter().all(|e| e.status == Status::Changed),
        "expected Changed, got {:?}",
        first.entries
    );

    assert_eq!(
        fs::read_to_string(&dnf_log).unwrap().trim(),
        "install -y f3d"
    );
    let fp_calls = fs::read_to_string(&fp_log).unwrap();
    assert!(fp_calls.contains(&format!("install --user -y flathub {EXHIBIT_APP_ID}")));

    assert_eq!(
        fs::read_to_string(&wrapper).unwrap(),
        EXHIBIT_WRAPPER_SCRIPT
    );
    let wrapper_mode = fs::metadata(&wrapper).unwrap().permissions().mode();
    assert_ne!(
        wrapper_mode & 0o111,
        0,
        "exhibit wrapper must be executable"
    );

    assert_eq!(
        fs::read_to_string(&desktop).unwrap(),
        render_exhibit_desktop_entry(&wrapper)
    );
    assert_eq!(
        fs::read_to_string(&update_desktop_db_log).unwrap().trim(),
        desktop.parent().unwrap().display().to_string()
    );

    let mime_contents = fs::read_to_string(&mime_db).unwrap();
    for mime in CORE_3D_MIME_TYPES {
        assert!(
            mime_contents.contains(&format!("{mime}={EXHIBIT_DESKTOP_ID}")),
            "missing core MIME {mime} in {mime_contents}"
        );
    }
    let mime_cmd = fs::read_to_string(&mime_log).unwrap();
    assert!(mime_cmd.contains("model/stl"));
    assert!(mime_cmd.contains("model/3mf"));
    assert_eq!(EXHIBIT_MIME_TYPES.len(), 41);

    assert_eq!(
        fs::read_to_string(sushi_plugins.join("f3d.js")).unwrap(),
        SUSHI_PLUGIN_JS
    );
    assert_eq!(
        fs::read_to_string(sushi_plugins.join("assets/viewer.html")).unwrap(),
        SUSHI_VIEWER_HTML
    );

    // Second apply is a pure no-op.
    let second = apply(&mut prefs, VIEWER_SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert!(
        second.entries.iter().all(|e| e.status == Status::Unchanged),
        "expected Unchanged, got {:?}",
        second.entries
    );
}

#[test]
fn repairs_drift_in_exhibit_wrapper_mimes_and_sushi_assets() {
    let dir = TempDir::new("drift");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=fedora\nVERSION_ID=45\n").unwrap();

    let (rpm, dnf, _) = write_mock_rpm_dnf(&dir.0);
    let (flatpak, fp_log, xdg_mime, mime_db, _) = write_mock_flatpak_xdg_mime(&dir.0);
    let (update_desktop_db, update_desktop_db_log) = write_mock_update_desktop_database(&dir.0);
    let wrapper = dir.0.join("bin/exhibit");
    let desktop = dir.0.join("applications").join(EXHIBIT_DESKTOP_ID);
    let sushi_bin = dir.0.join("org.gnome.NautilusPreviewer");
    fs::write(&sushi_bin, "#!/bin/sh\n").unwrap();
    let sushi_plugins = dir.0.join("sushi/plugins-1");

    let mut prefs = Viewer3d::with_test_env(
        &os_release,
        dir.0.join("no-ostree"),
        &rpm,
        &dnf,
        &flatpak,
        &xdg_mime,
        &update_desktop_db,
        &wrapper,
        &desktop,
        &sushi_bin,
        &sushi_plugins,
    );

    let first = apply(&mut prefs, VIEWER_SETTINGS, Mode::Apply);
    assert!(!first.has_failures());
    let fp_log_before = fs::read_to_string(&fp_log).unwrap();
    let udb_log_before = fs::read_to_string(&update_desktop_db_log).unwrap();

    // Corrupt wrapper permissions, desktop entry, one MIME default, and viewer.html.
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&desktop, "stale desktop\n").unwrap();
    fs::write(&mime_db, "model/stl=other.desktop\n").unwrap();
    fs::write(sushi_plugins.join("assets/viewer.html"), "stale").unwrap();

    let repair = apply(&mut prefs, VIEWER_SETTINGS, Mode::Apply);
    assert!(!repair.has_failures());
    assert_eq!(repair.entries[0].status, Status::Unchanged);
    assert_eq!(repair.entries[1].status, Status::Changed);
    assert_eq!(repair.entries[2].status, Status::Changed);

    // Exhibit Flatpak did not need re-installing when only wrapper/desktop/MIMEs drifted.
    let fp_log_after = fs::read_to_string(&fp_log).unwrap();
    assert!(
        !fp_log_after[fp_log_before.len()..].contains("install --user"),
        "should not reinstall flatpak when already present"
    );
    assert_ne!(
        fs::metadata(&wrapper).unwrap().permissions().mode() & 0o111,
        0
    );
    assert_eq!(
        fs::read_to_string(&desktop).unwrap(),
        render_exhibit_desktop_entry(&wrapper)
    );
    let udb_log_after = fs::read_to_string(&update_desktop_db_log).unwrap();
    assert!(
        udb_log_after.len() > udb_log_before.len(),
        "update-desktop-database should run when desktop entry is repaired"
    );
    assert_eq!(
        fs::read_to_string(sushi_plugins.join("assets/viewer.html")).unwrap(),
        SUSHI_VIEWER_HTML
    );
    assert_eq!(
        prefs.read(VIEWER_3D_SCHEMA, "exhibit").unwrap(),
        Some(Value::Bool(true))
    );

    // Subsequent apply is Unchanged.
    let third = apply(&mut prefs, VIEWER_SETTINGS, Mode::Apply);
    assert!(!third.has_failures());
    assert!(third.entries.iter().all(|e| e.status == Status::Unchanged));
}

#[test]
fn skips_gracefully_when_prerequisites_are_absent() {
    let dir = TempDir::new("skip");
    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=ubuntu\nVERSION_ID=24.04\n").unwrap();

    let mut prefs = Viewer3d::with_test_env(
        &os_release,
        dir.0.join("no-ostree"),
        dir.0.join("no-rpm"),
        dir.0.join("no-dnf"),
        dir.0.join("no-flatpak"),
        dir.0.join("no-xdg-mime"),
        dir.0.join("no-update-desktop-database"),
        dir.0.join("bin/exhibit"),
        dir.0.join("applications").join(EXHIBIT_DESKTOP_ID),
        dir.0.join("no-sushi"),
        dir.0.join("sushi/plugins-1"),
    );

    let outcome = apply(&mut prefs, VIEWER_SETTINGS, Mode::Apply);
    assert!(!outcome.has_failures());
    assert!(
        outcome
            .entries
            .iter()
            .all(|e| matches!(e.status, Status::Skipped(_))),
        "expected all Skipped, got {:?}",
        outcome.entries
    );

    // Also verify ostree skip on Fedora.
    fs::write(&os_release, "ID=fedora\nVERSION_ID=45\n").unwrap();
    let ostree_marker = dir.0.join("ostree-booted");
    fs::write(&ostree_marker, "").unwrap();
    let ostree_prefs = Viewer3d::with_test_env(
        &os_release,
        &ostree_marker,
        dir.0.join("no-rpm"),
        dir.0.join("no-dnf"),
        dir.0.join("no-flatpak"),
        dir.0.join("no-xdg-mime"),
        dir.0.join("no-update-desktop-database"),
        dir.0.join("bin/exhibit"),
        dir.0.join("applications").join(EXHIBIT_DESKTOP_ID),
        dir.0.join("no-sushi"),
        dir.0.join("sushi/plugins-1"),
    );
    assert_eq!(
        ostree_prefs.skip_reason(VIEWER_3D_SCHEMA, "f3d"),
        Some("immutable Fedora (rpm-ostree) not supported".into())
    );
}
