//! GNOME Mutter DisplayConfig backend using the `gdbus` CLI.
//!
//! Manages Variable Refresh Rate (VRR) on GNOME 46+ / Mutter via
//! `org.gnome.Mutter.DisplayConfig.GetCurrentState` and `ApplyMonitorsConfig`
//! (method 2 = persistent, which applies live and updates `~/.config/monitors.xml`).
//! Skips cleanly on non-GNOME desktops, headless sessions, or monitors without VRR modes.

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::DISPLAY_SCHEMA;
use crate::value::Value;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

const DEST: &str = "org.gnome.Mutter.DisplayConfig";
const OBJECT_PATH: &str = "/org/gnome/Mutter/DisplayConfig";
const GET_STATE_METHOD: &str = "org.gnome.Mutter.DisplayConfig.GetCurrentState";
const APPLY_CONFIG_METHOD: &str = "org.gnome.Mutter.DisplayConfig.ApplyMonitorsConfig";

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayMode {
    pub id: String,
    pub width: i32,
    pub height: i32,
    pub refresh_rate: f64,
    pub is_current: bool,
    pub is_vrr: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PhysicalMonitor {
    pub connector: String,
    pub modes: Vec<DisplayMode>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LogicalMonitor {
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: u32,
    pub primary: bool,
    pub connectors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayState {
    pub serial: u32,
    pub monitors: Vec<PhysicalMonitor>,
    pub logical_monitors: Vec<LogicalMonitor>,
    pub layout_mode: Option<u32>,
}

#[derive(Debug)]
pub struct Display {
    gdbus_bin: PathBuf,
}

impl Default for Display {
    fn default() -> Self {
        Self::new()
    }
}

impl Display {
    pub fn new() -> Self {
        Self {
            gdbus_bin: PathBuf::from("gdbus"),
        }
    }

    /// Creates a backend invoking `gdbus_bin`, for tests.
    pub fn with_bin(gdbus_bin: impl Into<PathBuf>) -> Self {
        Self {
            gdbus_bin: gdbus_bin.into(),
        }
    }

    fn get_state(&self) -> std::result::Result<DisplayState, StateError> {
        let output = Command::new(&self.gdbus_bin)
            .args([
                "call",
                "--session",
                "--dest",
                DEST,
                "--object-path",
                OBJECT_PATH,
                "--method",
                GET_STATE_METHOD,
            ])
            .output()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    StateError::Unavailable
                } else {
                    StateError::Other(Error(format!("failed to run gdbus: {err}")))
                }
            })?;

        if !output.status.success() {
            return Err(StateError::Unavailable);
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_current_state(&stdout).map_err(|msg| StateError::Other(Error(msg)))
    }

    fn apply_config(&self, state: &DisplayState, enable_vrr: bool) -> Result<()> {
        let (logical_arg, props_arg) = build_apply_args(state, enable_vrr)?;
        let serial_arg = state.serial.to_string();
        let output = Command::new(&self.gdbus_bin)
            .args([
                "call",
                "--session",
                "--dest",
                DEST,
                "--object-path",
                OBJECT_PATH,
                "--method",
                APPLY_CONFIG_METHOD,
                &serial_arg,
                "2",
                &logical_arg,
                &props_arg,
            ])
            .output()
            .map_err(|err| Error(format!("failed to run gdbus: {err}")))?;

        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            let msg = if stderr.is_empty() {
                format!("gdbus ApplyMonitorsConfig exited with {}", output.status)
            } else {
                stderr
            };
            Err(Error(msg))
        }
    }
}

enum StateError {
    Unavailable,
    Other(Error),
}

impl Prefs for Display {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != DISPLAY_SCHEMA || key != "variable-refresh-rate" {
            return None;
        }
        match self.get_state() {
            Ok(state) => {
                if vrr_status(&state).is_none() {
                    Some("no VRR-capable display connected".into())
                } else {
                    None
                }
            }
            Err(StateError::Unavailable) => Some("GNOME DisplayConfig unavailable".into()),
            Err(StateError::Other(_)) => None,
        }
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != DISPLAY_SCHEMA || key != "variable-refresh-rate" {
            return Err(Error(format!("unknown display setting {schema}.{key}")));
        }
        let state = match self.get_state() {
            Ok(s) => s,
            Err(StateError::Unavailable) => return Ok(None),
            Err(StateError::Other(e)) => return Err(e),
        };
        Ok(vrr_status(&state).map(Value::Bool))
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != DISPLAY_SCHEMA || key != "variable-refresh-rate" {
            return Err(Error(format!("unknown display setting {schema}.{key}")));
        }
        let Value::Bool(want_vrr) = *value else {
            return Err(Error(format!(
                "display.variable-refresh-rate expects a bool, got {value}"
            )));
        };
        let state = match self.get_state() {
            Ok(s) => s,
            Err(StateError::Unavailable) => {
                return Err(Error("GNOME DisplayConfig unavailable".into()));
            }
            Err(StateError::Other(e)) => return Err(e),
        };
        self.apply_config(&state, want_vrr)
    }
}

/// Returns `None` if no active monitor supports VRR at its current resolution/refresh rate,
/// `Some(true)` if all active VRR-capable monitors are currently using VRR, and `Some(false)`
/// if at least one active VRR-capable monitor is currently in fixed refresh-rate mode.
pub fn vrr_status(state: &DisplayState) -> Option<bool> {
    let by_conn: HashMap<&str, &PhysicalMonitor> = state
        .monitors
        .iter()
        .map(|m| (m.connector.as_str(), m))
        .collect();

    let mut capable = 0usize;
    let mut enabled = 0usize;

    for lm in &state.logical_monitors {
        for conn in &lm.connectors {
            let Some(mon) = by_conn.get(conn.as_str()) else {
                continue;
            };
            let Some(cur) = mon.modes.iter().find(|m| m.is_current) else {
                continue;
            };
            if cur.is_vrr {
                capable += 1;
                enabled += 1;
            } else if find_matching_mode(mon, cur, true).is_some() {
                capable += 1;
            }
        }
    }

    if capable == 0 {
        None
    } else {
        Some(enabled == capable)
    }
}

fn find_matching_mode<'a>(
    mon: &'a PhysicalMonitor,
    cur: &'a DisplayMode,
    want_vrr: bool,
) -> Option<&'a DisplayMode> {
    if cur.is_vrr == want_vrr {
        return Some(cur);
    }
    let expected_id = if want_vrr {
        format!("{}+vrr", cur.id)
    } else {
        cur.id.strip_suffix("+vrr").unwrap_or(&cur.id).to_string()
    };
    if let Some(exact) = mon
        .modes
        .iter()
        .find(|m| m.is_vrr == want_vrr && m.id == expected_id)
    {
        return Some(exact);
    }
    mon.modes.iter().find(|m| {
        m.is_vrr == want_vrr
            && m.width == cur.width
            && m.height == cur.height
            && (m.refresh_rate - cur.refresh_rate).abs() < 0.05
    })
}

fn format_gvariant_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('\'');
    out
}

pub fn build_apply_args(state: &DisplayState, enable_vrr: bool) -> Result<(String, String)> {
    let by_conn: HashMap<&str, &PhysicalMonitor> = state
        .monitors
        .iter()
        .map(|m| (m.connector.as_str(), m))
        .collect();

    let mut logical_entries = Vec::with_capacity(state.logical_monitors.len());
    for lm in &state.logical_monitors {
        let mut mon_entries = Vec::with_capacity(lm.connectors.len());
        for conn in &lm.connectors {
            let mon = by_conn.get(conn.as_str()).ok_or_else(|| {
                Error(format!(
                    "logical monitor references unknown connector '{conn}'"
                ))
            })?;
            let cur = mon
                .modes
                .iter()
                .find(|m| m.is_current)
                .ok_or_else(|| Error(format!("monitor '{conn}' has no current mode")))?;
            let target = find_matching_mode(mon, cur, enable_vrr).unwrap_or(cur);
            mon_entries.push(format!(
                "({}, {}, {{}})",
                format_gvariant_str(conn),
                format_gvariant_str(&target.id)
            ));
        }
        logical_entries.push(format!(
            "({}, {}, {}, uint32 {}, {}, [{}])",
            lm.x,
            lm.y,
            lm.scale,
            lm.transform,
            if lm.primary { "true" } else { "false" },
            mon_entries.join(", ")
        ));
    }

    let logical_arg = format!("[{}]", logical_entries.join(", "));
    let props_arg = match state.layout_mode {
        Some(lm) => format!("{{'layout-mode': <uint32 {lm}>}}"),
        None => "@a{sv} {}".to_string(),
    };
    Ok((logical_arg, props_arg))
}

// --- Minimal GVariant text parser for `gdbus call ... GetCurrentState` ---

#[derive(Debug, Clone, PartialEq)]
enum Gv {
    Str(String),
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Tuple(Vec<Gv>),
    Array(Vec<Gv>),
    Dict(Vec<(Gv, Gv)>),
    Variant(Box<Gv>),
}

impl Gv {
    fn unbox(&self) -> &Gv {
        match self {
            Gv::Variant(inner) => inner.unbox(),
            other => other,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self.unbox() {
            Gv::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self.unbox() {
            Gv::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn as_i64(&self) -> Option<i64> {
        match self.unbox() {
            Gv::Int(n) => Some(*n),
            Gv::Uint(n) => i64::try_from(*n).ok(),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self.unbox() {
            Gv::Uint(n) => Some(*n),
            Gv::Int(n) if *n >= 0 => Some(*n as u64),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self.unbox() {
            Gv::Float(f) => Some(*f),
            Gv::Int(n) => Some(*n as f64),
            Gv::Uint(n) => Some(*n as f64),
            _ => None,
        }
    }

    fn as_tuple(&self) -> Option<&[Gv]> {
        match self.unbox() {
            Gv::Tuple(v) => Some(v),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Gv]> {
        match self.unbox() {
            Gv::Array(v) => Some(v),
            _ => None,
        }
    }

    fn dict_get(&self, key: &str) -> Option<&Gv> {
        match self.unbox() {
            Gv::Dict(entries) => entries
                .iter()
                .find(|(k, _)| k.as_str() == Some(key))
                .map(|(_, v)| v),
            _ => None,
        }
    }
}

struct GvParser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> GvParser<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            src: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn skip_type_annotation(&mut self) {
        // Optional `@...` type prefix (e.g. `@a{sv} {}`)
        if self.peek() == Some(b'@') {
            self.pos += 1;
            while self.pos < self.src.len() && !self.src[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            self.skip_ws();
        }
    }

    fn parse(&mut self) -> std::result::Result<Gv, String> {
        self.skip_ws();
        self.skip_type_annotation();
        match self.peek() {
            Some(b'(') => self.parse_tuple(),
            Some(b'[') => self.parse_array(),
            Some(b'{') => self.parse_dict(),
            Some(b'<') => self.parse_variant(),
            Some(b'\'') | Some(b'"') => self.parse_string().map(Gv::Str),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(false),
            Some(c) if c.is_ascii_alphabetic() => self.parse_word(),
            Some(c) => Err(format!(
                "unexpected char '{}' at offset {}",
                c as char, self.pos
            )),
            None => Err("unexpected EOF in GVariant".into()),
        }
    }

    fn parse_word(&mut self) -> std::result::Result<Gv, String> {
        let start = self.pos;
        while self.pos < self.src.len()
            && (self.src[self.pos].is_ascii_alphanumeric() || self.src[self.pos] == b'_')
        {
            self.pos += 1;
        }
        let word = std::str::from_utf8(&self.src[start..self.pos])
            .map_err(|_| "invalid utf8 in GVariant word")?;
        match word {
            "true" => Ok(Gv::Bool(true)),
            "false" => Ok(Gv::Bool(false)),
            "uint16" | "uint32" | "uint64" | "byte" => {
                self.skip_ws();
                self.parse_number(true)
            }
            "int16" | "int32" | "int64" | "double" => {
                self.skip_ws();
                self.parse_number(false)
            }
            other => Err(format!("unexpected GVariant keyword '{other}'")),
        }
    }

    fn parse_number(&mut self, unsigned: bool) -> std::result::Result<Gv, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut is_float = false;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else if matches!(b, b'.' | b'e' | b'E') {
                is_float = true;
                self.pos += 1;
                if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
        let s = std::str::from_utf8(&self.src[start..self.pos])
            .map_err(|_| "invalid utf8 in GVariant number")?;
        if is_float {
            let f: f64 = s
                .parse()
                .map_err(|_| format!("invalid float '{s}' in GVariant"))?;
            Ok(Gv::Float(f))
        } else if unsigned {
            let n: u64 = s
                .parse()
                .map_err(|_| format!("invalid uint '{s}' in GVariant"))?;
            Ok(Gv::Uint(n))
        } else {
            let n: i64 = s
                .parse()
                .map_err(|_| format!("invalid int '{s}' in GVariant"))?;
            Ok(Gv::Int(n))
        }
    }

    fn parse_string(&mut self) -> std::result::Result<String, String> {
        let quote = self.src[self.pos];
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            self.pos += 1;
            if b == quote {
                return Ok(out);
            }
            if b == b'\\' {
                if self.pos >= self.src.len() {
                    return Err("unterminated escape in GVariant string".into());
                }
                let esc = self.src[self.pos];
                self.pos += 1;
                match esc {
                    b'\'' => out.push('\''),
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    other => out.push(other as char),
                }
            } else {
                let start = self.pos - 1;
                let s = std::str::from_utf8(&self.src[start..])
                    .map_err(|_| "invalid utf8 in GVariant string")?;
                let ch = s.chars().next().ok_or("unexpected eof")?;
                out.push(ch);
                self.pos = start + ch.len_utf8();
            }
        }
        Err("unterminated GVariant string".into())
    }

    fn parse_variant(&mut self) -> std::result::Result<Gv, String> {
        self.pos += 1; // '<'
        let inner = self.parse()?;
        self.skip_ws();
        if self.peek() != Some(b'>') {
            return Err(format!("expected '>' at offset {}", self.pos));
        }
        self.pos += 1;
        Ok(Gv::Variant(Box::new(inner)))
    }

    fn parse_tuple(&mut self) -> std::result::Result<Gv, String> {
        self.pos += 1; // '('
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b')') {
            self.pos += 1;
            return Ok(Gv::Tuple(items));
        }
        loop {
            items.push(self.parse()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b')') {
                        self.pos += 1;
                        return Ok(Gv::Tuple(items));
                    }
                }
                Some(b')') => {
                    self.pos += 1;
                    return Ok(Gv::Tuple(items));
                }
                _ => return Err(format!("expected ',' or ')' at offset {}", self.pos)),
            }
        }
    }

    fn parse_array(&mut self) -> std::result::Result<Gv, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Gv::Array(items));
        }
        loop {
            items.push(self.parse()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Gv::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' at offset {}", self.pos)),
            }
        }
    }

    fn parse_dict(&mut self) -> std::result::Result<Gv, String> {
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Gv::Dict(entries));
        }
        loop {
            let k = self.parse()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' in dict at offset {}", self.pos));
            }
            self.pos += 1;
            let v = self.parse()?;
            entries.push((k, v));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Gv::Dict(entries));
                }
                _ => return Err(format!("expected ',' or '}}' at offset {}", self.pos)),
            }
        }
    }
}

pub fn parse_current_state(raw: &str) -> std::result::Result<DisplayState, String> {
    let mut parser = GvParser::new(raw);
    let root = parser.parse()?;
    let top = root
        .as_tuple()
        .ok_or("GetCurrentState root is not a tuple")?;
    if top.len() < 4 {
        return Err(format!(
            "GetCurrentState tuple too short: {} elements",
            top.len()
        ));
    }

    let serial = top[0]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("missing serial u32")?;

    let mut monitors = Vec::new();
    for mon_gv in top[1].as_array().ok_or("monitors field is not an array")? {
        let mon_tup = mon_gv.as_tuple().ok_or("monitor entry is not a tuple")?;
        let spec = mon_tup
            .first()
            .and_then(Gv::as_tuple)
            .ok_or("monitor spec is not a tuple")?;
        let connector = spec
            .first()
            .and_then(Gv::as_str)
            .ok_or("monitor connector is not a string")?
            .to_string();

        let mut modes = Vec::new();
        for mode_gv in mon_tup
            .get(1)
            .and_then(Gv::as_array)
            .ok_or("monitor modes is not an array")?
        {
            let mt = mode_gv.as_tuple().ok_or("mode entry is not a tuple")?;
            if mt.len() < 7 {
                return Err("mode tuple too short".into());
            }
            let id = mt[0].as_str().ok_or("mode id is not a string")?.to_string();
            let width = mt[1]
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .ok_or("mode width is not i32")?;
            let height = mt[2]
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .ok_or("mode height is not i32")?;
            let refresh_rate = mt[3].as_f64().ok_or("mode refresh_rate is not f64")?;
            let props = &mt[6];
            let is_current = props
                .dict_get("is-current")
                .and_then(Gv::as_bool)
                .unwrap_or(false);
            let is_vrr = props
                .dict_get("refresh-rate-mode")
                .and_then(Gv::as_str)
                .is_some_and(|s| s == "variable");
            modes.push(DisplayMode {
                id,
                width,
                height,
                refresh_rate,
                is_current,
                is_vrr,
            });
        }
        monitors.push(PhysicalMonitor { connector, modes });
    }

    let mut logical_monitors = Vec::new();
    for lm_gv in top[2]
        .as_array()
        .ok_or("logical_monitors field is not an array")?
    {
        let lt = lm_gv
            .as_tuple()
            .ok_or("logical_monitor entry is not a tuple")?;
        if lt.len() < 6 {
            return Err("logical_monitor tuple too short".into());
        }
        let x = lt[0]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or("logical_monitor x is not i32")?;
        let y = lt[1]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or("logical_monitor y is not i32")?;
        let scale = lt[2].as_f64().ok_or("logical_monitor scale is not f64")?;
        let transform = lt[3]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("logical_monitor transform is not u32")?;
        let primary = lt[4]
            .as_bool()
            .ok_or("logical_monitor primary is not bool")?;
        let mut connectors = Vec::new();
        for spec_gv in lt[5]
            .as_array()
            .ok_or("logical_monitor specs is not an array")?
        {
            let spec = spec_gv.as_tuple().ok_or("monitor spec is not a tuple")?;
            let conn = spec
                .first()
                .and_then(Gv::as_str)
                .ok_or("connector is not a string")?
                .to_string();
            connectors.push(conn);
        }
        logical_monitors.push(LogicalMonitor {
            x,
            y,
            scale,
            transform,
            primary,
            connectors,
        });
    }

    let layout_mode = top[3]
        .dict_get("layout-mode")
        .and_then(Gv::as_u64)
        .and_then(|n| u32::try_from(n).ok());

    Ok(DisplayState {
        serial,
        monitors,
        logical_monitors,
        layout_mode,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_VRR_OFF: &str = "(uint32 4, [(('eDP-1', 'SDC', 'ATNA40HQ09-0 ', '0x0000003b'), [('2880x1800@120.000', 2880, 1800, 120.00016784667969, 1.6666666269302368, [1.0, 1.6666666269302368], {'is-preferred': <true>, 'is-current': <true>}), ('2880x1800@120.000+vrr', 2880, 1800, 120.00016784667969, 1.6666666269302368, [1.0, 1.6666666269302368], {'refresh-rate-mode': <'variable'>})], {'is-builtin': <true>})], [(0, 0, 1.6666666269302368, uint32 0, true, [('eDP-1', 'SDC', 'ATNA40HQ09-0 ', '0x0000003b')], @a{sv} {})], {'layout-mode': <uint32 1>})";

    const SAMPLE_VRR_ON: &str = "(uint32 5, [(('eDP-1', 'SDC', 'ATNA40HQ09-0 ', '0x0000003b'), [('2880x1800@120.000', 2880, 1800, 120.00016784667969, 1.6666666269302368, [1.0], {'is-preferred': <true>}), ('2880x1800@120.000+vrr', 2880, 1800, 120.00016784667969, 1.6666666269302368, [1.0], {'is-current': <true>, 'refresh-rate-mode': <'variable'>})], {'is-builtin': <true>})], [(0, 0, 1.6666666269302368, uint32 0, true, [('eDP-1', 'SDC', 'ATNA40HQ09-0 ', '0x0000003b')], @a{sv} {})], {'layout-mode': <uint32 1>})";

    const SAMPLE_NO_VRR: &str = "(uint32 2, [(('HDMI-1', 'GSM', 'LG HDR 4K', '402'), [('3840x2160@59.997', 3840, 2160, 59.997, 1.25, [1.0, 1.25], {'is-current': <true>})], {})], [(0, 0, 1.25, uint32 0, true, [('HDMI-1', 'GSM', 'LG HDR 4K', '402')], @a{sv} {})], {'layout-mode': <uint32 1>})";

    #[test]
    fn parses_vrr_off_and_builds_enable_args() {
        let state = parse_current_state(SAMPLE_VRR_OFF).unwrap();
        assert_eq!(state.serial, 4);
        assert_eq!(state.layout_mode, Some(1));
        assert_eq!(vrr_status(&state), Some(false));

        let (logical, props) = build_apply_args(&state, true).unwrap();
        assert!(logical.contains("'2880x1800@120.000+vrr'"));
        assert_eq!(props, "{'layout-mode': <uint32 1>}");
    }

    #[test]
    fn parses_vrr_on_state() {
        let state = parse_current_state(SAMPLE_VRR_ON).unwrap();
        assert_eq!(vrr_status(&state), Some(true));
    }

    #[test]
    fn non_vrr_monitor_returns_none_for_skip() {
        let state = parse_current_state(SAMPLE_NO_VRR).unwrap();
        assert_eq!(vrr_status(&state), None);
    }
}
