//! Parse and format GLib GVariant text used by `gsettings get` and `gsettings set`.

use crate::error::{Error, Result};
use crate::value::Value;
use std::borrow::Cow;

/// Parses a single line of `gsettings get` output into a typed [`Value`].
pub fn parse(raw: &str) -> Value {
    let s = raw.trim();
    match s {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }

    for prefix in ["uint16 ", "uint32 ", "uint64 "] {
        if let Some(rest) = s.strip_prefix(prefix)
            && let Ok(u) = rest.trim().parse::<u64>()
        {
            return Value::Uint(u);
        }
    }

    for prefix in ["int16 ", "int32 ", "int64 "] {
        if let Some(rest) = s.strip_prefix(prefix)
            && let Ok(i) = rest.trim().parse::<i64>()
        {
            return Value::Int(i);
        }
    }

    if let Some(unescaped) = parse_quoted_string(s) {
        return Value::Str(Cow::Owned(unescaped));
    }

    if let Ok(i) = s.parse::<i64>() {
        return Value::Int(i);
    }

    if (s.contains('.') || s.contains('e') || s.contains('E'))
        && let Ok(x) = s.parse::<f64>()
        && x.is_finite()
    {
        return Value::Float(x);
    }

    Value::Unsupported(s.to_owned())
}

fn parse_quoted_string(s: &str) -> Option<String> {
    let quote = s.as_bytes().first().copied()?;
    if (quote != b'\'' && quote != b'"') || s.len() < 2 || s.as_bytes().last() != Some(&quote) {
        return None;
    }
    let inner = &s[1..s.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next()? {
                '\\' => out.push('\\'),
                '\'' => out.push('\''),
                '"' => out.push('"'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else if c as u32 == quote as u32 {
            // Unescaped closing quote inside the string means this is a compound value
            // such as `'a', 'b'`.
            return None;
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// Formats a [`Value`] as a GVariant literal accepted by `gsettings set`.
pub fn format(value: &Value) -> Result<String> {
    match value {
        Value::Bool(true) => Ok("true".into()),
        Value::Bool(false) => Ok("false".into()),
        Value::Int(i) => Ok(i.to_string()),
        Value::Uint(u) => Ok(u.to_string()),
        Value::Float(x) if x.is_finite() => Ok(format!("{x:?}")),
        Value::Float(x) => Err(Error(format!("epäkelpo liukuluku: {x}"))),
        Value::Str(s) => {
            let mut out = String::with_capacity(s.len() + 2);
            out.push('\'');
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '\'' => out.push_str("\\'"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    other => out.push(other),
                }
            }
            out.push('\'');
            Ok(out)
        }
        Value::Unsupported(raw) => Err(Error(format!("arvotyyppiä ei voi kirjoittaa: {raw}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_gvariant_types() {
        assert_eq!(parse("true\n"), Value::Bool(true));
        assert_eq!(parse("false"), Value::Bool(false));
        assert_eq!(parse("uint32 225\n"), Value::Uint(225));
        assert_eq!(parse("uint64 9000"), Value::Uint(9000));
        assert_eq!(parse("int32 -7"), Value::Int(-7));
        assert_eq!(parse("42"), Value::Int(42));
        assert_eq!(parse("-0.25"), Value::Float(-0.25));
        assert_eq!(parse("1.0"), Value::Float(1.0));
        assert_eq!(
            parse("'prefer-dark'\n"),
            Value::Str(Cow::Borrowed("prefer-dark"))
        );
        assert_eq!(
            parse("'it\\'s a \\\\test'"),
            Value::Str(Cow::Borrowed("it's a \\test"))
        );
        assert_eq!(parse("\"can't\""), Value::Str(Cow::Borrowed("can't")));
    }

    #[test]
    fn compound_values_parse_as_unsupported() {
        assert_eq!(
            parse("[('xkb', 'fi')]"),
            Value::Unsupported("[('xkb', 'fi')]".into())
        );
        assert_eq!(parse("@as []"), Value::Unsupported("@as []".into()));
        assert_eq!(parse("'a', 'b'"), Value::Unsupported("'a', 'b'".into()));
    }

    #[test]
    fn formats_values_for_gsettings_set() {
        assert_eq!(format(&Value::Bool(true)).unwrap(), "true");
        assert_eq!(format(&Value::Bool(false)).unwrap(), "false");
        assert_eq!(format(&Value::Uint(225)).unwrap(), "225");
        assert_eq!(format(&Value::Int(-5)).unwrap(), "-5");
        assert_eq!(format(&Value::Float(1.5)).unwrap(), "1.5");
        assert_eq!(
            format(&Value::Str(Cow::Borrowed("prefer-dark"))).unwrap(),
            "'prefer-dark'"
        );
        assert_eq!(
            format(&Value::Str(Cow::Borrowed("a'b\\c"))).unwrap(),
            "'a\\'b\\\\c'"
        );
        assert!(format(&Value::Unsupported("[]".into())).is_err());
    }
}
