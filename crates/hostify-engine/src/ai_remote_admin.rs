//! Desktop-only remote administration. Never routed through either HTTP listener.
use crate::{
    ai::{db_error, error},
    state::Engine,
};
use anyhow::Result;
use chrono::Utc;
use serde_json::{Value, json};
use std::sync::Arc;

pub async fn status(engine: &Arc<Engine>) -> Result<Value> {
    let ai = engine.ai();
    let mut out = ai.work(|db| {
        let config = db.remote_config().map_err(db_error)?;
        let activation = db.remote_activation().map_err(db_error)?;
        let enabled = db.settings().map_err(db_error)?.enabled;
        let owner = db.remote_owner_exists().map_err(db_error)?;
        let state = if !enabled { "disabled" } else {
            activation.as_ref().map_or("local_only", |a| a.state.as_str())
        };
        let exposed = enabled && matches!(state, "active" | "unverified");
        let hostname = activation.as_ref().map(|a| a.hostname.clone()).or(config.hostname.clone());
        let public = if exposed { hostname.as_ref().map(|h| format!("https://{h}")) } else { None };
        let verification = activation.as_ref().and_then(|a| a.verification_json.as_deref()).and_then(|v| serde_json::from_str::<Value>(v).ok());
        let resources = activation.as_ref().map(|a| json!({"tunnelId":a.tunnel_id,"tunnelCreated":a.tunnel_created,"dnsId":a.dns_id,"dnsCreated":a.dns_created}));
        Ok(json!({"state":state,"ownerSet":owner,"hostname":hostname,"publicUrl":public,
            "apiBaseUrl":public.as_ref().map(|p|format!("{p}/v1")),"port":config.port,
            "webAssistantIds":config.web_assistant_ids,"plainChat":config.plain_chat,
            "webAssetsPresent":crate::remote_gateway::web_assets_present(),
            "activeSessions":db.remote_sessions(Utc::now()).map_err(db_error)?.len(),
            "loginLocked":db.remote_login_check(Utc::now()).map_err(db_error)?.is_some(),
            "verification":verification,"ownedResources":resources,"error":null}))
    }).await?;
    let listener = ai.remote.state();
    out["listenerRunning"] = json!(listener.running);
    out["activeRequests"] = json!(ai.remote.turns.active() + listener.active_requests);
    out["connectorConnected"] = Value::Null;
    if let Some((code, message)) = listener.error {
        out["error"] = json!({"code":code,"message":message});
        if out["state"] != "disabled" {
            out["state"] = json!("error");
        }
    }
    if matches!(out["state"].as_str(), Some("active" | "unverified")) {
        let activation = ai
            .work(|db| Ok(json!(db.remote_activation().map_err(db_error)?)))
            .await?;
        if let Some(id) = activation["tunnel_id"].as_str() {
            use crate::remote_tunnel::RemoteHost;
            out["connectorConnected"] = json!(engine.connector_connections(id).await > 0);
        }
        if !listener.running && out["state"] == "active" {
            out["state"] = json!("unverified");
        }
    }
    Ok(out)
}

pub async fn dispatch(engine: &Arc<Engine>, method: &str, p: Value) -> Result<Value> {
    let ai = engine.ai();
    // Lifecycle and configuration operations cannot race one another.
    let _guard = engine.operations.lock().await;
    let enabled = ai
        .work(|db| Ok(json!(db.settings().map_err(db_error)?.enabled)))
        .await?
        == true;
    if !enabled
        && !matches!(
            method,
            "ai_remote_status"
                | "ai_remote_disable"
                | "ai_remote_sessions"
                | "ai_remote_audit"
                | "ai_remote_session_revoke"
                | "ai_remote_sessions_revoke_all"
        )
    {
        return Err(error("disabled", "AI Studio is disabled."));
    }
    match method {
        "ai_remote_status" => status(engine).await,
        "ai_remote_owner_set" => {
            let password = p["password"]
                .as_str()
                .ok_or_else(|| error("invalid_input", "A password is required."))?
                .to_owned();
            if !(12..=1024).contains(&password.len()) {
                return Err(error(
                    "invalid_input",
                    "Use a password between 12 and 1024 UTF-8 bytes.",
                ));
            }
            let hash =
                tokio::task::spawn_blocking(move || hostify_ai::remote::hash_password(&password))
                    .await
                    .map_err(|_| error("internal", "Password setup failed."))?
                    .map_err(db_error)?;
            ai.work(move |db| {
                db.remote_owner_store(&hash, Utc::now()).map_err(db_error)?;
                Ok(json!({"ok":true}))
            })
            .await?;
            ai.remote.cancel_all();
            Ok(json!({"ok":true}))
        }
        "ai_remote_configure" => {
            ai.work(move |db| {
                if db.remote_activation().map_err(db_error)?.is_some_and(|a| {
                    a.tunnel_id.is_some()
                        || matches!(a.state.as_str(), "activating" | "active" | "unverified")
                }) {
                    return Err(error(
                        "invalid_input",
                        "Disable and clean up remote access before changing its configuration.",
                    ));
                }
                let mut config = db.remote_config().map_err(db_error)?;
                if let Some(port) = p.get("port") {
                    let n = port
                        .as_u64()
                        .filter(|n| (1024..=65535).contains(n))
                        .ok_or_else(|| {
                            error("invalid_input", "Choose a port from 1024 to 65535.")
                        })?;
                    if db.gateway_config().map_err(db_error)?.port == n as u16 {
                        return Err(error(
                            "invalid_input",
                            "Remote and local gateway ports must differ.",
                        ));
                    }
                    config.port = n as u16;
                }
                if let Some(value) = p.get("plainChat") {
                    config.plain_chat = value
                        .as_bool()
                        .ok_or_else(|| error("invalid_input", "plainChat must be a boolean."))?;
                }
                if let Some(value) = p.get("webAssistantIds") {
                    let ids: Vec<String> = serde_json::from_value(value.clone())
                        .map_err(|_| error("invalid_input", "Choose published assistants."))?;
                    if ids.len() > 100 {
                        return Err(error("invalid_input", "Too many assistants."));
                    }
                    for id in &ids {
                        if db
                            .assistant("owner", id)
                            .map_err(db_error)?
                            .is_none_or(|a| a["publishedVersion"].is_null())
                        {
                            return Err(error(
                                "invalid_input",
                                "Select only published assistants.",
                            ));
                        }
                    }
                    config.web_assistant_ids = ids;
                    config.web_assistant_ids.sort();
                    config.web_assistant_ids.dedup();
                }
                db.remote_config_set(&config).map_err(db_error)?;
                // Configuration changes invalidate any prepared plan.
                db.remote_activation_clear().map_err(db_error)?;
                Ok(Value::Null)
            })
            .await?;
            status(engine).await
        }
        "ai_remote_sessions" => {
            ai.work(|db| Ok(json!(db.remote_sessions(Utc::now()).map_err(db_error)?)))
                .await
        }
        "ai_remote_session_revoke" => {
            let id = p["id"]
                .as_str()
                .filter(|s| s.len() <= 100)
                .ok_or_else(|| error("invalid_input", "A session ID is required."))?
                .to_owned();
            let lookup = id.clone();
            ai.work(move |db| {
                db.remote_session_revoke(&lookup, Utc::now())
                    .map_err(db_error)?;
                Ok(Value::Null)
            })
            .await?;
            ai.remote.cancel_session(&id);
            Ok(json!({"ok":true}))
        }
        "ai_remote_sessions_revoke_all" => {
            ai.work(|db| {
                db.remote_sessions_revoke_all(Utc::now())
                    .map_err(db_error)?;
                Ok(Value::Null)
            })
            .await?;
            ai.remote.cancel_all();
            Ok(json!({"ok":true}))
        }
        "ai_remote_login_unlock" => {
            ai.work(|db| {
                db.remote_login_unlock().map_err(db_error)?;
                Ok(json!({"ok":true}))
            })
            .await
        }
        "ai_remote_audit" => {
            let limit = p
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(100)
                .min(1000) as u32;
            ai.work(move |db| Ok(json!(db.remote_audit(limit).map_err(db_error)?)))
                .await
        }
        "ai_remote_plan" => {
            crate::remote_tunnel::plan(ai, engine.as_ref(), string(&p, "hostname")?).await
        }
        "ai_remote_activate" => {
            crate::remote_tunnel::activate(
                ai,
                engine.as_ref(),
                string(&p, "planId")?,
                string(&p, "planHash")?,
                string(&p, "confirmHostname")?,
            )
            .await?;
            status(engine).await
        }
        "ai_remote_verify" => {
            crate::remote_tunnel::verify(ai, engine.as_ref()).await?;
            status(engine).await
        }
        "ai_remote_disable" => {
            let cleanup = p.get("cleanup").and_then(Value::as_bool).unwrap_or(false);
            crate::remote_tunnel::disable(ai, engine.as_ref(), cleanup).await?;
            status(engine).await
        }
        _ => Err(error("not_found", "Unknown AI method")),
    }
}
fn string<'a>(p: &'a Value, key: &str) -> Result<&'a str> {
    p[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 1024)
        .ok_or_else(|| error("invalid_input", format!("{key} is required.")))
}

/// Restore only previously approved resources, never create DNS/tunnel resources at startup.
pub async fn recover(engine: Arc<Engine>) {
    let _guard = engine.operations.lock().await;
    if let Err(_e) = crate::remote_tunnel::recover(engine.ai(), engine.as_ref()).await {
        let _ = engine.store.activity(
            "warn",
            None,
            "AI remote access recovery needs attention. Review Remote access settings.",
        );
    }
}

pub async fn stop_connector(engine: &Arc<Engine>) -> Result<()> {
    use crate::remote_tunnel::RemoteHost;
    let saved = engine
        .ai()
        .work(|db| Ok(json!(db.remote_activation().map_err(db_error)?)))
        .await?;
    if let Some(id) = saved["tunnel_id"].as_str() {
        engine.stop_connector(id).await?;
    }
    Ok(())
}
