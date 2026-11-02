//! Explicitly approved remote-access lifecycle. Callers serialize mutations.
//! Planning performs GETs only; no function here is invoked automatically by a
//! browser route. Verification is from this PC, never an independent probe.
use crate::{
    ai::{AiService, error},
    remote_gateway::{RemoteOptions, web_assets_present},
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, Utc};
use hostify_ai::remote::{RemoteActivation, RemoteConfig};
use hostify_core::cloudflare::CloudflareClient;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};

#[async_trait]
pub trait RemoteHost: Send + Sync {
    fn cloudflare(&self) -> Result<CloudflareClient>;
    fn site_hostnames(&self) -> Result<Vec<String>>;
    fn connector_ready(&self) -> bool;
    fn secret_get(&self, key: &str) -> Result<Option<String>>;
    fn secret_put(&self, key: &str, value: &str) -> Result<()>;
    fn secret_delete(&self, key: &str) -> Result<()>;
    async fn start_connector(&self, id: &str, token: &str) -> Result<()>;
    async fn stop_connector(&self, id: &str) -> Result<()>;
    async fn connector_connections(&self, id: &str) -> u64;
}

pub fn validate_hostname(hostname: &str) -> Result<String> {
    let h = hostname.trim().to_ascii_lowercase();
    if h != hostname
        || h.len() > 253
        || !h.is_ascii()
        || h.split('.').count() < 3
        || h.ends_with(".cfargotunnel.com")
        || h.ends_with(".localhost")
        || h.parse::<std::net::IpAddr>().is_ok()
        || h.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(error(
            "invalid_input",
            "Use a lowercase ASCII subdomain such as ai.example.com.",
        ));
    }
    Ok(h)
}

async fn config(svc: &AiService) -> Result<RemoteConfig> {
    Ok(serde_json::from_value(
        svc.work(|db| Ok(json!(db.remote_config()?))).await?,
    )?)
}
async fn activation(svc: &AiService) -> Result<Option<RemoteActivation>> {
    Ok(serde_json::from_value(
        svc.work(|db| Ok(json!(db.remote_activation()?))).await?,
    )?)
}
async fn save(svc: &AiService, journal: &mut RemoteActivation) -> Result<()> {
    journal.updated_at = Utc::now().to_rfc3339();
    let value = journal.clone();
    svc.work(move |db| {
        db.remote_activation_save(&value)?;
        Ok(Value::Null)
    })
    .await?;
    Ok(())
}
fn hash(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
fn tunnel_name(svc: &AiService) -> String {
    let digest = format!(
        "{:x}",
        Sha256::digest(svc.root.to_string_lossy().as_bytes())
    );
    format!("hostify-remote-ai-{}", &digest[..8])
}
fn cf_failure() -> anyhow::Error {
    error(
        "cloudflare_error",
        "Cloudflare inspection failed. Check the connected account and token permissions.",
    )
}
fn blocker(code: &str, message: &str) -> Value {
    json!({"code":code,"message":message})
}

/// A stable snapshot excludes random plan IDs and timestamps so activation can
/// compare fresh GET results to the exact configuration the owner reviewed.
async fn snapshot(svc: &AiService, host: &dyn RemoteHost, hostname: &str) -> Result<Value> {
    let c = config(svc).await?;
    let old = activation(svc).await?;
    if old
        .as_ref()
        .is_some_and(|a| a.hostname != hostname && (a.tunnel_id.is_some() || a.dns_id.is_some()))
    {
        return Err(error(
            "remote_busy",
            "Disable and clean up the existing remote hostname before choosing another.",
        ));
    }
    let cf = host.cloudflare().map_err(|_| cf_failure())?;
    cf.verify_token().await.map_err(|_| cf_failure())?;
    let zone = cf.find_zone(hostname).await.map_err(|_| cf_failure())?;
    if zone.name == hostname {
        return Err(error(
            "invalid_input",
            "Use a subdomain; a zone apex cannot be used for remote AI.",
        ));
    }
    let accounts = cf.list_accounts().await.map_err(|_| cf_failure())?;
    let account = if let Some(a) = &old {
        accounts.iter().find(|v| v.id == a.account_id)
    } else if accounts.len() == 1 {
        accounts.first()
    } else {
        None
    }
    .ok_or_else(|| {
        error(
            "account_ambiguous",
            "Use a token scoped to one Cloudflare account.",
        )
    })?;
    cf.check_dns_permission(&zone.id)
        .await
        .map_err(|_| cf_failure())?;
    let name = tunnel_name(svc);
    let found = cf
        .find_tunnel(&account.id, &name)
        .await
        .map_err(|_| cf_failure())?;
    let owned = old
        .as_ref()
        .filter(|a| a.hostname == hostname && a.account_id == account.id && a.zone_id == zone.id);
    let tunnel_action = match &found {
        None => "create",
        Some(id) if owned.is_some_and(|a| a.tunnel_created && a.tunnel_id.as_ref() == Some(id)) => {
            "reuse_owned"
        }
        Some(_) => "conflict",
    };
    let target = found.as_deref().unwrap_or("pending-new-tunnel");
    let dns = cf
        .plan_dns(&zone.id, hostname, target)
        .await
        .map_err(|_| cf_failure())?;
    let record = cf
        .dns_record(&zone.id, hostname)
        .await
        .map_err(|_| cf_failure())?;
    let record_owned = owned.is_some_and(|a| {
        a.dns_created
            && a.dns_id.as_deref().is_some()
            && record.as_ref().and_then(|r| r["id"].as_str()) == a.dns_id.as_deref()
    });
    let dns_action = if dns.action == "reuse" && !record_owned {
        "conflict"
    } else {
        dns.action.as_str()
    };
    let local = svc.work(|db| {
        let c = db.remote_config()?;
        let selected_ready = c.web_assistant_ids.iter().all(|id| db.assistant("owner", id).ok().flatten().is_some_and(|a| !a["publishedVersion"].is_null()));
        Ok(json!({"ownerSet":db.remote_owner_exists()?,"enabled":db.settings()?.enabled,"selectedReady":selected_ready}))
    }).await?;
    let mut blockers = Vec::new();
    if owned.is_some_and(|a| a.tunnel_id.is_some() && a.tunnel_id != found) {
        blockers.push(blocker("tunnel_changed", "The journaled tunnel is missing or replaced. Clean up the saved activation before creating another."));
    }
    if owned.is_some_and(|a| a.dns_id.is_some() && (!record_owned || dns_action != "reuse")) {
        blockers.push(blocker("dns_changed", "The journaled DNS record is missing or changed. Clean up the saved activation before retrying."));
    }
    if local["enabled"] != true {
        blockers.push(blocker("disabled", "Enable AI Studio first."));
    }
    if local["ownerSet"] != true {
        blockers.push(blocker(
            "owner_required",
            "Set the remote owner password first.",
        ));
    }
    if !web_assets_present() {
        blockers.push(blocker(
            "web_assets_missing",
            "Build the remote web bundle into this engine.",
        ));
    }
    if c.web_assistant_ids.is_empty() && !c.plain_chat {
        blockers.push(blocker(
            "assistant_required",
            "Select a published assistant or explicitly enable plain chat.",
        ));
    }
    if local["selectedReady"] != true {
        blockers.push(blocker(
            "assistant_unavailable",
            "A selected assistant is missing or unpublished.",
        ));
    }
    if !host.connector_ready() {
        blockers.push(blocker(
            "connector_missing",
            "Install a working cloudflared component first.",
        ));
    }
    if host
        .site_hostnames()?
        .iter()
        .any(|h| h.eq_ignore_ascii_case(hostname))
    {
        blockers.push(blocker(
            "hostname_conflict",
            "A website or deployment already uses this hostname.",
        ));
    }
    if zone.status != "active" {
        blockers.push(blocker(
            "zone_inactive",
            "Activate this Cloudflare zone first.",
        ));
    }
    if tunnel_action == "conflict" || dns_action == "conflict" {
        blockers.push(blocker(
            "resource_conflict",
            "Existing resources are not owned by this remote-access journal.",
        ));
    }
    // Reusing our tunnel is safe only when its config still matches exactly.
    let ingress = if let Some(id) = &found {
        cf.get_ingress(&account.id, id)
            .await
            .map_err(|_| cf_failure())?
    } else {
        None
    };
    if tunnel_action == "reuse_owned" {
        let expected = json!({"ingress":[{"hostname":hostname,"service":format!("http://127.0.0.1:{}",c.port)},{"service":"http_status:404"}]});
        if ingress.as_ref().is_some_and(|v| v != &expected) {
            blockers.push(blocker(
                "ingress_changed",
                "The owned tunnel configuration changed. Restore or clean it up before activating.",
            ));
        }
    }
    Ok(
        json!({"hostname":hostname,"account":{"id":account.id,"name":account.name},"zone":{"id":zone.id,"name":zone.name},
        "tunnel":{"name":name,"id":found,"action":tunnel_action},"ingress":{"service":format!("http://127.0.0.1:{}",c.port)},
        "dns":{"action":dns_action,"existing":dns.existing,"id":record.and_then(|r|r["id"].as_str().map(str::to_owned))},
        "config":c,"blockers":blockers,"auth":"Owner password, secure session cookie and CSRF; API keys for /v1.",
        "exposure":{"reachable":["Remote chat login and authenticated chat","Scoped /v1 API","Minimal health and instance marker"],"private":["Desktop administration","Model management","Engine pipe","Ollama"]},
        "cleanup":["Stop only the dedicated AI connector and listener","Delete only journal-owned unchanged DNS and tunnel resources when explicitly requested"],
        "verificationScope":"Public DNS and validated HTTPS from this PC; not an independent external-network probe"}),
    )
}

pub async fn plan(svc: Arc<AiService>, host: &dyn RemoteHost, hostname: &str) -> Result<Value> {
    let hostname = validate_hostname(hostname)?;
    let facts = snapshot(&svc, host, &hostname).await?;
    let mut journal = activation(&svc).await?.unwrap_or_else(|| RemoteActivation {
        hostname: hostname.clone(),
        account_id: facts["account"]["id"].as_str().unwrap_or_default().into(),
        zone_id: facts["zone"]["id"].as_str().unwrap_or_default().into(),
        tunnel_id: None,
        tunnel_created: false,
        dns_id: None,
        dns_created: false,
        ingress_set: false,
        nonce: uuid::Uuid::new_v4().simple().to_string(),
        state: "prepared".into(),
        plan_json: None,
        verification_json: None,
        updated_at: String::new(),
    });
    if journal.tunnel_id.is_none() && journal.dns_id.is_none() {
        journal.hostname = hostname;
        journal.account_id = facts["account"]["id"].as_str().unwrap_or_default().into();
        journal.zone_id = facts["zone"]["id"].as_str().unwrap_or_default().into();
        journal.state = "prepared".into();
    }
    let mut output = facts.clone();
    output["planId"] = json!(uuid::Uuid::new_v4().to_string());
    output["planHash"] = json!(hash(&facts));
    output["expiresAt"] = json!((Utc::now() + ChronoDuration::minutes(10)).to_rfc3339());
    journal.plan_json = Some(output.to_string());
    save(&svc, &mut journal).await?;
    Ok(output)
}

pub async fn activate(
    svc: Arc<AiService>,
    host: &dyn RemoteHost,
    plan_id: &str,
    plan_hash: &str,
    confirm_hostname: &str,
) -> Result<Value> {
    let mut journal = activation(&svc)
        .await?
        .ok_or_else(|| error("plan_required", "Prepare a remote-access plan first."))?;
    let reviewed: Value = serde_json::from_str(journal.plan_json.as_deref().unwrap_or("null"))?;
    let expiry = reviewed["expiresAt"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
    if reviewed["planId"] != plan_id
        || reviewed["planHash"] != plan_hash
        || journal.hostname != confirm_hostname
        || expiry.is_none_or(|t| t <= Utc::now())
    {
        return Err(error(
            "plan_changed",
            "The reviewed plan is missing, expired or does not match confirmation. Prepare a new plan.",
        ));
    }
    let fresh = snapshot(&svc, host, &journal.hostname).await?;
    if hash(&fresh) != plan_hash || fresh["blockers"].as_array().is_none_or(|a| !a.is_empty()) {
        return Err(error(
            "plan_changed",
            "Configuration or Cloudflare resources changed. Review a fresh plan.",
        ));
    }
    journal.state = "activating".into();
    journal.verification_json = None;
    save(&svc, &mut journal).await?;
    let cf = host.cloudflare().map_err(|_| cf_failure())?;
    let operation = async {
        if journal.tunnel_id.is_none() {
            let id = cf
                .create_tunnel(
                    &journal.account_id,
                    fresh["tunnel"]["name"].as_str().unwrap_or_default(),
                )
                .await
                .map_err(|_| cf_failure())?;
            journal.tunnel_id = Some(id);
            journal.tunnel_created = true;
            save(&svc, &mut journal).await?;
        }
        let id = journal
            .tunnel_id
            .clone()
            .context("Missing journal tunnel identity")?;
        let token = cf
            .tunnel_token(&journal.account_id, &id)
            .await
            .map_err(|_| cf_failure())?;
        host.secret_put(&format!("ai-remote-tunnel:{id}"), &token)
            .map_err(|_| {
                error(
                    "secret_store",
                    "Could not securely store the tunnel credential.",
                )
            })?;
        let c = config(&svc).await?;
        cf.put_tunnel_ingress(
            &journal.account_id,
            &id,
            &[(
                journal.hostname.clone(),
                format!("http://127.0.0.1:{}", c.port),
            )],
        )
        .await
        .map_err(|_| cf_failure())?;
        journal.ingress_set = true;
        save(&svc, &mut journal).await?;
        if journal.dns_id.is_none() {
            journal.dns_id = Some(
                cf.create_deployment_dns(
                    &journal.zone_id,
                    &journal.hostname,
                    &id,
                    "hostify-remote-ai",
                )
                .await
                .map_err(|_| cf_failure())?,
            );
            journal.dns_created = true;
            save(&svc, &mut journal).await?;
        }
        let listener = svc
            .remote
            .start(
                svc.clone(),
                RemoteOptions {
                    hostname: journal.hostname.clone(),
                    port: c.port,
                    marker_nonce: Some(journal.nonce.clone()),
                    #[cfg(any(test, feature = "remote-dev"))]
                    dev_http: false,
                },
            )
            .await;
        if !listener.running {
            return Err(error(
                "listener_failed",
                "The private remote listener could not start.",
            ));
        }
        host.start_connector(&id, &token).await.map_err(|_| {
            error(
                "connector_failed",
                "The dedicated AI connector could not start.",
            )
        })?;
        journal.state = "unverified".into();
        save(&svc, &mut journal).await?;
        svc.work(|db| {
            db.remote_audit_add(
                "remote_enabled",
                "Remote access enabled; public verification pending",
                Utc::now(),
            )?;
            Ok(Value::Null)
        })
        .await?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    if operation.is_err() {
        journal.state = "error".into();
        let _ = save(&svc, &mut journal).await;
        // Conservative rollback: keep all ownership evidence if cleanup fails.
        let _ = disable(svc.clone(), host, true).await;
        return Err(error(
            "activation_failed",
            "Activation failed. Remote access was stopped; inspect retained resource ownership before retrying cleanup.",
        ));
    }
    Ok(json!({"state":"unverified","verificationScope":"from_this_pc"}))
}

pub async fn disable(svc: Arc<AiService>, host: &dyn RemoteHost, cleanup: bool) -> Result<()> {
    svc.remote.stop().await;
    let Some(mut journal) = activation(&svc).await? else {
        return Ok(());
    };
    journal.state = "disabling".into();
    save(&svc, &mut journal).await?;
    if let Some(id) = &journal.tunnel_id {
        host.stop_connector(id).await?;
    }
    if cleanup {
        if journal.tunnel_id.is_none() && journal.dns_id.is_none() {
            svc.work(|db| {
                db.remote_activation_clear()?;
                Ok(Value::Null)
            })
            .await?;
            return Ok(());
        }
        let cf = host.cloudflare().map_err(|_| cf_failure())?;
        if journal.dns_created {
            if let (Some(dns), Some(tunnel)) = (&journal.dns_id, &journal.tunnel_id) {
                // Validate ID, type, target and hostname before permitting removal.
                let current = cf
                    .dns_record(&journal.zone_id, &journal.hostname)
                    .await
                    .map_err(|_| cf_failure())?;
                if let Some(record) = current {
                    if record["id"] != *dns
                        || record["content"] != format!("{tunnel}.cfargotunnel.com")
                        || record["type"] != "CNAME"
                    {
                        journal.state = "error".into();
                        save(&svc, &mut journal).await?;
                        return Err(error(
                            "cleanup_conflict",
                            "DNS changed externally; it was kept and the tunnel was not deleted.",
                        ));
                    }
                    if !cf
                        .delete_owned_dns(&journal.zone_id, dns, tunnel)
                        .await
                        .map_err(|_| cf_failure())?
                    {
                        return Err(error(
                            "cleanup_conflict",
                            "DNS ownership could not be confirmed; resources were kept.",
                        ));
                    }
                }
            }
            journal.dns_id = None;
            journal.dns_created = false;
            save(&svc, &mut journal).await?;
        }
        if journal.tunnel_created {
            if let Some(id) = &journal.tunnel_id {
                cf.delete_tunnel(&journal.account_id, id)
                    .await
                    .map_err(|_| cf_failure())?;
                host.secret_delete(&format!("ai-remote-tunnel:{id}"))?;
            }
            journal.tunnel_id = None;
            journal.tunnel_created = false;
            journal.ingress_set = false;
            save(&svc, &mut journal).await?;
        }
        svc.work(|db| {
            db.remote_activation_clear()?;
            db.remote_audit_add(
                "remote_disabled",
                "Remote access stopped and owned resources cleaned",
                Utc::now(),
            )?;
            Ok(Value::Null)
        })
        .await?;
    } else {
        journal.state = "local_only".into();
        journal.verification_json = None;
        save(&svc, &mut journal).await?;
        svc.work(|db| {
            db.remote_audit_add(
                "remote_disabled",
                "Remote access stopped; owned resources retained",
                Utc::now(),
            )?;
            Ok(Value::Null)
        })
        .await?;
    }
    Ok(())
}

async fn get(client: &reqwest::Client, url: &str, token: Option<&str>) -> Result<(u16, Vec<u8>)> {
    let mut request = client.get(url);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let mut response = request.send().await?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > 64 * 1024 {
            anyhow::bail!("Verification body exceeded limit");
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, body))
}

pub async fn verify(svc: Arc<AiService>, host: &dyn RemoteHost) -> Result<Value> {
    let mut journal = activation(&svc)
        .await?
        .ok_or_else(|| error("remote_disabled", "Remote access has not been activated."))?;
    if !["active", "unverified"].contains(&journal.state.as_str()) || !svc.remote.state().running {
        return Err(error(
            "remote_disabled",
            "Activate remote access before verifying it.",
        ));
    }
    let hostname = validate_hostname(&journal.hostname)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()?;
    let base = format!("https://{hostname}");
    let mut checks = Vec::new();
    let connected = if let Some(id) = journal.tunnel_id.as_deref() {
        host.connector_connections(id).await > 0
    } else {
        false
    };
    checks.push(json!({"name":"connector","passed":connected,"detail":"Dedicated AI connector metrics; not a public reachability test"}));
    let dns = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::net::lookup_host((hostname.as_str(), 443)),
    )
    .await;
    let resolved = dns
        .ok()
        .and_then(Result::ok)
        .is_some_and(|mut a| a.next().is_some());
    checks.push(json!({"name":"dns","passed":resolved,"detail":"System DNS resolution from this PC; no independent-network proof"}));
    for (name, path, status, expected) in [
        (
            "instance_marker",
            format!("/.well-known/hostify-remote/{}", journal.nonce),
            200,
            Some(journal.nonce.as_bytes()),
        ),
        ("anonymous_chat", "/web/api/conversations".into(), 401, None),
        ("anonymous_api", "/v1/assistants".into(), 401, None),
        ("no_admin", "/web/api/keys".into(), 404, None),
        ("no_runtime_admin", "/api/tags".into(), 404, None),
    ] {
        let result = get(&client, &format!("{base}{path}"), None).await;
        let passed =
            result.is_ok_and(|(code, body)| code == status && expected.is_none_or(|e| body == e));
        checks.push(json!({"name":name,"passed":passed,"detail":"Validated HTTPS, redirects disabled, from this PC"}));
    }
    let c = config(&svc).await?;
    if !c.web_assistant_ids.is_empty() {
        let ids = c.web_assistant_ids.clone();
        let key = svc
            .work(move |db| {
                let input = hostify_ai::api_keys::ApiKeyInput {
                    name: Some("Remote verification".into()),
                    assistant_ids: Some(ids),
                    raw_models: Some(Vec::new()),
                    expires_at: Some((Utc::now() + ChronoDuration::minutes(2)).to_rfc3339()),
                    rate_per_minute: Some(5),
                    max_concurrent: Some(1),
                };
                let (key, secret) = db.api_key_create(&input)?;
                Ok(json!({"id":key["id"],"secret":secret}))
            })
            .await?;
        let result = get(
            &client,
            &format!("{base}/v1/assistants"),
            key["secret"].as_str(),
        )
        .await;
        let revoke = key["id"].as_str().unwrap_or_default().to_owned();
        svc.work(move |db| {
            db.api_key_revoke(&revoke)?;
            Ok(Value::Null)
        })
        .await?;
        let passed = result.is_ok_and(|(code, body)| {
            code == 200
                && serde_json::from_slice::<Value>(&body)
                    .ok()
                    .is_some_and(|v| {
                        c.web_assistant_ids.iter().all(|id| {
                            v["data"]
                                .as_array()
                                .is_some_and(|a| a.iter().any(|x| x["id"] == *id))
                        })
                    })
        });
        checks.push(json!({"name":"authorized_assistants","passed":passed,"detail":"Temporary scoped verification key, revoked after request"}));
    } else {
        checks.push(json!({"name":"authorized_assistants","passed":false,"detail":"No published assistant selected; authorized routing not verified"}));
    }
    let all = checks.iter().all(|c| c["passed"] == true);
    let at = Utc::now().to_rfc3339();
    let report = json!({"verifiedAt":if all {Some(at.clone())} else {None},"lastCheckedAt":at,"scope":"from_this_pc","independentExternalNetwork":false,"checks":checks});
    journal.verification_json = Some(report.to_string());
    journal.state = if all { "active" } else { "unverified" }.into();
    save(&svc, &mut journal).await?;
    Ok(report)
}

pub async fn recover(svc: Arc<AiService>, host: &dyn RemoteHost) -> Result<()> {
    let Some(mut journal) = activation(&svc).await? else {
        return Ok(());
    };
    if ["activating", "disabling"].contains(&journal.state.as_str()) {
        journal.state = "error".into();
        journal.verification_json = None;
        save(&svc, &mut journal).await?;
        return Ok(());
    }
    if !["active", "unverified"].contains(&journal.state.as_str()) {
        return Ok(());
    }
    // Historical verification must never remain green after a restart failure.
    journal.state = "unverified".into();
    journal.verification_json = None;
    save(&svc, &mut journal).await?;
    let outcome = async {
        let c = config(&svc).await?;
        let allowed = svc
            .work(|db| Ok(json!(db.settings()?.enabled && db.remote_owner_exists()?)))
            .await?;
        if allowed != true || !web_assets_present() || !host.connector_ready() {
            return Err(error(
                "recovery_required",
                "Remote prerequisites are no longer ready. Review remote access settings.",
            ));
        }
        let hostname = validate_hostname(&journal.hostname)?;
        let id = journal
            .tunnel_id
            .as_deref()
            .ok_or_else(|| error("recovery_required", "Saved tunnel identity is missing."))?;
        let token = host
            .secret_get(&format!("ai-remote-tunnel:{id}"))?
            .ok_or_else(|| error("recovery_required", "Saved tunnel credential is missing."))?;
        let listener = svc
            .remote
            .start(
                svc.clone(),
                RemoteOptions {
                    hostname,
                    port: c.port,
                    marker_nonce: Some(journal.nonce.clone()),
                    #[cfg(any(test, feature = "remote-dev"))]
                    dev_http: false,
                },
            )
            .await;
        if !listener.running {
            return Err(error(
                "listener_failed",
                "The remote listener could not restart.",
            ));
        }
        if host.start_connector(id, &token).await.is_err() {
            svc.remote.stop().await;
            return Err(error(
                "connector_failed",
                "The dedicated remote connector could not restart.",
            ));
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    if let Err(failure) = outcome {
        svc.remote.stop().await;
        journal.state = "error".into();
        journal.verification_json = Some(json!({"verifiedAt":null,"lastCheckedAt":Utc::now().to_rfc3339(),"scope":"from_this_pc","checks":[{"name":"recovery","passed":false,"detail":"Remote restart failed. Check listener port, owner setup, assets and saved tunnel credentials."}]}).to_string());
        save(&svc, &mut journal).await?;
        return Err(failure);
    }
    Ok(())
}
