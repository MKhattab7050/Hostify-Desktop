use serde_json::{Value, json};

/// Normalize legacy engine errors without confusing missing resources with
/// missing IPC capabilities. Never restart the connected engine automatically.
pub(crate) fn ai_error(message: &str) -> Value {
    let parsed = serde_json::from_str::<Value>(message).ok();
    let unsupported_ai = message.starts_with("Unknown method: ai_")
        || message == "Unknown AI method"
        || parsed.as_ref().is_some_and(|error| {
            error["code"] == "not_found" && error["message"] == "Unknown AI method"
        });
    if unsupported_ai {
        return json!({
            "code": "engine_outdated",
            "message": "The running Hostify engine does not support this AI feature. Closing the window or tray app does not stop the engine. Install the current Hostify build during a maintenance window; replacing the engine interrupts hosting. If the problem remains, check whether an older engine is running from another installation or build folder."
        });
    }
    parsed.unwrap_or_else(|| json!({"code":"internal", "message":message}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_without_any_ai_support_are_explained() {
        assert_eq!(
            ai_error("Unknown method: ai_status")["code"],
            "engine_outdated"
        );
    }

    #[test]
    fn engines_missing_a_newer_ai_method_are_explained() {
        for message in [
            "Unknown AI method",
            r#"{"code":"not_found","message":"Unknown AI method"}"#,
        ] {
            let error = ai_error(message);
            assert_eq!(error["code"], "engine_outdated");
            assert!(
                error["message"]
                    .as_str()
                    .unwrap()
                    .contains("replacing the engine interrupts hosting")
            );
        }
    }

    #[test]
    fn ordinary_missing_resources_keep_their_error() {
        let message = r#"{"code":"not_found","message":"Assistant not found"}"#;
        assert_eq!(
            ai_error(message),
            json!({"code":"not_found","message":"Assistant not found"})
        );
    }

    #[test]
    fn other_errors_are_preserved() {
        assert_eq!(ai_error("Unknown method: list_sites")["code"], "internal");
        assert_eq!(ai_error("pipe closed")["message"], "pipe closed");
        let message = r#"{"code":"runtime_offline","message":"Start Ollama"}"#;
        assert_eq!(ai_error(message)["code"], "runtime_offline");
    }
}
