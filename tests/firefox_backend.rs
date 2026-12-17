use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::{Firefox, Prefs};
use lnxmaster::settings::{Effect, FIREFOX_SCHEMA, Match, Setting};
use lnxmaster::value::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "lnxmaster-firefox-test-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

const FIREFOX_SETTING: &[Setting] = &[Setting {
    schema: FIREFOX_SCHEMA,
    key: "profile-themes",
    value: Value::Bool(true),
    matching: Match::Exact,
    effect: Effect::RelaunchApps,
    description: "Install distinct faceted profile themes with toolbar profile badges for all Firefox profiles",
}];

#[test]
fn sqlite_discovery_dry_run_apply_and_idempotency() {
    let dir = TempDir::new("sqlite");
    let ff_dir = dir.0.join("firefox");
    let p1 = ff_dir.join("aaa.default-release");
    let p2 = ff_dir.join("bbb.Profile 1");
    fs::create_dir_all(p1.join("chrome")).unwrap();
    fs::create_dir_all(&p2).unwrap();
    fs::create_dir_all(ff_dir.join("Profile Groups")).unwrap();
    fs::write(ff_dir.join("Profile Groups/9630c4b9.sqlite"), "stub").unwrap();

    fs::write(
        p1.join("user.js"),
        "user_pref(\"browser.startup.page\", 3);\nuser_pref(\"toolkit.legacyUserProfileCustomizations.stylesheets\", false);\n",
    )
    .unwrap();
    fs::write(
        p1.join("chrome/userChrome.css"),
        "@charset \"UTF-8\";\n/* user rule */\n#custom-rule { color: #fff; }\n",
    )
    .unwrap();

    let python_stub = dir.0.join("bin/python3");
    write_executable(
        &python_stub,
        "#!/bin/sh\nprintf 'aaa.default-release\\tgmail\\tbriefcase\\tt1\\n'\nprintf 'bbb.Profile 1\\ttriac.dev\\theart\\tt2\\n'\n",
    );

    let mut backend = Firefox::with_test_env(vec![ff_dir.clone()], python_stub);

    let dry = apply(&mut backend, FIREFOX_SETTING, Mode::DryRun);
    assert!(!dry.has_failures());
    assert_eq!(dry.entries[0].status, Status::WouldChange);
    assert!(
        !p2.join("user.js").exists(),
        "dry-run must not write user.js"
    );
    assert!(
        !p2.join("chrome").exists(),
        "dry-run must not create chrome dir"
    );

    let applied = apply(&mut backend, FIREFOX_SETTING, Mode::Apply);
    assert!(!applied.has_failures());
    assert_eq!(applied.entries[0].status, Status::Changed);

    let svg1 = fs::read_to_string(p1.join("chrome/lnxmaster-profile-theme.svg")).unwrap();
    let svg2 = fs::read_to_string(p2.join("chrome/lnxmaster-profile-theme.svg")).unwrap();
    assert_ne!(svg1, svg2, "each profile must get a distinct SVG");

    let css1 = fs::read_to_string(p1.join("chrome/lnxmaster-profile-theme.css")).unwrap();
    let css2 = fs::read_to_string(p2.join("chrome/lnxmaster-profile-theme.css")).unwrap();
    assert!(css1.contains("content: \"gmail\";"));
    assert!(css2.contains("content: \"triac.dev\";"));
    assert_ne!(css1, css2);

    let user_chrome_1 = fs::read_to_string(p1.join("chrome/userChrome.css")).unwrap();
    assert!(user_chrome_1.starts_with("@charset \"UTF-8\";\n/* BEGIN lnxmaster"));
    assert!(user_chrome_1.contains("@import url(\"lnxmaster-profile-theme.css\");"));
    assert!(user_chrome_1.contains("#custom-rule { color: #fff; }"));

    let user_js_1 = fs::read_to_string(p1.join("user.js")).unwrap();
    assert!(user_js_1.contains("user_pref(\"browser.startup.page\", 3);"));
    assert!(!user_js_1.contains("stylesheets\", false"));
    assert!(user_js_1.contains("stylesheets\", true"));

    let second = apply(&mut backend, FIREFOX_SETTING, Mode::Apply);
    assert!(!second.has_failures());
    assert_eq!(second.entries[0].status, Status::Unchanged);
}

#[test]
fn profiles_ini_fallback_ignores_empty_unused_profiles() {
    let dir = TempDir::new("ini");
    let ff_dir = dir.0.join("firefox");
    let active = ff_dir.join("active.default-release");
    let unused = ff_dir.join("unused.default");
    fs::create_dir_all(&active).unwrap();
    fs::create_dir_all(&unused).unwrap();
    fs::write(active.join("prefs.js"), "// prefs\n").unwrap();

    fs::write(
        ff_dir.join("profiles.ini"),
        "[Profile0]\nName=work\"qa\\1\nIsRelative=1\nPath=active.default-release\n\n[Profile1]\nName=default\nIsRelative=1\nPath=unused.default\n",
    )
    .unwrap();

    let mut backend = Firefox::with_test_env(vec![ff_dir], dir.0.join("no-python3"));
    assert_eq!(backend.skip_reason(FIREFOX_SCHEMA, "profile-themes"), None);

    let applied = apply(&mut backend, FIREFOX_SETTING, Mode::Apply);
    assert!(!applied.has_failures());
    assert_eq!(applied.entries[0].status, Status::Changed);

    let active_css = fs::read_to_string(active.join("chrome/lnxmaster-profile-theme.css")).unwrap();
    assert!(active_css.contains(r#"content: "work\"qa\\1";"#));
    assert!(
        !unused.join("chrome").exists(),
        "unused profile without prefs.js should be skipped"
    );
}

#[test]
fn skips_when_firefox_directory_is_missing() {
    let dir = TempDir::new("missing");
    let mut backend = Firefox::with_test_env(vec![dir.0.join("no-firefox")], dir.0.join("no-py"));
    let outcome = apply(&mut backend, FIREFOX_SETTING, Mode::Apply);
    assert!(!outcome.has_failures());
    assert_eq!(
        outcome.entries[0].status,
        Status::Skipped("no Firefox profiles found".to_string())
    );
}
