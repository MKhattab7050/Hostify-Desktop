use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;
fn patterns() -> &'static Vec<Regex> {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            r#"(?i)\bBearer\s+[^\s,;"']+"#,
            r"\b(?:hfy_|sk-)[A-Za-z0-9_-]+",
            r#"(?i)\b(?:postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|redis)://[^\s"']+"#,
            r"(?i)(authorization\s*[:=]\s*)[^\r\n,]+",
            r#"(?i)(password\s*[:=]\s*)[^\s,;]+"#,
        ]
        .iter()
        .map(|p| Regex::new(p).expect("redaction pattern"))
        .collect()
    })
}
pub fn redact_text(input: &str) -> String {
    patterns().iter().fold(input.to_owned(), |s, p| {
        p.replace_all(&s, "[REDACTED]").into_owned()
    })
}
pub fn redact_json(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                let key = key.to_ascii_lowercase();
                if key.contains("password")
                    || key == "authorization"
                    || key == "api_key"
                    || key == "apikey"
                {
                    *value = Value::String("[REDACTED]".into());
                } else {
                    redact_json(value);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_json(item);
            }
        }
        Value::String(s) => *s = redact_text(s),
        _ => {}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redacts_common_credentials() {
        for value in [
            "Authorization: Basic abc",
            "Bearer x",
            "Bearer abcdefghijklmnopqrstuvwxyz",
            "hfy_short",
            "sk-long_secret",
            "mysql://u:p@localhost/db",
            "postgres://u:p@localhost/db",
            "password=secret",
        ] {
            assert!(!redact_text(value).contains(value), "{value}");
        }
    }
    #[test]
    fn secrets_are_redacted_recursively() {
        let mut v = serde_json::json!({"Authorization":"Bearer a","nested":[{"password":"secret","message":"Bearer x hfy_123 sk-abc postgresql://u:p@host/db"}]});
        redact_json(&mut v);
        let out = v.to_string();
        for s in [
            "Bearer a",
            "secret",
            "Bearer x",
            "hfy_123",
            "sk-abc",
            "postgresql://",
        ] {
            assert!(!out.contains(s), "{s}");
        }
        assert!(!redact_text("Authorization: Basic abc").contains("abc"));
    }
}
