//! Production adapter for the separate remote-AI tunnel lifecycle.
//! No website lifecycle method is called by this adapter.
use crate::{remote_tunnel::RemoteHost, state::Engine};
use anyhow::{Result, anyhow};
use async_trait::async_trait;
use hostify_core::cloudflare::CloudflareClient;
use serde_json::Value;

#[async_trait]
impl RemoteHost for Engine {
    fn cloudflare(&self) -> Result<CloudflareClient> {
        let token = self
            .secrets
            .get("cloudflare-token")?
            .ok_or_else(|| anyhow!("Connect your Cloudflare account first"))?;
        let log = self.store.root.join("logs/cloudflare.log");
        let client = CloudflareClient::production(token).with_logger(move |line| {
            let _ = crate::supervisor::append_log(&log, line);
        });
        Ok(client)
    }

    fn site_hostnames(&self) -> Result<Vec<String>> {
        let db = self.store.db()?;
        let mut names = Vec::new();
        let mut statement = db.prepare("SELECT hostname FROM domains")?;
        for row in statement.query_map([], |r| r.get::<_, String>(0))? {
            names.push(row?);
        }
        // Include deployment reservations, including interrupted work, instead of
        // allowing AI activation to take a hostname with an existing site journal.
        let mut statement = db.prepare("SELECT snapshot_json FROM deployments")?;
        for row in statement.query_map([], |r| r.get::<_, String>(0))? {
            let snapshot: Value = serde_json::from_str(&row?)?;
            if let Some(hostname) = snapshot["hostname"].as_str() {
                names.push(hostname.to_owned());
            }
        }
        names.sort();
        names.dedup();
        Ok(names)
    }

    fn connector_ready(&self) -> bool {
        // Planning is read-only and must not spawn a version probe. Launch still
        // validates the executable; mere presence is not connection readiness.
        self.supervisor.is_some()
            && self
                .store
                .root
                .join("bin")
                .join(hostify_core::paths::CLOUDFLARED_EXE)
                .is_file()
    }

    fn secret_get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.secrets.get(key)?)
    }
    fn secret_put(&self, key: &str, value: &str) -> Result<()> {
        Ok(self.secrets.set(key, value)?)
    }
    fn secret_delete(&self, key: &str) -> Result<()> {
        Ok(self.secrets.delete(key)?)
    }

    async fn start_connector(&self, id: &str, token: &str) -> Result<()> {
        self.supervisor
            .as_ref()
            .ok_or_else(|| anyhow!("Remote connector supervision is unavailable"))?
            .start_ai_remote_connector(id, token)
            .await
            .map_err(anyhow::Error::msg)
    }
    async fn stop_connector(&self, id: &str) -> Result<()> {
        self.supervisor
            .as_ref()
            .ok_or_else(|| anyhow!("Remote connector supervision is unavailable"))?
            .stop_ai_remote_connector(id)
            .await
            .map_err(anyhow::Error::msg)
    }
    async fn connector_connections(&self, id: &str) -> u64 {
        match &self.supervisor {
            Some(supervisor) => supervisor.ai_remote_connector_connections(id).await,
            None => 0,
        }
    }
}
