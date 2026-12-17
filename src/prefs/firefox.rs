//! Firefox profile themes backend (`firefox`).
//!
//! Discovers all Firefox profiles (via Firefox Profile Groups SQLite metadata and
//! `profiles.ini` fallback) and installs a distinct, deterministic low-poly geometric
//! SVG header theme and typographic toolbar profile badge into each profile's
//! `chrome/` directory, enabled via `user.js`.

use super::Prefs;
use super::local_mail::write_file_atomic;
use crate::error::{Error, Result};
use crate::settings::FIREFOX_SCHEMA;
use crate::value::Value;
use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

const KEY_PROFILE_THEMES: &str = "profile-themes";

const SVG_FILE_NAME: &str = "lnxmaster-profile-theme.svg";
const CSS_FILE_NAME: &str = "lnxmaster-profile-theme.css";
const USER_CHROME_FILE_NAME: &str = "userChrome.css";
const USER_JS_FILE_NAME: &str = "user.js";

const CSS_BEGIN_MARKER: &str = "/* BEGIN lnxmaster firefox-profile-themes */";
const CSS_END_MARKER: &str = "/* END lnxmaster firefox-profile-themes */";
const JS_BEGIN_MARKER: &str = "// BEGIN lnxmaster firefox-profile-themes";
const JS_END_MARKER: &str = "// END lnxmaster firefox-profile-themes";

const USER_JS_PREF_LINE: &str =
    r#"user_pref("toolkit.legacyUserProfileCustomizations.stylesheets", true);"#;

const PROFILE_GROUPS_QUERY_PY: &str = r#"import sqlite3, sys, urllib.parse
uri = "file:" + urllib.parse.quote(sys.argv[1], safe="/") + "?mode=ro"
conn = sqlite3.connect(uri, uri=True)
for r in conn.execute("SELECT path, name, avatar, themeId FROM Profiles ORDER BY id"):
    print("\t".join((x or "").replace("\t", " ").replace("\n", " ") for x in r))
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirefoxProfile {
    pub name: String,
    pub dir: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfilePalette {
    pub theme_name: &'static str,
    pub base: &'static str,
    pub base_rgb: &'static str,
    pub dark: &'static str,
    pub mid: &'static str,
    pub bright: &'static str,
    pub glow: &'static str,
    pub urlbar_tint_rgb: &'static str,
    pub badge_bg_rgb: &'static str,
    pub accent_rgb: &'static str,
}

const PALETTES: &[ProfilePalette] = &[
    // 0: Lagoon Teal (gmail)
    ProfilePalette {
        theme_name: "Lagoon Teal",
        base: "#0b181c",
        base_rgb: "11, 24, 28",
        dark: "#0e2c35",
        mid: "#1d6475",
        bright: "#3da5b8",
        glow: "#7be6f7",
        urlbar_tint_rgb: "32, 86, 100",
        badge_bg_rgb: "10, 34, 42",
        accent_rgb: "61, 165, 184",
    },
    // 1: Arctic Cyan (donut)
    ProfilePalette {
        theme_name: "Arctic Cyan",
        base: "#0a1622",
        base_rgb: "10, 22, 34",
        dark: "#0d2b45",
        mid: "#1a669e",
        bright: "#3ea3eb",
        glow: "#8ad6ff",
        urlbar_tint_rgb: "26, 76, 118",
        badge_bg_rgb: "11, 31, 52",
        accent_rgb: "62, 163, 235",
    },
    // 2: Smoked Copper (triac.dev)
    ProfilePalette {
        theme_name: "Smoked Copper",
        base: "#1a1412",
        base_rgb: "26, 20, 18",
        dark: "#33231b",
        mid: "#7d4a30",
        bright: "#c47a4d",
        glow: "#f5ba8c",
        urlbar_tint_rgb: "92, 54, 36",
        badge_bg_rgb: "42, 26, 20",
        accent_rgb: "196, 122, 77",
    },
    // 3: Dusk Ultraviolet (triac.ai)
    ProfilePalette {
        theme_name: "Dusk Ultraviolet",
        base: "#141122",
        base_rgb: "20, 17, 34",
        dark: "#281e4a",
        mid: "#5b3ea1",
        bright: "#9068e0",
        glow: "#cbb3ff",
        urlbar_tint_rgb: "68, 48, 120",
        badge_bg_rgb: "32, 23, 58",
        accent_rgb: "144, 104, 224",
    },
    // 4: Forest Emerald (gma)
    ProfilePalette {
        theme_name: "Forest Emerald",
        base: "#0b1a14",
        base_rgb: "11, 26, 20",
        dark: "#103526",
        mid: "#1f7853",
        bright: "#3dc287",
        glow: "#82f5bf",
        urlbar_tint_rgb: "24, 92, 64",
        badge_bg_rgb: "13, 42, 30",
        accent_rgb: "61, 194, 135",
    },
    // 5: Royal Cobalt (triac-hq)
    ProfilePalette {
        theme_name: "Royal Cobalt",
        base: "#0d1426",
        base_rgb: "13, 20, 38",
        dark: "#152854",
        mid: "#2852ab",
        bright: "#4e83eb",
        glow: "#99beff",
        urlbar_tint_rgb: "36, 68, 136",
        badge_bg_rgb: "16, 30, 64",
        accent_rgb: "78, 131, 235",
    },
    // 6: Crimson Ember (intres)
    ProfilePalette {
        theme_name: "Crimson Ember",
        base: "#1f0e11",
        base_rgb: "31, 14, 17",
        dark: "#45161e",
        mid: "#962639",
        bright: "#d94a5f",
        glow: "#ff94a2",
        urlbar_tint_rgb: "112, 30, 44",
        badge_bg_rgb: "54, 16, 22",
        accent_rgb: "217, 74, 95",
    },
    // 7: Nordic Gold (ylioppilaslehti)
    ProfilePalette {
        theme_name: "Nordic Gold",
        base: "#1c1509",
        base_rgb: "28, 21, 9",
        dark: "#3d2c0c",
        mid: "#8f6416",
        bright: "#cf9829",
        glow: "#ffe07d",
        urlbar_tint_rgb: "106, 74, 18",
        badge_bg_rgb: "46, 34, 11",
        accent_rgb: "207, 152, 41",
    },
    // 8: Electric Orchid (donutlabdev)
    ProfilePalette {
        theme_name: "Electric Orchid",
        base: "#1d0e1c",
        base_rgb: "29, 14, 28",
        dark: "#40173d",
        mid: "#8c2c82",
        bright: "#cc52bd",
        glow: "#ffa1f2",
        urlbar_tint_rgb: "104, 34, 96",
        badge_bg_rgb: "50, 18, 46",
        accent_rgb: "204, 82, 189",
    },
    // 9: Slate Indigo (fallback)
    ProfilePalette {
        theme_name: "Slate Indigo",
        base: "#111420",
        base_rgb: "17, 20, 32",
        dark: "#212842",
        mid: "#43538c",
        bright: "#6f86d6",
        glow: "#b5c6ff",
        urlbar_tint_rgb: "52, 64, 108",
        badge_bg_rgb: "24, 30, 50",
        accent_rgb: "111, 134, 214",
    },
    // 10: Jade Mint (fallback)
    ProfilePalette {
        theme_name: "Jade Mint",
        base: "#0b1918",
        base_rgb: "11, 25, 24",
        dark: "#123430",
        mid: "#23736a",
        bright: "#3db8aa",
        glow: "#87f2e5",
        urlbar_tint_rgb: "28, 88, 81",
        badge_bg_rgb: "14, 42, 38",
        accent_rgb: "61, 184, 170",
    },
    // 11: Terracotta (fallback)
    ProfilePalette {
        theme_name: "Terracotta",
        base: "#1d120e",
        base_rgb: "29, 18, 14",
        dark: "#402218",
        mid: "#8c462d",
        bright: "#cf704c",
        glow: "#ffb294",
        urlbar_tint_rgb: "106, 52, 34",
        badge_bg_rgb: "48, 24, 16",
        accent_rgb: "207, 112, 76",
    },
];

#[derive(Debug)]
pub struct Firefox {
    firefox_dirs: Vec<PathBuf>,
    python_bin: PathBuf,
}

impl Default for Firefox {
    fn default() -> Self {
        Self::new()
    }
}

impl Firefox {
    pub fn new() -> Self {
        let home = env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let config_home = env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));

        Self {
            firefox_dirs: vec![
                config_home.join("mozilla/firefox"),
                home.join(".mozilla/firefox"),
            ],
            python_bin: PathBuf::from("python3"),
        }
    }

    pub fn with_test_env(firefox_dirs: Vec<PathBuf>, python_bin: PathBuf) -> Self {
        Self {
            firefox_dirs,
            python_bin,
        }
    }

    fn discover_profiles(&self) -> Vec<FirefoxProfile> {
        let mut profiles = Vec::new();
        let mut seen_dirs = HashSet::new();

        for root in &self.firefox_dirs {
            if !root.is_dir() {
                continue;
            }
            let from_db = self.discover_from_profile_groups(root);
            let candidates = if from_db.is_empty() {
                discover_from_profiles_ini(root)
            } else {
                from_db
            };

            for profile in candidates {
                let key = fs::canonicalize(&profile.dir).unwrap_or_else(|_| profile.dir.clone());
                if seen_dirs.insert(key) {
                    profiles.push(profile);
                }
            }
        }

        profiles.sort_by(|a, b| a.dir.cmp(&b.dir));
        profiles
    }

    fn discover_from_profile_groups(&self, root: &Path) -> Vec<FirefoxProfile> {
        let groups_dir = root.join("Profile Groups");
        let Ok(entries) = fs::read_dir(&groups_dir) else {
            return Vec::new();
        };

        let mut db_paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("sqlite") && p.is_file())
            .collect();
        db_paths.sort();

        let mut found = Vec::new();
        let mut seen_dirs = HashSet::new();

        for db_path in db_paths {
            let Ok(output) = Command::new(&self.python_bin)
                .arg("-c")
                .arg(PROFILE_GROUPS_QUERY_PY)
                .arg(&db_path)
                .output()
            else {
                continue;
            };
            if !output.status.success() {
                continue;
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let mut cols = trimmed.split('\t');
                let Some(rel_path) = cols.next().map(str::trim).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let name = cols
                    .next()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(rel_path);
                let dir = root.join(rel_path);
                if dir.is_dir() && seen_dirs.insert(dir.clone()) {
                    found.push(FirefoxProfile {
                        name: name.to_string(),
                        dir,
                    });
                }
            }
        }

        found
    }

    fn is_profile_synced(&self, profile: &FirefoxProfile) -> Result<bool> {
        let expected = expected_profile_files(&profile.name);
        let chrome_dir = profile.dir.join("chrome");

        let svg_matches = read_optional_string(&chrome_dir.join(SVG_FILE_NAME))?.as_deref()
            == Some(expected.svg.as_str());
        if !svg_matches {
            return Ok(false);
        }

        let css_matches = read_optional_string(&chrome_dir.join(CSS_FILE_NAME))?.as_deref()
            == Some(expected.css.as_str());
        if !css_matches {
            return Ok(false);
        }

        let existing_chrome =
            read_optional_string(&chrome_dir.join(USER_CHROME_FILE_NAME))?.unwrap_or_default();
        let expected_chrome = upsert_user_chrome_import(&existing_chrome);
        if existing_chrome != expected_chrome {
            return Ok(false);
        }

        let existing_js =
            read_optional_string(&profile.dir.join(USER_JS_FILE_NAME))?.unwrap_or_default();
        let expected_js = upsert_user_js_pref(&existing_js);
        Ok(existing_js == expected_js)
    }

    fn sync_profile(&self, profile: &FirefoxProfile) -> Result<()> {
        let expected = expected_profile_files(&profile.name);
        let chrome_dir = profile.dir.join("chrome");
        fs::create_dir_all(&chrome_dir)
            .map_err(|err| Error(format!("failed to create {}: {err}", chrome_dir.display())))?;

        let svg_path = chrome_dir.join(SVG_FILE_NAME);
        if read_optional_string(&svg_path)?.as_deref() != Some(expected.svg.as_str()) {
            write_file_atomic(&svg_path, &expected.svg)
                .map_err(|err| Error(format!("failed to write {}: {err}", svg_path.display())))?;
        }

        let css_path = chrome_dir.join(CSS_FILE_NAME);
        if read_optional_string(&css_path)?.as_deref() != Some(expected.css.as_str()) {
            write_file_atomic(&css_path, &expected.css)
                .map_err(|err| Error(format!("failed to write {}: {err}", css_path.display())))?;
        }

        let user_chrome_path = chrome_dir.join(USER_CHROME_FILE_NAME);
        let existing_chrome = read_optional_string(&user_chrome_path)?.unwrap_or_default();
        let updated_chrome = upsert_user_chrome_import(&existing_chrome);
        if existing_chrome != updated_chrome {
            write_file_atomic(&user_chrome_path, &updated_chrome).map_err(|err| {
                Error(format!(
                    "failed to write {}: {err}",
                    user_chrome_path.display()
                ))
            })?;
        }

        let user_js_path = profile.dir.join(USER_JS_FILE_NAME);
        let existing_js = read_optional_string(&user_js_path)?.unwrap_or_default();
        let updated_js = upsert_user_js_pref(&existing_js);
        if existing_js != updated_js {
            write_file_atomic(&user_js_path, &updated_js).map_err(|err| {
                Error(format!("failed to write {}: {err}", user_js_path.display()))
            })?;
        }

        Ok(())
    }
}

impl Prefs for Firefox {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema == FIREFOX_SCHEMA
            && key == KEY_PROFILE_THEMES
            && self.discover_profiles().is_empty()
        {
            Some("no Firefox profiles found".to_string())
        } else {
            None
        }
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != FIREFOX_SCHEMA || key != KEY_PROFILE_THEMES {
            return Ok(None);
        }
        let profiles = self.discover_profiles();
        if profiles.is_empty() {
            return Ok(None);
        }
        for profile in &profiles {
            if !self.is_profile_synced(profile)? {
                return Ok(Some(Value::Bool(false)));
            }
        }
        Ok(Some(Value::Bool(true)))
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != FIREFOX_SCHEMA || key != KEY_PROFILE_THEMES {
            return Err(Error(format!("unknown firefox setting {schema} {key}")));
        }
        let Value::Bool(true) = value else {
            return Err(Error(format!(
                "firefox {key} only supports boolean true, got {value}"
            )));
        };

        let profiles = self.discover_profiles();
        if profiles.is_empty() {
            return Err(Error("no Firefox profiles found to theme".into()));
        }
        for profile in &profiles {
            self.sync_profile(profile)?;
        }

        match self.read(schema, key)? {
            Some(ref actual) if actual == value => Ok(()),
            Some(actual) => Err(Error(format!(
                "write did not take effect (read back: {actual})"
            ))),
            None => Err(Error("write did not take effect (value missing)".into())),
        }
    }
}

struct ExpectedProfileFiles {
    svg: String,
    css: String,
}

fn expected_profile_files(profile_name: &str) -> ExpectedProfileFiles {
    let palette = select_palette(profile_name);
    ExpectedProfileFiles {
        svg: render_theme_svg(profile_name, palette),
        css: render_theme_css(profile_name, palette),
    }
}

fn read_optional_string(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(Error(format!("failed to read {}: {err}", path.display()))),
    }
}

fn discover_from_profiles_ini(root: &Path) -> Vec<FirefoxProfile> {
    let ini_path = root.join("profiles.ini");
    let Ok(contents) = fs::read_to_string(&ini_path) else {
        return Vec::new();
    };

    let mut raw_profiles = Vec::new();
    let mut in_profile_section = false;
    let mut name: Option<String> = None;
    let mut path: Option<String> = None;
    let mut is_relative = true;

    let flush = |in_sec: bool,
                 name: &mut Option<String>,
                 path: &mut Option<String>,
                 is_rel: &mut bool,
                 out: &mut Vec<FirefoxProfile>| {
        if in_sec
            && let Some(p) = path.take()
            && !p.is_empty()
        {
            let resolved = if *is_rel {
                root.join(&p)
            } else {
                PathBuf::from(&p)
            };
            if resolved.is_dir() {
                let n = name
                    .take()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| p.clone());
                out.push(FirefoxProfile {
                    name: n,
                    dir: resolved,
                });
            }
        }
        *name = None;
        *path = None;
        *is_rel = true;
    };

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            flush(
                in_profile_section,
                &mut name,
                &mut path,
                &mut is_relative,
                &mut raw_profiles,
            );
            let section = &line[1..line.len() - 1];
            in_profile_section = section.starts_with("Profile");
            continue;
        }
        if !in_profile_section {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "Name" => name = Some(v.trim().to_string()),
                "Path" => path = Some(v.trim().to_string()),
                "IsRelative" => is_relative = v.trim() != "0",
                _ => {}
            }
        }
    }
    flush(
        in_profile_section,
        &mut name,
        &mut path,
        &mut is_relative,
        &mut raw_profiles,
    );

    if raw_profiles
        .iter()
        .any(|p| p.dir.join("prefs.js").is_file())
    {
        raw_profiles.retain(|p| p.dir.join("prefs.js").is_file());
    }
    raw_profiles
}

pub fn select_palette(profile_name: &str) -> &'static ProfilePalette {
    let lower = profile_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "gmail" => &PALETTES[0],
        "donut" => &PALETTES[1],
        "triac.dev" => &PALETTES[2],
        "triac.ai" => &PALETTES[3],
        "gma" => &PALETTES[4],
        "triac-hq" => &PALETTES[5],
        "intres" => &PALETTES[6],
        "ylioppilaslehti" => &PALETTES[7],
        "donutlabdev" => &PALETTES[8],
        _ => {
            let idx = (fnv1a64(lower.as_bytes()) as usize) % PALETTES.len();
            &PALETTES[idx]
        }
    }
}

pub fn escape_css_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '"' => out.push_str(r#"\""#),
            '\n' | '\r' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub fn render_theme_svg(profile_name: &str, palette: &ProfilePalette) -> String {
    const WIDTH: f64 = 1920.0;
    const HEIGHT: f64 = 120.0;
    const COLS: usize = 26;
    const ROWS: usize = 3;

    let seed = fnv1a64(profile_name.trim().to_ascii_lowercase().as_bytes()) ^ 0x9e37_79b9_7f4a_7c15;
    let mut rng = SplitMix64::new(seed);

    let cell_w = WIDTH / COLS as f64;
    let cell_h = HEIGHT / ROWS as f64;

    let mut grid = vec![vec![(0.0_f64, 0.0_f64); COLS + 1]; ROWS + 1];
    for (r, row) in grid.iter_mut().enumerate() {
        for (c, pt) in row.iter_mut().enumerate() {
            let base_x = c as f64 * cell_w;
            let base_y = r as f64 * cell_h;
            let x = if c == 0 {
                0.0
            } else if c == COLS {
                WIDTH
            } else {
                (base_x + rng.range(-0.36 * cell_w, 0.36 * cell_w)).clamp(4.0, WIDTH - 4.0)
            };
            let y = if r == 0 {
                0.0
            } else if r == ROWS {
                HEIGHT
            } else {
                (base_y + rng.range(-0.34 * cell_h, 0.34 * cell_h)).clamp(4.0, HEIGHT - 4.0)
            };
            *pt = (x, y);
        }
    }

    let base_rgb = parse_hex_rgb(palette.base);
    let dark_rgb = parse_hex_rgb(palette.dark);
    let mid_rgb = parse_hex_rgb(palette.mid);
    let bright_rgb = parse_hex_rgb(palette.bright);

    let mut polygons = String::with_capacity(16 * 1024);

    for r in 0..ROWS {
        for c in 0..COLS {
            let p00 = grid[r][c];
            let p10 = grid[r][c + 1];
            let p01 = grid[r + 1][c];
            let p11 = grid[r + 1][c + 1];

            let tris = if rng.next_bool() {
                [(p00, p10, p11), (p00, p11, p01)]
            } else {
                [(p00, p10, p01), (p10, p11, p01)]
            };

            for (a, b, d) in tris {
                let cx = (a.0 + b.0 + d.0) / 3.0;
                let cy = (a.1 + b.1 + d.1) / 3.0;
                let nx = (cx / WIDTH).clamp(0.0, 1.0);
                let ny = (cy / HEIGHT).clamp(0.0, 1.0);

                // Sculpt a crystalline highlight wave peaking across the center-right toolbar zone.
                let ridge = (-((nx - 0.56) / 0.27).powi(2)).exp();
                let secondary = 0.55 * (-((nx - 0.26) / 0.16).powi(2)).exp();
                let edge_fade = (1.0 - (nx - 0.5).abs() * 0.6).clamp(0.25, 1.0);
                let vertical_tilt = (1.0 - ny) * 0.12;
                let jitter = rng.range(-0.11, 0.14);

                let intensity =
                    (0.12 + 0.58 * ridge + 0.24 * secondary) * edge_fade + vertical_tilt + jitter;
                let t = intensity.clamp(0.0, 1.0);

                let rgb = sample_palette_ramp(base_rgb, dark_rgb, mid_rgb, bright_rgb, t);
                let color = format_hex_rgb(rgb);
                polygons.push_str(&format!(
                    "  <polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"{color}\" stroke=\"rgba(255,255,255,0.065)\" stroke-width=\"0.7\" stroke-linejoin=\"round\"/>\n",
                    a.0, a.1, b.0, b.1, d.0, d.1
                ));
            }
        }
    }

    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1920 120\" preserveAspectRatio=\"xMidYMid slice\">\n\
         <defs>\n\
           <linearGradient id=\"base-grad\" x1=\"0%\" y1=\"0%\" x2=\"100%\" y2=\"0%\">\n\
             <stop offset=\"0%\" stop-color=\"{base}\"/>\n\
             <stop offset=\"24%\" stop-color=\"{dark}\"/>\n\
             <stop offset=\"56%\" stop-color=\"{mid}\"/>\n\
             <stop offset=\"80%\" stop-color=\"{dark}\"/>\n\
             <stop offset=\"100%\" stop-color=\"{base}\"/>\n\
           </linearGradient>\n\
           <radialGradient id=\"studio-glow\" cx=\"64%\" cy=\"35%\" r=\"48%\">\n\
             <stop offset=\"0%\" stop-color=\"{glow}\" stop-opacity=\"0.15\"/>\n\
             <stop offset=\"100%\" stop-color=\"{glow}\" stop-opacity=\"0\"/>\n\
           </radialGradient>\n\
         </defs>\n\
         <rect width=\"1920\" height=\"120\" fill=\"url(#base-grad)\"/>\n\
         {polygons}\
         <ellipse cx=\"1230\" cy=\"42\" rx=\"760\" ry=\"95\" fill=\"url(#studio-glow)\"/>\n\
         </svg>\n",
        base = palette.base,
        dark = palette.dark,
        mid = palette.mid,
        glow = palette.glow,
    )
}

pub fn render_theme_css(profile_name: &str, palette: &ProfilePalette) -> String {
    let escaped_name = escape_css_string(profile_name);
    let badge_icon_uri = render_badge_icon_data_uri(palette.glow, palette.bright);

    format!(
        "/* Generated by lnxmaster for Firefox profile: {escaped_name} ({theme_name}) */\n\
         :root {{\n\
           --toolbox-background-color: {base} !important;\n\
           --toolbox-background-color-inactive: {base} !important;\n\
           --toolbox-text-color: #f4f9fc !important;\n\
           --toolbox-text-color-inactive: #b8c4cc !important;\n\
           --toolbar-text-color: #f4f9fc !important;\n\
           --lwt-text-color: #f4f9fc !important;\n\
           --toolbarbutton-icon-fill: #e8f1f6 !important;\n\
           --toolbar-background-color: transparent !important;\n\
           --toolbar-field-background-color: rgba({urlbar_tint_rgb}, 0.72) !important;\n\
           --urlbar-background-color: rgba({urlbar_tint_rgb}, 0.72) !important;\n\
           --toolbar-field-color: #ffffff !important;\n\
           --toolbar-field-border-color: rgba({accent_rgb}, 0.44) !important;\n\
           --toolbar-field-focus-background-color: rgba({base_rgb}, 0.94) !important;\n\
           --urlbar-background-color-focus: rgba({base_rgb}, 0.94) !important;\n\
           --toolbar-field-focus-color: #ffffff !important;\n\
           --toolbar-field-focus-border-color: rgba({accent_rgb}, 0.88) !important;\n\
           --chrome-content-separator-color: rgba({accent_rgb}, 0.36) !important;\n\
           --sidebar-background-color: {base} !important;\n\
           --sidebar-text-color: #e8f1f6 !important;\n\
           --tab-selected-bgcolor: rgba({urlbar_tint_rgb}, 0.48) !important;\n\
           --tab-selected-textcolor: #ffffff !important;\n\
         }}\n\
         \n\
         body {{\n\
           background-image: none !important;\n\
           background-color: {base} !important;\n\
         }}\n\
         \n\
         #navigator-toolbox {{\n\
           background-color: {base} !important;\n\
           background-image: url(\"{svg_file}\") !important;\n\
           background-size: cover !important;\n\
           background-position: center center !important;\n\
           background-repeat: no-repeat !important;\n\
           border-bottom: 1px solid rgba({accent_rgb}, 0.38) !important;\n\
         }}\n\
         \n\
         #TabsToolbar {{\n\
           background-color: transparent !important;\n\
           background-image: none !important;\n\
         }}\n\
         \n\
         #nav-bar {{\n\
           background-color: rgba({base_rgb}, 0.22) !important;\n\
           background-image: none !important;\n\
         }}\n\
         \n\
         #nav-bar:-moz-window-inactive {{\n\
           background-color: rgba({base_rgb}, 0.56) !important;\n\
         }}\n\
         \n\
         #urlbar-background,\n\
         #urlbar > .urlbar-background {{\n\
           background-color: rgba({urlbar_tint_rgb}, 0.72) !important;\n\
           border: 1px solid rgba({accent_rgb}, 0.44) !important;\n\
         }}\n\
         \n\
         #urlbar:is([focused], [open]) > .urlbar-background {{\n\
           background-color: rgba({base_rgb}, 0.94) !important;\n\
           border: 1px solid rgba({accent_rgb}, 0.88) !important;\n\
           box-shadow: 0 0 0 2px rgba({accent_rgb}, 0.24) !important;\n\
         }}\n\
         \n\
         #sidebar-main {{\n\
           background-color: {base} !important;\n\
           background-image: none !important;\n\
           border-inline-end: 1px solid rgba({accent_rgb}, 0.22) !important;\n\
         }}\n\
         \n\
         .tab-background:is([selected], [multiselected]) {{\n\
           background-color: rgba({urlbar_tint_rgb}, 0.48) !important;\n\
           outline: 1px solid rgba({accent_rgb}, 0.48) !important;\n\
           outline-offset: -1px !important;\n\
         }}\n\
         \n\
         #nav-bar:not([customizing]) #customizableui-special-spring2 {{\n\
           flex: 0 0 auto !important;\n\
           min-width: max-content !important;\n\
           max-width: none !important;\n\
           width: auto !important;\n\
           display: inline-flex !important;\n\
           align-items: center !important;\n\
           justify-content: center !important;\n\
           margin-inline: 10px 8px !important;\n\
           -moz-window-dragging: drag;\n\
         }}\n\
         \n\
         #nav-bar:not([customizing]):not(:has(#customizableui-special-spring2)) #PanelUI-button {{\n\
           display: inline-flex !important;\n\
           align-items: center !important;\n\
           gap: 8px !important;\n\
         }}\n\
         \n\
         #nav-bar:not([customizing]) #customizableui-special-spring2::before,\n\
         #nav-bar:not([customizing]):not(:has(#customizableui-special-spring2)) #PanelUI-button::before {{\n\
           content: \"{escaped_name}\";\n\
           font-family: \"Montserrat\", \"Adwaita Sans\", system-ui, sans-serif !important;\n\
           font-weight: 700 !important;\n\
           font-size: 11.5px !important;\n\
           letter-spacing: 0.12em !important;\n\
           text-transform: uppercase !important;\n\
           line-height: 1 !important;\n\
           white-space: nowrap !important;\n\
           color: #f4f9fc !important;\n\
           text-shadow: 0 1px 2px rgba(0, 0, 0, 0.55) !important;\n\
           height: 26px !important;\n\
           display: inline-flex !important;\n\
           align-items: center !important;\n\
           padding-inline: 27px 13px !important;\n\
           border-radius: 999px !important;\n\
           background-color: rgba({badge_bg_rgb}, 0.78) !important;\n\
           background-image: url(\"{badge_icon_uri}\") !important;\n\
           background-position: left 10px center !important;\n\
           background-repeat: no-repeat !important;\n\
           background-size: 11px 11px !important;\n\
           border: 1px solid rgba({accent_rgb}, 0.65) !important;\n\
           box-shadow: 0 1px 6px rgba(0, 0, 0, 0.36), inset 0 1px 0 rgba(255, 255, 255, 0.16), 0 0 12px rgba({accent_rgb}, 0.24) !important;\n\
           -moz-window-dragging: drag;\n\
         }}\n\
         \n\
         #nav-bar:not([customizing]):-moz-window-inactive #customizableui-special-spring2::before,\n\
         #nav-bar:not([customizing]):not(:has(#customizableui-special-spring2)):-moz-window-inactive #PanelUI-button::before {{\n\
           opacity: 0.62 !important;\n\
         }}\n",
        theme_name = palette.theme_name,
        base = palette.base,
        base_rgb = palette.base_rgb,
        urlbar_tint_rgb = palette.urlbar_tint_rgb,
        badge_bg_rgb = palette.badge_bg_rgb,
        accent_rgb = palette.accent_rgb,
        svg_file = SVG_FILE_NAME,
    )
}

fn render_badge_icon_data_uri(glow_hex: &str, bright_hex: &str) -> String {
    let glow = glow_hex.trim_start_matches('#');
    let bright = bright_hex.trim_start_matches('#');
    format!(
        "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'%3E%3Cpolygon points='8,1 14,8 8,15 2,8' fill='%23{bright}' fill-opacity='0.35' stroke='%23{glow}' stroke-width='1.5' stroke-linejoin='round'/%3E%3Cpolygon points='8,1 14,8 8,8' fill='%23{glow}' fill-opacity='0.55'/%3E%3Cpolygon points='8,8 2,8 8,15' fill='%23{glow}' fill-opacity='0.28'/%3E%3C/svg%3E"
    )
}

pub fn upsert_user_chrome_import(existing: &str) -> String {
    let stripped = strip_managed_block(existing, CSS_BEGIN_MARKER, CSS_END_MARKER);
    let managed =
        format!("{CSS_BEGIN_MARKER}\n@import url(\"{CSS_FILE_NAME}\");\n{CSS_END_MARKER}\n");

    let mut lines: Vec<&str> = stripped.lines().collect();
    let charset_idx = lines
        .iter()
        .position(|l| !l.trim().is_empty())
        .filter(|&i| {
            lines[i]
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("@charset")
        });

    let mut out = String::new();
    if let Some(idx) = charset_idx {
        for line in &lines[..=idx] {
            out.push_str(line);
            out.push('\n');
        }
        out.push_str(&managed);
        lines.drain(..=idx);
    } else {
        out.push_str(&managed);
    }

    let rest = lines.join("\n");
    let rest_trimmed = rest.trim_start_matches('\n');
    if !rest_trimmed.is_empty() {
        out.push('\n');
        out.push_str(rest_trimmed);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

pub fn upsert_user_js_pref(existing: &str) -> String {
    let stripped = strip_managed_block(existing, JS_BEGIN_MARKER, JS_END_MARKER);
    let mut kept_lines = Vec::new();
    for line in stripped.lines() {
        let trimmed = line.trim();
        if trimmed.contains("toolkit.legacyUserProfileCustomizations.stylesheets") {
            continue;
        }
        kept_lines.push(line);
    }

    let out = kept_lines.join("\n");
    let trimmed_end = out.trim_end_matches('\n');
    let mut final_out = String::new();
    if !trimmed_end.is_empty() {
        final_out.push_str(trimmed_end);
        final_out.push_str("\n\n");
    }
    final_out.push_str(JS_BEGIN_MARKER);
    final_out.push('\n');
    final_out.push_str(USER_JS_PREF_LINE);
    final_out.push('\n');
    final_out.push_str(JS_END_MARKER);
    final_out.push('\n');
    final_out
}

fn strip_managed_block(text: &str, begin: &str, end: &str) -> String {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == begin {
            inside = true;
            continue;
        }
        if inside {
            if trimmed == end {
                inside = false;
            }
            continue;
        }
        out.push(line);
    }
    out.join("\n")
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        let v = self.next_u64() >> 11;
        v as f64 / ((1u64 << 53) as f64)
    }

    fn next_bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    fn range(&mut self, min: f64, max: f64) -> f64 {
        min + (max - min) * self.next_f64()
    }
}

fn parse_hex_rgb(hex: &str) -> (u8, u8, u8) {
    let h = hex.trim_start_matches('#');
    let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(0);
    let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(0);
    let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(0);
    (r, g, b)
}

fn format_hex_rgb((r, g, b): (u8, u8, u8)) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f64) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| -> u8 {
        ((f64::from(x) + (f64::from(y) - f64::from(x)) * t).round()).clamp(0.0, 255.0) as u8
    };
    (ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

fn sample_palette_ramp(
    base: (u8, u8, u8),
    dark: (u8, u8, u8),
    mid: (u8, u8, u8),
    bright: (u8, u8, u8),
    t: f64,
) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    if t < 0.30 {
        lerp_rgb(base, dark, t / 0.30)
    } else if t < 0.72 {
        lerp_rgb(dark, mid, (t - 0.30) / 0.42)
    } else {
        lerp_rgb(mid, bright, (t - 0.72) / 0.28)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_profiles_map_to_distinct_palettes() {
        let names = [
            "gmail",
            "donut",
            "triac.dev",
            "triac.ai",
            "gma",
            "triac-hq",
            "intres",
            "ylioppilaslehti",
            "donutlabdev",
        ];
        let mut seen = HashSet::new();
        for name in names {
            let p = select_palette(name);
            assert!(
                seen.insert(p.theme_name),
                "duplicate theme palette {} for {name}",
                p.theme_name
            );
        }
        assert_eq!(select_palette("GMAIL").theme_name, "Lagoon Teal");
    }

    #[test]
    fn unknown_profile_maps_deterministically() {
        let p1 = select_palette("work-staging");
        let p2 = select_palette("WORK-STAGING");
        assert_eq!(p1, p2);
    }

    #[test]
    fn css_escapes_quotes_backslashes_and_newlines() {
        assert_eq!(escape_css_string("dev\"qa\\1\n2\r"), r#"dev\"qa\\1 2 "#);
    }

    #[test]
    fn svg_generation_is_deterministic_and_distinct() {
        let gmail_svg_1 = render_theme_svg("gmail", select_palette("gmail"));
        let gmail_svg_2 = render_theme_svg("gmail", select_palette("gmail"));
        let donut_svg = render_theme_svg("donut", select_palette("donut"));

        assert_eq!(gmail_svg_1, gmail_svg_2);
        assert_ne!(gmail_svg_1, donut_svg);
        assert!(gmail_svg_1.contains("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(gmail_svg_1.contains("<polygon "));
    }

    #[test]
    fn user_chrome_import_places_block_after_charset_and_preserves_existing() {
        let existing = "@charset \"UTF-8\";\n\n/* my rule */\n#sidebar { color: red; }\n";
        let updated = upsert_user_chrome_import(existing);
        assert!(updated.starts_with("@charset \"UTF-8\";\n/* BEGIN lnxmaster"));
        assert!(updated.contains("@import url(\"lnxmaster-profile-theme.css\");"));
        assert!(updated.contains("#sidebar { color: red; }"));
        assert_eq!(upsert_user_chrome_import(&updated), updated);
    }

    #[test]
    fn user_js_upsert_preserves_other_prefs_and_is_idempotent() {
        let existing = "user_pref(\"browser.startup.page\", 3);\nuser_pref(\"toolkit.legacyUserProfileCustomizations.stylesheets\", false);\n";
        let updated = upsert_user_js_pref(existing);
        assert!(updated.contains("user_pref(\"browser.startup.page\", 3);"));
        assert!(!updated.contains("stylesheets\", false"));
        assert!(updated.contains("stylesheets\", true"));
        assert_eq!(upsert_user_js_pref(&updated), updated);
    }
}
