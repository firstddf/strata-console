//! Router HTTP client (ureq, blocking).
//!
//! Contract (same as StrataRouter / the PS console):
//!   base = http://<host>:<port>
//!   GET  /health            no key
//!   GET  /v1/models, /v1/status, /metrics   Bearer key
//!   POST /load, /unload     Bearer key, JSON body "{}"

use serde_json::Value;
use std::time::Duration;

fn agent_with_timeout(t: Duration) -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .timeout_global(Some(t))
        .build();
    ureq::Agent::new_with_config(cfg)
}

/// Cloneable so a worker thread can run a verb on a private copy while the
/// shared state lock is NOT held (the GUI worker clones it to stay lock-free).
#[derive(Clone)]
pub struct RouterApi {
    base: String,
    api_key: String,
    fast: ureq::Agent,
    unload_agent: ureq::Agent,
    load_agent: ureq::Agent,
}

impl RouterApi {
    pub fn new(base: &str, api_key: &str) -> Self {
        Self {
            base: base.to_string(),
            api_key: api_key.to_string(),
            fast: agent_with_timeout(Duration::from_secs(5)),
            unload_agent: agent_with_timeout(Duration::from_secs(60)),
            load_agent: agent_with_timeout(Duration::from_secs(900)),
        }
    }

    fn finish(res: Result<ureq::http::Response<ureq::Body>, ureq::Error>, url: &str) -> Result<Value, String> {
        let mut res = res.map_err(|e| format!("{url}: {e}"))?;
        let status = res.status().as_u16();
        let body = res.body_mut().read_to_string().unwrap_or_default();
        if status >= 400 {
            let snippet: String = body.chars().take(200).collect();
            return Err(format!("HTTP {status}: {snippet}"));
        }
        serde_json::from_str(&body).map_err(|e| format!("invalid JSON from {url}: {e}"))
    }

    /// GET with Bearer key (fast timeouts).
    pub fn get(&self, path: &str) -> Result<Value, String> {
        let url = format!("{}{}", self.base, path);
        let res = self
            .fast
            .get(&url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .call();
        Self::finish(res, &url)
    }

    /// GET /health — no key required.
    pub fn health(&self) -> Result<Value, String> {
        let url = format!("{}/health", self.base);
        let res = self.fast.get(&url).call();
        Self::finish(res, &url)
    }

    /// POST /load — waits for the engine (can take 20-60 s or more).
    pub fn load(&self) -> Result<Value, String> {
        let url = format!("{}/load", self.base);
        let res = self
            .load_agent
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
            .send("{}");
        Self::finish(res, &url)
    }

    /// POST /unload.
    pub fn unload(&self) -> Result<Value, String> {
        let url = format!("{}/unload", self.base);
        let res = self
            .unload_agent
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
            .send("{}");
        Self::finish(res, &url)
    }

    /// Whether the service answers /health.
    pub fn is_up(&self) -> bool {
        self.health().is_ok()
    }
}

/// Whether the local monitor proxy answers /api/ping (same probe as the
/// PS-era launcher: 200 + body token).
pub fn monitor_probe_ok(url: &str) -> bool {
    match agent_with_timeout(Duration::from_secs(1)).get(url).call() {
        Ok(mut res) => {
            let status = res.status().as_u16();
            let body = res.body_mut().read_to_string().unwrap_or_default();
            status == 200 && body.contains("strata-router-dashboard")
        }
        Err(_) => false,
    }
}
