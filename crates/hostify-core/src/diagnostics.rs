//! Deterministic, fail-closed publish diagnosis. Classification does not perform repairs.
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Class {
    TransientRetryable,
    AutoFixSafe,
    UserApprovalRequired,
    ConfigurationError,
    ApplicationError,
    SecurityBlocker,
    DataIntegrityBlocker,
    ExternalProviderError,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub class: Class,
    pub message: String,
    pub next_action: String,
    /// Only bounded, non-mutating attempts are eligible for automatic retry.
    pub safe_to_retry: bool,
}

/// Best-effort credential scrubbing for diagnostic and log text. This cannot
/// identify arbitrary secrets that do not have a recognizable context.
pub fn redact(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let delimiter =
        |b: u8| b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b',' | b';' | b'&');
    // URL authority: preserve username, hostname and port, but not userinfo password.
    for (pos, _) in text.match_indices("://") {
        let begin = pos + 3;
        let end = (begin..bytes.len())
            .find(|&i| delimiter(bytes[i]) || matches!(bytes[i], b'/' | b'?' | b'#'))
            .unwrap_or(bytes.len());
        if let Some(at) = (begin..end).rfind(|&i| bytes[i] == b'@') {
            if let Some(colon) = (begin..at).find(|&i| bytes[i] == b':') {
                if colon + 1 < at {
                    ranges.push((colon + 1, at));
                }
            }
        }
    }
    let is_word = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
    let mut i = 0;
    while i < bytes.len() {
        if !is_word(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_word(bytes[i]) {
            i += 1;
        }
        let key = text[start..i].to_ascii_lowercase();
        let mut p = i;
        if p < bytes.len() && matches!(bytes[p], b'"' | b'\'') {
            p += 1;
        }
        while p < bytes.len() && bytes[p].is_ascii_whitespace() {
            p += 1;
        }
        let authorization = matches!(key.as_str(), "authorization" | "proxy-authorization");
        let secret = [
            "token",
            "secret",
            "password",
            "passwd",
            "pass",
            "apikey",
            "accesskey",
            "privatekey",
            "pwd",
            "api_key",
            "api-key",
            "access_key",
            "access-key",
            "private_key",
            "private-key",
            "credential",
            "cookie",
            "session_id",
            "session-id",
            "signature",
        ]
        .iter()
        .any(|part| key.contains(part))
            || matches!(
                key.as_str(),
                "database_url" | "key" | "sig" | "code" | "auth"
            );
        if p < bytes.len() && matches!(bytes[p], b':' | b'=') && (authorization || secret) {
            p += 1;
            while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                p += 1;
            }
            let quote = if p < bytes.len() && matches!(bytes[p], b'"' | b'\'') {
                let q = Some(bytes[p]);
                p += 1;
                q
            } else {
                None
            };
            if authorization && quote.is_none() {
                let scheme_start = p;
                while p < bytes.len() && bytes[p].is_ascii_alphabetic() {
                    p += 1;
                }
                if p < bytes.len()
                    && bytes[p].is_ascii_whitespace()
                    && ["bearer", "basic", "token", "digest"]
                        .iter()
                        .any(|x| text[scheme_start..p].eq_ignore_ascii_case(x))
                {
                    while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                        p += 1;
                    }
                } else {
                    p = scheme_start;
                }
            }
            let mut value_end = p;
            while value_end < bytes.len() {
                let b = bytes[value_end];
                if let Some(q) = quote {
                    if b == b'\\' && value_end + 1 < bytes.len() {
                        value_end += 2;
                        continue;
                    }
                    if b == q || b == b'\n' || b == b'\r' {
                        break;
                    }
                } else if delimiter(b) || matches!(b, b'}' | b']') {
                    break;
                }
                value_end += 1;
            }
            if p < value_end {
                // Preserve the host and port of a credential-bearing DATABASE_URL;
                // the URL userinfo pass removes its password separately.
                let userinfo_url = key == "database_url"
                    && reqwest::Url::parse(&text[p..value_end])
                        .ok()
                        .is_some_and(|url| url.password().is_some());
                if !userinfo_url {
                    ranges.push((p, value_end));
                }
            }
        } else if key == "bearer" && i < bytes.len() && bytes[i].is_ascii_whitespace() {
            let mut p = i;
            while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                p += 1;
            }
            let end = (p..bytes.len())
                .find(|&j| delimiter(bytes[j]) || matches!(bytes[j], b'}' | b']'))
                .unwrap_or(bytes.len());
            if p < end {
                ranges.push((p, end));
            }
        }
    }
    ranges.sort_unstable();
    let mut result = String::new();
    let mut end = 0;
    for (start, stop) in ranges {
        if start < end {
            end = end.max(stop);
            continue;
        }
        result.push_str(&text[end..start]);
        result.push_str("[redacted]");
        end = stop;
    }
    result.push_str(&text[end..]);
    result
}

pub fn classify(error: &str) -> Diagnostic {
    let e = error.to_ascii_lowercase();
    let (class, next, retry) = if e.contains("another website")
        || e.contains("schema")
        || e.contains("rollback incomplete")
        || e.contains("ownership")
    {
        (
            Class::DataIntegrityBlocker,
            "Preserve the current database and deployment. Resolve the ownership or data issue explicitly.",
            false,
        )
    } else if e.contains("421")
        || e.contains("foreign host")
        || e.contains("host not allowed")
        || e.contains("exposed")
        || e.contains("local system")
        || e.contains("localsystem")
    {
        (
            Class::SecurityBlocker,
            "Inspect the host routing and process permissions; never disable security checks.",
            false,
        )
    } else if e.contains("trust")
        || e.contains("acknowledge")
        || e.contains("node.js 26")
        || e.contains("runtime") && (e.contains("missing") || e.contains("choose"))
    {
        (
            Class::UserApprovalRequired,
            "Review the compatibility and trust requirements, then explicitly approve changes.",
            false,
        )
    } else if e.contains("cloudflare")
        || e.contains("dns") && (e.contains("permission") || e.contains("api"))
    {
        (
            Class::ExternalProviderError,
            "Check provider credentials and connectivity. Do not repeat DNS writes blindly.",
            false,
        )
    } else if e.contains("dns") && (e.contains("propagation") || e.contains("not visible"))
        || e.contains("tls pending")
    {
        (
            Class::TransientRetryable,
            "Wait for propagation and recheck without changing DNS resources.",
            true,
        )
    } else if e.contains("port unavailable")
        || e.contains("port in use")
        || e.contains("no available local port")
    {
        (
            Class::AutoFixSafe,
            "Allocate a different unused loopback port before binding; never terminate unrelated listeners.",
            false,
        )
    } else if e.contains("timeout")
        || e.contains("timed out")
        || e.contains("temporarily unavailable")
        || e.contains("connection reset")
    {
        (
            Class::TransientRetryable,
            "Retry the read-only check with bounded exponential backoff. Never repeat provisioning writes.",
            true,
        )
    } else if e.contains("exit code")
        || e.contains("exited with")
        || e.contains("500")
        || e.contains("module not found")
    {
        (
            Class::ApplicationError,
            "Inspect application logs and dependencies; rebuild only with the owner's approval.",
            false,
        )
    } else {
        (
            Class::ConfigurationError,
            "Review the failed step and its logs before retrying.",
            false,
        )
    };
    Diagnostic {
        class,
        message: redact(error).chars().take(1024).collect(),
        next_action: next.to_string(),
        safe_to_retry: retry,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scrubs_short_auth_url_and_named_secrets_but_preserves_identifiers() {
        let input = r#"Authorization: Bearer abc
Proxy-Authorization: Basic eA==
mysql://user:dbpass@host.test:3306/db redis://:cachepass@cache:6379
postgres://u:pgpass@db:5432/x https://u:webpass@example.test:443/
DATABASE_URL=mysql://u:wholevalue@db/db password=secret123 {"api_key": "json secret", "credential":"a\"b"} token=tiny key=keyvalue
id=550e8400-e29b-41d4-a716-446655440000 host=example.test:9000"#;
        let output = redact(input);
        for hidden in [
            "abc",
            "eA==",
            "dbpass",
            "cachepass",
            "pgpass",
            "webpass",
            "wholevalue",
            "secret123",
            "json secret",
            "a\\\"b",
            "tiny",
            "keyvalue",
        ] {
            assert!(!output.contains(hidden), "leaked {hidden}: {output}");
        }
        for visible in [
            "Bearer",
            "Basic",
            "mysql://user:[redacted]@host.test:3306",
            "DATABASE_URL=mysql://u:[redacted]@db/db",
            "example.test:9000",
            "550e8400-e29b-41d4-a716-446655440000",
        ] {
            assert!(output.contains(visible), "missing {visible}: {output}");
        }
        assert!(
            !classify("Authorization: Bearer abc")
                .message
                .contains("abc")
        );
    }
    #[test]
    fn unsafe_errors_never_auto_retry() {
        for message in [
            "HTTP 421 Host not allowed",
            "Database belongs to another website",
            "Node.js 26 dependency incompatible",
            "Application exited with code 1",
            "Cloudflare API permission denied",
            "rollback incomplete",
        ] {
            assert!(!classify(message).safe_to_retry, "{message}");
        }
    }
    #[test]
    fn only_bounded_read_only_rechecks() {
        let d = classify("DNS propagation not visible");
        assert_eq!(d.class, Class::TransientRetryable);
        assert!(d.safe_to_retry);
        assert_eq!(
            classify("No available local port").class,
            Class::AutoFixSafe
        );
    }
}
