//! One request to an explicitly selected embeddings provider. No redirects or proxies.
use crate::settings::Server;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// The whole request, including every batch, must finish within this budget.
const DEADLINE: Duration = Duration::from_secs(20);
/// Each connect, read and write must make progress within this time.
const STALL: Duration = Duration::from_secs(5);
const BODY_LIMIT: u64 = 8 << 20;
const BATCH: usize = 32;

#[derive(Deserialize)]
struct Request {
    spec: Server,
    query: bool,
    text: String,
    tags: Vec<String>,
    limit: usize,
}

/// Rank `tags` against `text` with the configured server. Returns tag indices, best first.
pub fn rank(request: &Value) -> Result<Vec<usize>> {
    let request: Request = serde_json::from_value(request.clone())?;
    let spec = &request.spec;
    spec.validate()?;
    ensure!(request.query || spec.documents, "document sharing disabled");
    let client = Client::new(spec)?;
    let (probe_role, tag_role) = if request.query {
        ("query", "document")
    } else {
        ("document", "query")
    };
    let probe = client
        .embed(&[request.text.as_str()], probe_role)?
        .pop()
        .context("missing vector")?;
    // Recompute server vectors. No reuse across models, revisions or devices.
    let mut scores = Vec::with_capacity(request.tags.len());
    for batch in request.tags.chunks(BATCH) {
        let batch: Vec<_> = batch.iter().map(String::as_str).collect();
        for v in client.embed(&batch, tag_role)? {
            ensure!(v.len() == probe.len(), "inconsistent vector width");
            scores.push(probe.iter().zip(&v).map(|(a, b)| a * b).sum());
        }
    }
    select(&scores, request.limit)
}

/// Keep scores of at least 0.28 and within 0.05 of the best, best first.
fn select(scores: &[f64], limit: usize) -> Result<Vec<usize>> {
    let best = scores.iter().copied().reduce(f64::max).context("no tags")?;
    let floor = f64::max(0.28, best - 0.05);
    let mut hits: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] >= floor).collect();
    hits.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    hits.truncate(limit);
    Ok(hits)
}

struct Client<'a> {
    agent: ureq::Agent,
    spec: &'a Server,
    auth: Option<String>,
    start: Instant,
}

impl<'a> Client<'a> {
    fn new(spec: &'a Server) -> Result<Self> {
        let start = Instant::now();
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .build();
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent("heddly")
            .timeout_connect(Some(STALL))
            .timeout_per_read(Some(STALL))
            .timeout_per_write(Some(STALL))
            .tls_config(tls)
            .build()
            .new_agent();
        let auth = if spec.keyring {
            Some(format!("Bearer {}", keyring_token(&spec.endpoint, start)?))
        } else {
            None
        };
        Ok(Self {
            agent,
            spec,
            auth,
            start,
        })
    }

    fn remaining(&self) -> Result<Duration> {
        DEADLINE
            .checked_sub(self.start.elapsed())
            .filter(|d| !d.is_zero())
            .context("embedding provider deadline exceeded")
    }

    fn embed(&self, texts: &[&str], role: &str) -> Result<Vec<Vec<f64>>> {
        let mut body =
            json!({"model": self.spec.model, "input": texts, "encoding_format": "float"});
        if self.spec.roles {
            body["input_type"] = json!(role);
        }
        let mut request = self
            .agent
            .post(&self.spec.endpoint)
            .config()
            .timeout_global(Some(self.remaining()?))
            .build()
            .header("Content-Type", "application/json");
        if let Some(auth) = &self.auth {
            request = request.header("Authorization", auth);
        }
        let mut response = request.send(serde_json::to_vec(&body)?)?;
        ensure!(
            response.status() == 200,
            "embedding provider refused the request"
        );
        let raw = response
            .body_mut()
            .with_config()
            .limit(BODY_LIMIT)
            .read_to_vec()?;
        vectors(
            &serde_json::from_slice(&raw)?,
            &self.spec.model,
            texts.len(),
        )
    }
}

/// Validate an OpenAI-shaped reply and return unit vectors in input order.
fn vectors(result: &Value, model: &str, count: usize) -> Result<Vec<Vec<f64>>> {
    if let Some(m) = result.get("model") {
        ensure!(m.as_str() == Some(model), "unexpected model");
    }
    let rows = result["data"].as_array().context("missing data")?;
    ensure!(rows.len() == count, "unexpected vector count");
    let mut out = vec![None; count];
    for row in rows {
        let index = row["index"].as_u64().context("invalid index")? as usize;
        let slot = out.get_mut(index).context("invalid index")?;
        ensure!(slot.is_none(), "duplicate index");
        let values = row["embedding"].as_array().context("invalid embedding")?;
        ensure!((1..=8192).contains(&values.len()), "invalid vector width");
        let v = values
            .iter()
            .map(|x| x.as_f64().filter(|x| x.is_finite()))
            .collect::<Option<Vec<_>>>()
            .context("invalid vector")?;
        // Scale first so large finite values do not overflow the norm.
        let scale = v.iter().fold(0.0, |m: f64, x| m.max(x.abs()));
        ensure!(scale > 0.0, "zero vector");
        let norm = scale * v.iter().map(|x| (x / scale).powi(2)).sum::<f64>().sqrt();
        ensure!(norm.is_finite() && norm > 0.0, "invalid vector");
        *slot = Some(v.into_iter().map(|x| x / norm).collect());
    }
    out.into_iter()
        .collect::<Option<_>>()
        .context("missing vector")
}

/// Read a bearer token from the Secret Service. Never logged or passed as an argument.
fn keyring_token(endpoint: &str, start: Instant) -> Result<String> {
    let mut child = Command::new("/usr/bin/secret-tool")
        .args(["lookup", "heddly-endpoint", endpoint])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let limit = Duration::from_secs(4).min(DEADLINE.saturating_sub(start.elapsed()));
    let status = crate::integrations::wait_timeout(&mut child, limit)?;
    ensure!(status.success(), "keyring lookup failed");
    let mut out = String::new();
    child
        .stdout
        .take()
        .context("missing pipe")?
        .take(4096)
        .read_to_string(&mut out)?;
    let key = out.trim();
    ensure!(
        !key.is_empty() && key.bytes().all(|b| (0x20..0x7f).contains(&b)),
        "invalid keyring token"
    );
    Ok(key.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_keeps_close_scores_in_order() {
        assert_eq!(select(&[0.1, 0.9, 0.87, 0.3], 5).unwrap(), [1, 2]);
        assert_eq!(select(&[0.2, 0.1], 5).unwrap(), Vec::<usize>::new());
        assert_eq!(select(&[0.5, 0.5, 0.5], 2).unwrap(), [0, 1]);
        assert!(select(&[], 5).is_err());
    }

    #[test]
    fn replies_are_validated_and_normalized() {
        let ok = json!({"model":"m","data":[{"index":1,"embedding":[0,2]},{"index":0,"embedding":[3,0]}]});
        assert_eq!(
            vectors(&ok, "m", 2).unwrap(),
            [vec![1.0, 0.0], vec![0.0, 1.0]]
        );
        let no_model = json!({"data":[{"index":0,"embedding":[1e300,1e300]}]});
        let v = &vectors(&no_model, "m", 1).unwrap()[0];
        assert!((v[0] - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
        for bad in [
            json!({"model":"other","data":[{"index":0,"embedding":[1]}]}),
            json!({"data":[{"index":0,"embedding":[0,0]}]}),
            json!({"data":[{"index":1,"embedding":[1]}]}),
            json!({"data":[{"index":true,"embedding":[1]}]}),
            json!({"data":[{"index":0.0,"embedding":[1]}]}),
            json!({"data":[{"index":0,"embedding":[true]}]}),
            json!({"data":[{"index":0,"embedding":[]}]}),
            json!({"data":[{"index":0,"embedding":"1"}]}),
            json!({"data":[]}),
        ] {
            assert!(vectors(&bad, "m", 1).is_err(), "{bad}");
        }
        let dup = json!({"data":[{"index":0,"embedding":[1]},{"index":0,"embedding":[1]}]});
        assert!(vectors(&dup, "m", 2).is_err());
    }
}
