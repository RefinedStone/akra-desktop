//! Watch evidence must not depend on which duplicate object member a consumer keeps.
//! Let serde_json validate JSON syntax/depth; keep its values but reject decoded
//! duplicate keys in every object, including objects nested in arrays.
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::fmt;

#[cfg(test)]
mod legacy_tests;

pub(super) fn parse(text: &str) -> Option<Value> {
    serde_json::from_str::<UniqueValue>(text).ok().map(|v| v.0)
}

/// A scalar we can compare without a consumer's floating-point rounding policy.
/// Other finite JSON numbers may remain in the document, but are not repair targets.
pub(super) fn supported_scalar(value: &Value) -> bool {
    const MAX_EXACT_INTEGER: u64 = (1_u64 << 53) - 1;
    match value {
        Value::Bool(_) => true,
        Value::Number(n) => {
            n.as_u64().is_some_and(|n| n <= MAX_EXACT_INTEGER)
                || n.as_i64()
                    .is_some_and(|n| n.unsigned_abs() <= MAX_EXACT_INTEGER)
        }
        Value::String(s) => {
            s.len() <= 60
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        }
        _ => false,
    }
}

struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueVisitor)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = UniqueValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON with unique object keys")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(UniqueValue(Value::Bool(value)))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(UniqueValue(Value::Number(Number::from(value))))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(UniqueValue(Value::Number(Number::from(value))))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
        Number::from_f64(value)
            .map(|n| UniqueValue(Value::Number(n)))
            .ok_or_else(|| E::custom("unsupported number"))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(UniqueValue(Value::String(value.to_owned())))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
        Ok(UniqueValue(Value::String(value)))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(UniqueValue(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::new();
        while let Some(value) = seq.next_element::<UniqueValue>()? {
            items.push(value.0);
        }
        Ok(UniqueValue(Value::Array(items)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut values = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if values.contains_key(&key) {
                return Err(de::Error::custom("duplicate JSON key"));
            }
            values.insert(key, map.next_value::<UniqueValue>()?.0);
        }
        Ok(UniqueValue(Value::Object(values)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decoded_duplicate_keys_are_rejected_at_every_depth() {
        for text in [
            r#"{"x":1,"x":1}"#,
            r#"{"x":1,"\u0078":1}"#,
            r#"{"a":{"b":{"x":1,"x":2}}}"#,
            r#"[{"a":[{"x":1,"\u0078":2}]}]"#,
            r#"{"key\\name":1,"key\u005cname":2}"#,
            r#"{"\ud83d\ude00":1,"😀":2}"#,
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn syntax_trailing_data_and_depth_remain_serde_checked() {
        for text in [
            "",
            "{} {}",
            "{\"x\":}",
            "{\"x\":true,}",
            "[NaN]",
            "[1e400]",
            r#"{"x":"\ud800"}"#,
            r#"{"x":01}"#,
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
        assert!(parse(&format!("{}0{}", "[".repeat(150), "]".repeat(150))).is_none());
    }

    #[test]
    fn unrelated_finite_numbers_and_repeated_keys_in_different_objects_are_allowed() {
        let text = r#"{"a":{"x":1},"b":[{"x":2}],"ratio":1.25,"exp":1e2,"nil":null}"#;
        assert_eq!(parse(text), serde_json::from_str::<Value>(text).ok());
        for (value, allowed) in [
            (json!(true), true),
            (json!("dark"), true),
            (json!(-9007199254740991_i64), true),
            (json!(9007199254740991_u64), true),
            (json!(9007199254740992_u64), false),
            (json!(-9007199254740992_i64), false),
            (json!(1.0), false),
            (json!(1.25), false),
            (json!(null), false),
            (json!({}), false),
        ] {
            assert_eq!(supported_scalar(&value), allowed, "{value}");
        }
    }
}
