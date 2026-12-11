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
    StrArray(Cow<'static, [Cow<'static, str>]>),
    /// A stored value of a type lnxmaster does not write (arrays, tuples, dicts).
    /// Carries the raw GVariant representation for display. Never satisfies a desired value.
    Unsupported(String),
}

impl Value {
    /// English name of the value's type, used when a change also changes the type.
    pub fn type_name(&self) -> &str {
        match self {
            Value::Bool(_) => "boolean",
            Value::Int(_) => "integer",
            Value::Uint(_) => "unsigned integer",
            Value::Float(_) => "float",
            Value::Str(_) => "string",
            Value::StrArray(_) => "string array",
            Value::Unsupported(_) => "unknown type",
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
            Value::Bool(true) => f.write_str("true"),
            Value::Bool(false) => f.write_str("false"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Uint(u) => write!(f, "{u}"),
            Value::Float(x) => write!(f, "{x:?}"),
            Value::Str(s) => write!(f, "\"{s}\""),
            Value::StrArray(items) => {
                f.write_str("[")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "\"{item}\"")?;
                }
                f.write_str("]")
            }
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
    fn display_is_english() {
        assert_eq!(Value::Bool(true).to_string(), "true");
        assert_eq!(Value::Bool(false).to_string(), "false");
        assert_eq!(Value::Uint(225).to_string(), "225");
        assert_eq!(Value::Float(1.5).to_string(), "1.5");
        assert_eq!(
            Value::Str(Cow::Borrowed("prefer-dark")).to_string(),
            "\"prefer-dark\""
        );
        let arr: &[Cow<'static, str>] = &[Cow::Borrowed("a"), Cow::Borrowed("b")];
        assert_eq!(
            Value::StrArray(Cow::Borrowed(arr)).to_string(),
            "[\"a\", \"b\"]"
        );
        assert_eq!(Value::StrArray(Cow::Borrowed(&[])).to_string(), "[]");
    }

    #[test]
    fn str_array_equality_and_satisfies() {
        const STATIC_ITEMS: &[Cow<'static, str>] = &[Cow::Borrowed("XF86AudioRaiseVolume")];
        let borrowed = Value::StrArray(Cow::Borrowed(STATIC_ITEMS));
        let owned = Value::StrArray(Cow::Owned(vec![Cow::Owned("XF86AudioRaiseVolume".into())]));
        assert_eq!(borrowed, owned);
        assert!(owned.satisfies(&borrowed));
        assert!(!Value::Str(Cow::Borrowed("XF86AudioRaiseVolume")).satisfies(&borrowed));
        assert!(!borrowed.same_type(&Value::Str(Cow::Borrowed("x"))));
    }
}
