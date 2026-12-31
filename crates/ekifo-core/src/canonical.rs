//! RFC 8785 canonical JSON and the content digest taken over it.

use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};

/// Largest magnitude below which every integer has its own IEEE 754 double.
pub const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// Serializes a value as RFC 8785 canonical JSON.
pub fn to_canonical(value: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, value);
    out
}

/// `sha256:<hex>` over the canonical form of `{"structure":…,"content":…}`.
pub fn content_hash(structure: &Value, content: &Value) -> String {
    let payload = format!(
        "{{\"content\":{},\"structure\":{}}}",
        to_canonical(content),
        to_canonical(structure)
    );
    sha256(payload.as_bytes())
}

pub fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// Gives equal JSON numbers one representation, so `21.0` becomes `21`.
///
/// Fails on an integer that a double cannot hold, because RFC 8785 would silently change it.
pub fn normalize(value: Value) -> Result<Value, String> {
    Ok(match value {
        Value::Number(number) => Value::Number(normalize_number(&number)?),
        Value::Array(items) => {
            Value::Array(items.into_iter().map(normalize).collect::<Result<_, _>>()?)
        }
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, item)| Ok((key, normalize(item)?)))
                .collect::<Result<Map<_, _>, String>>()?,
        ),
        other => other,
    })
}

fn normalize_number(number: &Number) -> Result<Number, String> {
    if number.as_i64().is_some_and(is_safe_integer) {
        return Ok(number.clone());
    }
    let double = as_double(number);
    if double.fract() == 0.0 && double.abs() <= MAX_SAFE_INTEGER as f64 {
        return Ok(Number::from(double as i64));
    }
    if !number.is_f64() && !survives_as_double(number, double) {
        return Err(format!("{number} cannot be stored exactly"));
    }
    Number::from_f64(double).ok_or_else(|| format!("{number} is not finite"))
}

fn is_safe_integer(integer: i64) -> bool {
    integer.unsigned_abs() <= MAX_SAFE_INTEGER as u64
}

fn as_double(number: &Number) -> f64 {
    number
        .as_f64()
        .expect("JSON numbers convert to a double without arbitrary_precision")
}

// The canonical text of a large double is not always its exact value, so it has to be accepted too.
fn survives_as_double(number: &Number, double: f64) -> bool {
    let text = number.to_string();
    format!("{double:.0}") == text || ryu_js::Buffer::new().format_finite(double) == text
}

fn write_value(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => {
            out.push_str(ryu_js::Buffer::new().format_finite(as_double(number)));
        }
        Value::String(text) => write_string(out, text),
        Value::Array(items) => write_list(out, ['[', ']'], items, write_value),
        Value::Object(fields) => {
            let mut sorted: Vec<_> = fields.iter().collect();
            sorted.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
            write_list(out, ['{', '}'], sorted, |out, (key, item)| {
                write_string(out, key);
                out.push(':');
                write_value(out, item);
            });
        }
    }
}

fn write_list<T>(
    out: &mut String,
    [open, close]: [char; 2],
    items: impl IntoIterator<Item = T>,
    write: impl Fn(&mut String, T),
) {
    out.push(open);
    for (index, item) in items.into_iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write(out, item);
    }
    out.push(close);
}

// serde_json escapes strings exactly as RFC 8785 asks.
fn write_string(out: &mut String, text: &str) {
    out.push_str(&serde_json::to_string(text).expect("a string always serializes"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical(text: &str) -> String {
        to_canonical(&normalize(serde_json::from_str(text).unwrap()).unwrap())
    }

    #[test]
    fn numbers_follow_rfc_8785() {
        let cases = [
            ("0", "0"),
            ("-0.0", "0"),
            ("21.0", "21"),
            ("4.50", "4.5"),
            ("2e-3", "0.002"),
            ("0.000001", "0.000001"),
            ("1e-7", "1e-7"),
            ("0.000000000000000000000000001", "1e-27"),
            ("1e20", "100000000000000000000"),
            ("1E30", "1e+30"),
            ("333333333.33333329", "333333333.3333333"),
            ("5e-324", "5e-324"),
            ("9007199254740991", "9007199254740991"),
            ("1152921504606846976", "1152921504606847000"),
        ];
        for (input, expected) in cases {
            assert_eq!(canonical(input), expected, "{input}");
        }
    }

    #[test]
    fn canonical_text_is_a_fixed_point() {
        for text in ["1e19", "1152921504606846976", "[1.5,{\"a\":1e21}]", "-1e19"] {
            let once = canonical(text);
            assert_eq!(canonical(&once), once);
        }
    }

    #[test]
    fn lossy_integers_are_refused() {
        assert!(normalize(serde_json::from_str("9007199254740993").unwrap()).is_err());
    }

    #[test]
    fn strings_and_keys_follow_rfc_8785() {
        assert_eq!(
            canonical(r#"{"\u20ac":1,"\r":2,"\ufb33":3,"1":4,"\ud83d\ude00":5,"\u0080":6}"#),
            "{\"\\r\":2,\"1\":4,\"\u{80}\":6,\"\u{20ac}\":1,\"\u{1f600}\":5,\"\u{fb33}\":3}"
        );
        assert_eq!(canonical(r#""\u000f\n\u0008\/""#), r#""\u000f\n\b/""#);
    }
}
