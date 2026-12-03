//! Typed preference values.

use std::borrow::Cow;
use std::fmt;

/// A preference value. `PartialEq` is strict and type-aware.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Str(Cow<'static, str>),
    /// A stored value of a type lnxmaster does not write (arrays, tuples, dicts).
    /// Carries the raw GVariant representation for display. Never satisfies a desired value.
    Unsupported(String),
}

impl Value {
    /// Finnish name of the value's type, used when a change also changes the type.
    pub fn type_name_fi(&self) -> &str {
        match self {
            Value::Bool(_) => "totuusarvo",
            Value::Int(_) => "kokonaisluku",
            Value::Uint(_) => "etumerkitön kokonaisluku",
            Value::Float(_) => "liukuluku",
            Value::Str(_) => "merkkijono",
            Value::Unsupported(_) => "tuntematon tyyppi",
        }
    }

    /// True when this stored value already matches `desired`.
    /// GSettings schemas enforce exact key types, so matching is strict.
    pub fn satisfies(&self, desired: &Value) -> bool {
        !matches!(self, Value::Unsupported(_)) && self == desired
    }

    pub fn same_type(&self, other: &Value) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Bool(true) => f.write_str("tosi"),
            Value::Bool(false) => f.write_str("epätosi"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Uint(u) => write!(f, "{u}"),
            Value::Float(x) => write!(f, "{x:?}"),
            Value::Str(s) => write!(f, "\"{s}\""),
            Value::Unsupported(raw) => write!(f, "<{raw}>"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equality_is_type_aware() {
        assert_ne!(Value::Int(1), Value::Bool(true));
        assert_ne!(Value::Int(225), Value::Uint(225));
        assert_ne!(Value::Uint(225), Value::Float(225.0));
        assert_eq!(Value::Uint(225), Value::Uint(225));
    }

    #[test]
    fn satisfies_is_strict() {
        assert!(Value::Uint(225).satisfies(&Value::Uint(225)));
        assert!(!Value::Int(225).satisfies(&Value::Uint(225)));
        assert!(!Value::Int(0).satisfies(&Value::Bool(false)));
        assert!(!Value::Unsupported("[]".into()).satisfies(&Value::Unsupported("[]".into())));
    }

    #[test]
    fn display_is_finnish() {
        assert_eq!(Value::Bool(true).to_string(), "tosi");
        assert_eq!(Value::Bool(false).to_string(), "epätosi");
        assert_eq!(Value::Uint(225).to_string(), "225");
        assert_eq!(Value::Float(1.5).to_string(), "1.5");
        assert_eq!(
            Value::Str(Cow::Borrowed("prefer-dark")).to_string(),
            "\"prefer-dark\""
        );
    }
}
