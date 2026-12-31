//! Recognizes text that looks like a credential (ADR-007). A safety net, not a guarantee.

use std::sync::LazyLock;

use regex::{Regex, RegexSet};
use serde_json::Value;

const TOKENS: [&str; 12] = [
    r"-----BEGIN [A-Z ]*PRIVATE KEY",
    r"gh[pousr]_[A-Za-z0-9]{20,}",
    r"github_pat_[A-Za-z0-9_]{20,}",
    r"glpat-[A-Za-z0-9_-]{20,}",
    r"(^|[^A-Za-z0-9])sk-[A-Za-z0-9_-]{20,}",
    r"[rs]k_(live|test)_[A-Za-z0-9]{16,}",
    r"(AKIA|ASIA)[0-9A-Z]{16}",
    r"AIza[0-9A-Za-z_-]{30,}",
    r"xox[abeprs]-[0-9A-Za-z-]{10,}",
    r"eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}",
    r"(?i)\bbearer\s+[A-Za-z0-9._~+/-]{20,}",
    r"(^|[^0-9])[0-9]{8,10}:[A-Za-z0-9_-]{35}",
];
const URL_PASSWORD: &str = r#"[A-Za-z][A-Za-z0-9+.-]*://[^\s/:@"]*:[^\s/@"]+@"#;
const ASSIGNMENT: &str = r#"(?i)(password|passwd|passphrase|secret|api_?key|access_?key|private_?key|auth_?token|access_?token|refresh_?token)\s*=\s*["']?[^\s"']{8,}"#;
const SECRET_NAME: &str = r"(?i)(password|passwd|passphrase|secret|api[_-]?key|access[_-]?key|private[_-]?key|auth[_-]?token|access[_-]?token|refresh[_-]?token)$";

static SECRET_TEXT: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new(TOKENS.iter().chain([&URL_PASSWORD, &ASSIGNMENT])).expect("patterns compile")
});
static SECRET_FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(SECRET_NAME).expect("pattern compiles"));

/// Whether free text holds something shaped like a credential.
pub fn looks_secret(text: &str) -> bool {
    SECRET_TEXT.is_match(text)
}

/// Whether decoded JSON holds a credential in a key, a string or a field named like one.
///
/// Escapes such as `\u0067` hide a token from a scan of the raw bytes, so both scans are needed.
pub fn holds_secret(value: &Value) -> bool {
    match value {
        Value::String(text) => looks_secret(text),
        Value::Array(items) => items.iter().any(holds_secret),
        Value::Object(fields) => {
            names_secret_claim(value)
                || fields.iter().any(|(name, item)| {
                    looks_secret(name) || is_secret_field(name, item) || holds_secret(item)
                })
        }
        _ => false,
    }
}

/// An ingest payload keeps a property's name and its value apart.
fn names_secret_claim(payload: &Value) -> bool {
    let property = payload.pointer("/structure/property");
    let value = payload.pointer("/content/value");
    match (property.and_then(Value::as_str), value) {
        (Some(name), Some(value)) => is_secret_field(name, value),
        _ => false,
    }
}

fn is_secret_field(name: &str, value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.is_empty()) && SECRET_FIELD.is_match(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Assembled at run time, so that no file in the repository looks like it holds a credential.
    fn samples() -> Vec<String> {
        let filler = "A1".repeat(20);
        vec![
            format!("-----BEGIN {} KEY-----", "RSA PRIVATE"),
            format!("ghp{}{filler}", "_"),
            format!("github{}{filler}", "_pat_"),
            format!("key sk{}{filler}", "-"),
            format!("AK{}{}", "IA", "A1".repeat(8)),
            format!("AI{}{filler}", "za"),
            format!("xox{}{filler}", "b-"),
            format!("eyJ{filler}.{}{filler}", "eyJ"),
            format!("Authorization: Bearer {filler}"),
            format!("postgres://app:{}@db.example/x", "hunter2"),
            format!("DB_PASSWORD={}", "correct-horse"),
        ]
    }

    #[test]
    fn credentials_are_found_in_text_keys_and_values() {
        for secret in samples() {
            assert!(looks_secret(&secret), "{secret}");
            assert!(holds_secret(&json!({ "a": [{ "b": secret }] })));
            assert!(holds_secret(&json!({ secret: 1 })));
        }
        assert!(holds_secret(&json!({ "api_key": "x1" })));
        let claim =
            json!({ "structure": { "property": "node.password" }, "content": { "value": "x1" } });
        assert!(holds_secret(&claim));
    }

    #[test]
    fn ordinary_records_pass() {
        for text in [
            "Rotate the password: ask operator A",
            "risk-assessment-for-the-second-greenhouse",
            "https://host.example:8080/a@b",
            r#"{"url":"https://host.example:8080","by":"actor-a@example.com"}"#,
            "sha256:188259b9e35eb7836b0d19ef10c9dfab9bc1c5fc9f9fcc43910751aa713b1859",
            "01ba60d3-3800-7cb5-891f-1dd0404877d1",
        ] {
            assert!(!looks_secret(text), "{text}");
        }
        assert!(!holds_secret(&json!({ "password": "", "secret_count": 3 })));
        let lab = include_str!("../../../fixtures/mini-lab/events.ndjson");
        assert!(!looks_secret(lab));
    }
}
