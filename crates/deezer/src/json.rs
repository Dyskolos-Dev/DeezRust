//! Lenient accessors over `serde_json::Value`.
//!
//! The private gateway is inconsistent: the same field is a string in one method and a number in
//! another (`"SNG_ID": "3135556"` vs `3135556`, `"EXPLICIT_LYRICS": "0"` vs `false`), and empty
//! values come as `""`, `"0"`, `null` or are missing. These helpers read any of those forms.

use serde_json::Value;

static EMPTY: Vec<Value> = Vec::new();

pub(crate) trait JsonExt {
    /// The value at `key`, if this is an object that has it and it is not `null`.
    fn field(&self, key: &str) -> Option<&Value>;

    /// Follow a path of object keys.
    fn at(&self, path: &[&str]) -> Option<&Value>;

    /// A non-negative integer, from a number or a numeric string.
    fn u64_of(&self, key: &str) -> Option<u64> {
        self.field(key).and_then(as_u64)
    }

    fn u32_of(&self, key: &str) -> Option<u32> {
        self.u64_of(key).and_then(|n| u32::try_from(n).ok())
    }

    fn i64_of(&self, key: &str) -> Option<i64> {
        self.field(key).and_then(as_i64)
    }

    fn f32_of(&self, key: &str) -> Option<f32> {
        self.field(key).and_then(as_f64).map(|f| f as f32)
    }

    /// A non-empty string (numbers are formatted).
    fn str_of(&self, key: &str) -> Option<String> {
        self.field(key).and_then(as_string)
    }

    /// A boolean from `true`/`false`, `0`/`1` or their string forms.
    fn bool_of(&self, key: &str) -> Option<bool> {
        self.field(key).and_then(as_bool)
    }

    /// The array at `key`, or an empty slice.
    fn arr_of(&self, key: &str) -> &[Value] {
        match self.field(key) {
            Some(Value::Array(a)) => a,
            _ => &EMPTY,
        }
    }
}

impl JsonExt for Value {
    fn field(&self, key: &str) -> Option<&Value> {
        match self.get(key) {
            Some(Value::Null) | None => None,
            Some(v) => Some(v),
        }
    }

    fn at(&self, path: &[&str]) -> Option<&Value> {
        let mut cur = self;
        for key in path {
            cur = cur.field(key)?;
        }
        Some(cur)
    }
}

pub(crate) fn as_u64(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_i64().map(|i| i != 0),
        Value::String(s) => match s.trim() {
            "1" | "true" | "TRUE" | "True" => Some(true),
            "0" | "false" | "FALSE" | "False" | "" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_numbers_from_strings_and_numbers() {
        let v = json!({"a": "42", "b": 42, "c": "", "d": null, "e": -1, "f": 3.0});
        assert_eq!(v.u64_of("a"), Some(42));
        assert_eq!(v.u64_of("b"), Some(42));
        assert_eq!(v.u64_of("c"), None);
        assert_eq!(v.u64_of("d"), None);
        assert_eq!(v.u64_of("e"), None);
        assert_eq!(v.i64_of("e"), Some(-1));
        assert_eq!(v.u64_of("f"), Some(3));
        assert_eq!(v.u64_of("missing"), None);
    }

    #[test]
    fn reads_bools_and_strings() {
        let v = json!({"t": "1", "f": 0, "b": true, "s": "  ", "n": 7});
        assert_eq!(v.bool_of("t"), Some(true));
        assert_eq!(v.bool_of("f"), Some(false));
        assert_eq!(v.bool_of("b"), Some(true));
        assert_eq!(v.str_of("s"), None);
        assert_eq!(v.str_of("n").as_deref(), Some("7"));
        assert!(v.arr_of("t").is_empty());
    }

    #[test]
    fn follows_paths() {
        let v = json!({"a": {"b": {"c": 1}}});
        assert_eq!(v.at(&["a", "b", "c"]).and_then(as_u64), Some(1));
        assert!(v.at(&["a", "x"]).is_none());
    }
}
