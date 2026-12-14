//! Local Perplexity 0.6B encoder through a pinned ONNX Runtime library.
//! Only full tag paths and their vectors are cached. Never a query, title or excerpt.
use anyhow::{Context, Result, bail, ensure};
use ort::{environment::Environment, session::Session, value::Tensor};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use tokenizers::Tokenizer;

const WIDTH: usize = 1024;
// Bound CPU attention memory. A long excerpt becomes independent passages.
const PASSAGE: usize = 256;
const BATCH: usize = 16;

#[derive(Deserialize)]
pub struct Request {
    #[serde(default)]
    pub warmup: bool,
    #[serde(default)]
    pub query: bool,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub library: String,
    #[serde(default)]
    #[cfg_attr(not(unix), allow(dead_code))]
    pub idle: Option<u32>,
}

pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The pinned ONNX Runtime archive for this platform, if any.
pub fn runtime(spec: &Value) -> Result<&Value> {
    spec["runtime"]
        .get(platform())
        .with_context(|| format!("no ONNX Runtime build pinned for {}", platform()))
}

pub fn digest(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hex(&hash.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub struct Model {
    folder: PathBuf,
    revision: String,
    tokenizer: Tokenizer,
    query_id: u32,
    pad_id: u32,
    environment: Environment,
    session: Option<Session>,
}

impl Model {
    /// Verify the installed files and load the tokenizer and runtime library.
    /// The weights load on first use.
    pub fn open(dir: &Path, spec: &Value) -> Result<Self> {
        let folder = dir.join("lightweight");
        let files = spec["files"].as_object().context("invalid model spec")?;
        for (name, checksum) in files {
            let path = folder.join(name);
            ensure!(path.is_file(), "model files changed");
            // The installer hashed the 2 GB weights. Recheck the graph and tokenizer.
            if name.ends_with(".onnx") || name.ends_with(".json") {
                ensure!(
                    Some(digest(&path)?.as_str()) == checksum.as_str(),
                    "model files changed"
                );
            }
        }
        let library = folder.join(runtime(spec)?["file"].as_str().context("invalid spec")?);
        ensure!(library.is_file(), "ONNX Runtime missing");
        let environment = ort::init_from(&library)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .with_name("heddly")
            .build()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut tokenizer =
            Tokenizer::from_file(folder.join("tokenizer.json")).map_err(|e| anyhow::anyhow!(e))?;
        // Treat special-token text inside user input as plain text.
        tokenizer.set_encode_special_tokens(true);
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(None)
            .map_err(|e| anyhow::anyhow!(e))?;
        let (query_id, pad_id) = (
            tokenizer.token_to_id("[Q] "),
            tokenizer.token_to_id("<|endoftext|>"),
        );
        ensure!(
            (query_id, pad_id) == (Some(248077), Some(248044)),
            "unexpected tokenizer"
        );
        Ok(Self {
            folder,
            revision: format!(
                "{}/{}",
                spec["revision"].as_str().unwrap_or_default(),
                spec["build"].as_str().unwrap_or_default()
            ),
            tokenizer,
            query_id: 248077,
            pad_id: 248044,
            environment,
            session: None,
        })
    }

    fn session(&mut self) -> Result<&mut Session> {
        if self.session.is_none() {
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
            let err = |e: &dyn std::fmt::Display| anyhow::anyhow!("{e}");
            let builder = Session::builder(&self.environment).map_err(|e| err(&e))?;
            let builder = builder.with_intra_threads(threads).map_err(|e| err(&e))?;
            // ort defaults to MaxEfficiency, which registers CoreML on macOS
            // and recompiles the whole model on every load. Stay on the CPU.
            let builder = builder
                .with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU)
                .map_err(|e| err(&e))?;
            // Prepacking copies every weight at load. Skipping it cuts a
            // Balanced reload from about 700 ms to 120 ms for a few
            // milliseconds per query.
            let mut builder = builder
                .with_config_entry("session.disable_prepacking", "1")
                .map_err(|e| err(&e))?;
            let session = builder
                .commit_from_file(self.folder.join("text_model.onnx"))
                .map_err(|e| err(&e))?;
            self.session = Some(session);
        }
        Ok(self.session.as_mut().expect("session loaded"))
    }

    /// Release the weights and keep the verified tokenizer and runtime.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub fn release(&mut self) {
        self.session = None;
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            unsafe extern "C" {
                fn malloc_trim(pad: usize) -> i32;
            }
            // SAFETY: glibc's malloc_trim only returns free heap pages to the OS.
            unsafe { malloc_trim(0) };
        }
    }

    #[cfg_attr(not(unix), allow(dead_code))]
    pub fn loaded(&self) -> bool {
        self.session.is_some()
    }

    // Mirror the checkpoint's encode_queries and encode for single strings:
    // queries prepend "[Q] " and pool every token; documents prepend "[D] "
    // and pool only the tokens that overlap the text itself.
    fn encode(&mut self, texts: &[&str], query: bool) -> Result<Vec<Vec<f32>>> {
        let prefix = if query { "" } else { "[D] " };
        let rows = self
            .tokenizer
            .encode_batch(
                texts
                    .iter()
                    .map(|t| format!("{prefix}{t}"))
                    .collect::<Vec<_>>(),
                true,
            )
            .map_err(|e| anyhow::anyhow!(e))?;
        let size = rows.iter().map(|r| r.get_ids().len()).max().unwrap_or(0) + usize::from(query);
        let n = rows.len();
        let mut ids = vec![i64::from(self.pad_id); n * size];
        let mut attention = vec![0i64; n * size];
        let mut pool = vec![0i64; n * size];
        for (i, (text, row)) in texts.iter().zip(&rows).enumerate() {
            let mut tokens: Vec<i64> = row.get_ids().iter().map(|&t| i64::from(t)).collect();
            let at = i * size;
            if query {
                tokens.insert(0, i64::from(self.query_id));
                pool[at..at + tokens.len()].fill(1);
            } else {
                // Offsets are bytes here and characters in Python. Both
                // select the same tokens.
                let (start, end) = (prefix.len(), prefix.len() + text.len());
                let span: Vec<_> = row
                    .get_offsets()
                    .iter()
                    .enumerate()
                    .filter(|(_, (a, b))| b > a && *a < end && *b > start)
                    .map(|(j, _)| j)
                    .collect();
                let (first, last) = (
                    *span.first().context("document produced no tokens")?,
                    *span.last().context("document produced no tokens")?,
                );
                pool[at + first..=at + last].fill(1);
            }
            ids[at..at + tokens.len()].copy_from_slice(&tokens);
            attention[at..at + tokens.len()].fill(1);
        }
        let shape = [n as i64, size as i64];
        let session = self.session()?;
        let outputs = session
            .run(ort::inputs! {
                "input_ids" => Tensor::from_array((shape, ids))?,
                "attention_mask" => Tensor::from_array((shape, attention))?,
                "pool_mask" => Tensor::from_array((shape, pool))?,
            })
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let (dims, raw) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        ensure!(
            dims.len() == 2 && dims[0] as usize == n && dims[1] as usize == WIDTH,
            "unexpected embedding width"
        );
        raw.chunks(WIDTH).map(unit).collect()
    }

    fn inputs(&mut self, text: &str, query: bool) -> Result<Vec<Vec<f32>>> {
        if query {
            return self.encode(&[text], true);
        }
        let ids = self
            .tokenizer
            .encode(text, false)
            .map_err(|e| anyhow::anyhow!(e))?
            .get_ids()
            .to_vec();
        ensure!(!ids.is_empty() && ids.len() <= 2048, "invalid excerpt size");
        if ids.len() <= PASSAGE {
            return self.encode(&[text], false);
        }
        let mut out = Vec::new();
        for chunk in ids.chunks(PASSAGE) {
            let passage = self
                .tokenizer
                .decode(chunk, false)
                .map_err(|e| anyhow::anyhow!(e))?;
            out.extend(self.encode(&[&passage], false)?);
        }
        Ok(out)
    }

    /// Indices of the best tags, best first.
    pub fn rank(&mut self, request: &Request, dir: &Path) -> Result<Vec<usize>> {
        if request.warmup {
            self.session()?;
            return Ok(vec![]);
        }
        let query = request.query;
        let probe = self.inputs(&request.text, query)?;
        let role = if query { "document" } else { "query" };
        let library = hex(&Sha256::digest(request.library.as_bytes()));
        let mut cache = Connection::open(dir.join(format!("{library}.sqlite")))?;
        cache.execute(
            "CREATE TABLE IF NOT EXISTS vectors(
                key BLOB PRIMARY KEY, revision TEXT NOT NULL, vector BLOB NOT NULL)",
            [],
        )?;
        let mut scores = Vec::with_capacity(request.tags.len());
        for tags in request.tags.chunks(BATCH) {
            let keys: Vec<Vec<u8>> = tags
                .iter()
                .map(|t| Sha256::digest(format!("pplx-v2-context/1024/v1/{role}/{t}")).to_vec())
                .collect();
            let mut vectors: Vec<Option<Vec<f32>>> = Vec::with_capacity(tags.len());
            for key in &keys {
                let row: Option<Vec<u8>> = cache
                    .query_row(
                        "SELECT vector FROM vectors WHERE key=?1 AND revision=?2",
                        params![key, self.revision],
                        |r| r.get(0),
                    )
                    .optional()?;
                let vector = row.filter(|b| b.len() == WIDTH * 4).map(|b| {
                    b.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| f32::from_le_bytes(*c))
                        .collect::<Vec<_>>()
                });
                vectors.push(vector.filter(|v| (norm(v) - 1.0).abs() < 0.001));
            }
            let missing: Vec<usize> = (0..tags.len()).filter(|&i| vectors[i].is_none()).collect();
            if !missing.is_empty() {
                let texts: Vec<&str> = missing.iter().map(|&i| tags[i].as_str()).collect();
                let fresh = self.encode(&texts, !query)?;
                let tx = cache.transaction()?;
                for (&i, vector) in missing.iter().zip(fresh) {
                    let blob: Vec<u8> = vector.iter().flat_map(|x| x.to_le_bytes()).collect();
                    tx.execute(
                        "INSERT OR REPLACE INTO vectors VALUES(?1,?2,?3)",
                        params![keys[i], self.revision, blob],
                    )?;
                    vectors[i] = Some(vector);
                }
                tx.commit()?;
            }
            for vector in vectors.into_iter().flatten() {
                let best = probe
                    .iter()
                    .map(|p| p.iter().zip(&vector).map(|(a, b)| a * b).sum::<f32>())
                    .fold(f32::NEG_INFINITY, f32::max);
                scores.push(best);
            }
        }
        ensure!(scores.len() == request.tags.len(), "missing tag vectors");
        let Some(best) = scores.iter().copied().reduce(f32::max) else {
            return Ok(vec![]);
        };
        // Short labels used as queries against excerpts score lower than
        // natural-language searches. Avoid adding weak runners-up.
        let floor = if query {
            0.28f32.max(best - 0.05)
        } else {
            0.255f32.max(best - 0.025)
        };
        let mut picked: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] >= floor).collect();
        picked.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        picked.truncate(request.limit);
        Ok(picked)
    }
}

fn norm(v: &[f32]) -> f32 {
    v.iter().map(|x| x * x).sum::<f32>().sqrt()
}

fn unit(raw: &[f32]) -> Result<Vec<f32>> {
    let length = norm(raw);
    if !(length.is_finite() && length > 0.0) {
        bail!("invalid embedding");
    }
    Ok(raw.iter().map(|x| x / length).collect())
}
