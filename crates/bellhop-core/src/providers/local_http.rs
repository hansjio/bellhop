//! Pure-Rust OpenAI-compatible HTTP client for local LLMs (`oMLX`, `Ollama`, `LM Studio`).

use std::time::Duration;

use serde_json::json;

use crate::firewall::{BillingAudit, validate_local_loopback_url};
use crate::global_config::{AuthRoute, ProviderEntry};
use crate::{BellhopError, Result};

use super::{ProviderRequest, ProviderResult};

/// Minimum Ollama context window required for reliable agent/review loops.
pub const OLLAMA_MIN_NUM_CTX: usize = 65_536;

/// Probe `GET <base_url>/models` on a local loopback server with a short timeout.
pub fn probe_local_openai_endpoint(base_url: &str) -> Option<String> {
    if validate_local_loopback_url(base_url).is_err() {
        return None;
    }
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(350)))
        .build()
        .into();

    let mut resp = agent.get(&url).call().ok()?;
    let body = resp.body_mut().read_to_string().ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&body).ok()?;
    parsed
        .get("data")
        .and_then(|d| d.as_array())
        .and_then(|arr| arr.first())
        .and_then(|m| m.get("id"))
        .and_then(|id| id.as_str())
        .map(ToString::to_string)
        .or_else(|| Some(String::new()))
}

/// Execute a chat completion against a local OpenAI-compatible endpoint (`127.0.0.1`).
pub fn run_openai_compatible(
    name: &str,
    entry: &ProviderEntry,
    req: &ProviderRequest,
    audit: &BillingAudit,
) -> Result<ProviderResult> {
    if entry.auth_route == AuthRoute::Local {
        validate_local_loopback_url(&entry.base_url)?;
    }

    let base = entry.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err(BellhopError::Config(format!(
            "Provider '{name}' is missing base_url."
        )));
    }
    if !base.starts_with("http://") {
        return Err(BellhopError::Config(format!(
            "Pure-Rust default build supports local http:// OpenAI-compatible endpoints (got '{base}')."
        )));
    }

    let model = req
        .model_override
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| entry.model.trim());
    if model.is_empty() {
        return Err(BellhopError::Config(format!(
            "Local provider '{name}' requires a model name."
        )));
    }

    let mut payload = json!({
        "model": model,
        "messages": [
            { "role": "user", "content": req.prompt }
        ],
        "temperature": 0.1
    });

    // Ensure Ollama receives `num_ctx >= 65536` on chat completions.
    if base.contains(":11434") || name.to_ascii_lowercase().contains("ollama") {
        payload["options"] = json!({ "num_ctx": OLLAMA_MIN_NUM_CTX });
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(req.timeout_secs)))
        .build()
        .into();

    let start = std::time::Instant::now();
    let url = format!("{base}/chat/completions");
    let mut call = agent.post(&url);
    if entry.auth_route == AuthRoute::Api
        && !entry.api_key_env.trim().is_empty()
        && let Ok(token) = std::env::var(entry.api_key_env.trim())
    {
        call = call.header("Authorization", &format!("Bearer {token}"));
    }

    let payload_str = serde_json::to_string(&payload).map_err(|e| {
        BellhopError::Process(format!("Failed to serialize local HTTP payload: {e}"))
    })?;
    let mut resp = call
        .header("Content-Type", "application/json")
        .send(&payload_str)
        .map_err(|e| BellhopError::Process(format!("Local HTTP call to '{url}' failed: {e}")))?;
    let body = resp.body_mut().read_to_string().map_err(|e| {
        BellhopError::Process(format!("Failed reading response from '{url}': {e}"))
    })?;
    let parsed: serde_json::Value = serde_json::from_str(&body).map_err(|e| {
        BellhopError::Process(format!("Invalid JSON response from '{url}': {e}"))
    })?;

    let content = parsed["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string();

    let effort_label = if entry.effort.trim().is_empty() {
        "<server-default>".to_string()
    } else {
        entry.effort.trim().to_string()
    };

    Ok(ProviderResult {
        provider: name.to_string(),
        kind: entry.kind,
        model: model.to_string(),
        effort: effort_label,
        scope: req.scope,
        billing_audit: audit.overage_status.clone(),
        quota_remaining: entry.quota_remaining.clone(),
        exit_code: 0,
        timed_out: false,
        duration_ms: start.elapsed().as_millis() as u64,
        signal: "success".to_string(),
        output: content,
        stderr: String::new(),
        sandbox_warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use crate::global_config::{BillingMode, OveragePolicy, ProviderKind, WorkerScope};

    #[test]
    fn local_http_talks_to_mock_loopback_and_sets_ollama_num_ctx() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            let mut expected_total = None;
            loop {
                let n = stream.read(&mut chunk).unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if expected_total.is_none()
                    && let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let hdrs = String::from_utf8_lossy(&buf[..hdr_end]);
                    let content_len = hdrs
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    expected_total = Some(hdr_end + 4 + content_len);
                }
                if let Some(total) = expected_total
                    && buf.len() >= total
                {
                    break;
                }
            }
            let req_str = String::from_utf8_lossy(&buf).into_owned();
            assert!(req_str.contains("\"num_ctx\":65536"), "req={req_str}");

            let body = r#"{"choices":[{"message":{"content":"hello from local llm"}}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let entry = ProviderEntry {
            kind: ProviderKind::OpenaiCompatible,
            auth_route: AuthRoute::Local,
            billing_mode: BillingMode::IncludedOnly,
            overage_policy: OveragePolicy::ForbidOverage,
            command: String::new(),
            base_url: format!("http://127.0.0.1:{}/v1", addr.port()),
            api_key_env: String::new(),
            model: "qwen2.5-coder:7b".into(),
            effort: String::new(),
            scopes: vec![WorkerScope::ReadOnly],
            quota_remaining: "local".into(),
            enabled: true,
            extra_args: Vec::new(),
            allow_repo_selection: None,
        };
        let req = ProviderRequest {
            prompt: "hi".into(),
            scope: WorkerScope::ReadOnly,
            model_override: None,
            effort_override: None,
            timeout_secs: 5,
            extra_dirs: Vec::new(),
        };
        let audit = BillingAudit {
            auth_route: AuthRoute::Local,
            billing_mode: BillingMode::IncludedOnly,
            overage_status: "local_no_overage".into(),
        };

        let res = run_openai_compatible("ollama", &entry, &req, &audit).unwrap();
        assert_eq!(res.output, "hello from local llm");
        handle.join().unwrap();
    }
}
