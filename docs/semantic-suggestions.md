# Semantic suggestions

The optional model recommends existing tags by meaning. Fuzzy lookup and prefix completion stay independent of the model.

## Install and test

The local model runs inside Heddly on Linux (x86-64 and ARM64), Apple silicon Macs and 64-bit Windows. No Python is needed. On Windows, every memory mode currently runs on demand: each request loads the model and releases it when done, and `heddly semantic warmup` reports that there is nothing to warm. In the Windows picker, press Ctrl+J to find a related tag. On a desktop PC, each Windows request took about 1.8–2.1 seconds, mostly loading the model. Its development-set results matched Linux. Heddly loads Microsoft's official ONNX Runtime 1.31.0 library only when it runs the model. Ordinary searches never load it.

`heddly semantic install` needs curl and tar. It installs into the `semantic` folder beside the library: `~/.local/share/heddly/semantic` on Linux, `~/Library/Application Support/Heddly/semantic` on macOS and `%LOCALAPPDATA%\Heddly\semantic` on Windows. On Windows it uses the `curl.exe` and `tar.exe` built into Windows. `XDG_DATA_HOME` overrides all three. The installer:

- downloads the ONNX Runtime archive for this platform from Microsoft's GitHub release and verifies it against a [pinned hash](../integrations/semantic/models.json);
- downloads `tokenizer.json` from the pinned Hugging Face revision and verifies it;
- copies the full-precision ONNX export of the pinned Perplexity checkpoint from the folder you name with `--onnx`, and verifies it. The export is not published yet. It uses a Microsoft-specific `LinearAttention` operator, so keep ONNX Runtime at the pinned version unless you re-verify it. Rebuild and re-verify the export whenever the checkpoint revision changes.

On macOS, use the CLI inside the app: `Heddly.app/Contents/Helpers/heddly`.

```sh
heddly semantic install --onnx /path/to/export
heddly semantic lightweight
heddly semantic
# From a checkout, check the installed model with disposable libraries:
cargo test --release --test semantic -- --ignored --nocapture --test-threads 1
```

Press Super+Y, enter a phrase and press Ctrl+J. Enter filters by the selected tag. Esc returns to the original query. Applications can submit [explicit document excerpts](app-integration.md#semantic-recommendations). Heddly never opens a document or reads a draft for inference.

Run `heddly semantic off` to disable future requests. The profile applies to every library for this user. The model and cache remain installed. To remove them, close active requests and move the dedicated `semantic` directory out of the data directory. Leave `library.db` and its sidecars untouched.

## Latency and memory

**Super+Y → Ctrl+K → Settings** selects a provider across all libraries. The shared picker opens before recommendations finish. Keep typing, save without waiting, or press Esc. The picker leaves unfinished text alone and never stages a result automatically.

Select **0.6B memory use** in suggestion settings. The checkmark shows your current choice. The preference applies to the lightweight model across this user's libraries. For a longer tagging session, choose **Balanced**, enter `300` for five minutes and press Enter. Choose **Always ready** to keep the local model loaded throughout the session.

Enabling an embedding server unloads the local model and hides the memory controls. The saved local preference applies again when you switch back. Testing a connection alone leaves your provider unchanged. If the server goes offline, manual tagging stays available and Heddly never starts the local model as a fallback.

| Mode | When it loads | When it unloads |
| --- | --- | --- |
| On demand | Every request | As soon as the request ends |
| Balanced (default) | First request or manual warmup | Release model weights after one quiet second. Exit after 60 idle seconds by default. Choose 1–3600 seconds. Each request resets the timer. |
| Always ready | On selection and when the Omarchy picker loads at login | When you switch mode, change provider, disable suggestions or end the session |

The 0.6B installation uses about 2 GiB on disk. The first request takes about a second to load the inference libraries, tokenizer and model. **Balanced** keeps the tokenizer (which splits text into model inputs) and ONNX Runtime ready between requests. Requests within one second reuse the loaded model. Later requests reload its weights from local files until the worker exits. A one-second timeout simply exits.

In a disposable XPS test, the worker used 1,085 MiB while loaded and 117 MiB after releasing weights. With the files still cached by Linux, three subsequent CLI searches took 127–130 ms including reload. Warm searches took about 33 ms. The worker skips ONNX Runtime's weight prepacking. That keeps a reload near 120 ms instead of 700 ms, for a few milliseconds per query. These are process memory readings, including file-backed pages. The operating system may retain those pages in its disk cache. Machine load, input length and vocabulary affect this. The encoder has a 90-second deadline. Large vocabularies may need several requests to finish indexing, as completed batches are cached.

Reuse needs a private per-user folder for the worker's socket: `XDG_RUNTIME_DIR` on Linux, or the per-user `TMPDIR` on macOS. The model worker is Heddly itself (`heddly semantic-worker`), accepting requests on a private Unix socket. Without that folder, Balanced and Always ready run on demand. On demand runs the model inside the requesting process and releases it before exiting. To load the selected model before a tagging session, use `heddly semantic warmup`. This reads no library or document. The Omarchy overlay calls `heddly semantic login` automatically. On another desktop you can run that command at login. It exits without loading a model unless both lightweight and Always ready are selected. No additional startup service is installed.

To select a mode from the CLI, run one of the following.

```sh
echo '{"op":"memory","memory":{"mode":"on_demand"}}' | heddly settings
echo '{"op":"memory","memory":{"mode":"balanced","seconds":120}}' | heddly settings
echo '{"op":"memory","memory":{"mode":"always_ready"}}' | heddly settings
```

Run `HEDDLY_SEMANTIC_IDLE=1 cargo test --release --test semantic -- --ignored --nocapture --test-threads 1` to test all modes with disposable settings and the installed model, measure latency and check the default timeout. Without `HEDDLY_SEMANTIC_IDLE=1` the tests skip the two 62-second waits. They read the model from `HEDDLY_SEMANTIC_SOURCE` if set, otherwise from the install folder above.

## Use your own server

Choose **Embedding server** in suggestion settings. Enter the full OpenAI-compatible embeddings URL and the exact model ID. Use HTTPS with a trusted certificate. Plain HTTP is limited to `127.0.0.1` and `[::1]`. Use a canonical URL ending in `/embeddings` without a query, fragment or credentials. Heddly verifies certificates with the operating system's trust store. There is no discovery, redirect following, proxy setting or automatic switch to another provider.

1. For servers that distinguish roles, enable **Send query and document roles**. This adds `input_type` with `query` or `document`. Leave it off for symmetric models.
2. For bearer authentication, save a token interactively with `secret-tool store --label=Heddly heddly-endpoint https://example.org/v1/embeddings`, substituting the exact endpoint. Enable keyring access in the picker. No token goes into the profile, app requests or command arguments.
3. **Test with synthetic text only** sends a sample phrase and label. The test leaves your provider unchanged. Selecting a sharing option repeats the probe before saving.
4. **Allow tag paths and searches only** sends the full eligible vocabulary and search phrase on semantic searches. Excerpt requests return unavailable without contacting the server. **Also allow titles and document excerpts** sends those inputs on explicit app requests, including reviews launched by apps. The server may store them. This setting affects every library for the current user. App-specific switches remain independent.
5. Select a local model or turn suggestions off to replace the server configuration. This leaves the keyring entry alone. Requests already sent cannot be recalled.

The server path normalizes and compares vectors in memory and recomputes tag vectors in batches of 32. It never mixes provider results with Perplexity's SQLite cache. Scores use experimental cutoffs of 0.28 and 0.05 below the top match. Large vocabularies can hit the 20-second deadline. `cargo test --release --test semantic` runs the isolated loopback checks. It needs no model.

The picker uses `heddly settings` with one JSON object on stdin. For example, inspect settings or probe without enabling sharing.

```sh
echo '{"op":"show"}' | heddly settings
echo '{"op":"test","server":{"endpoint":"http://127.0.0.1:8080/v1/embeddings","model":"example","documents":false}}' | heddly settings
```

## Built-in CPU model

Suggestions default to off. Heddly runs [Perplexity 0.6B](https://huggingface.co/perplexity-ai/pplx-embed-v2-context-0.6b) on the CPU. It normalizes the full 1,024-dimensional vector and compares vectors by dot product. For GPU acceleration, a larger model or a different model family, use [your own embedding server](#use-your-own-server).

A previous local `large` selection is treated as off. Existing files stay in place. Choose the CPU model or explicitly configure a server to resume suggestions.

Each library gets a separate SQLite cache. Keys hash the family, width, format version, encoder role and exact tag path. The cache holds normalized tag vectors and the producing revision and runtime build. The encoder reuses only entries from the selected 0.6B revision and ONNX build. Renamed or retired paths no longer participate in ranking. Old cached vectors may remain on disk. Treat them as private data. To clear the cache while idle, remove only the hash-named `.sqlite` files inside the semantic directory.

Search encodes typed text as a query and full tag paths as documents. Excerpt suggestions reverse the roles. The encoder breaks long excerpts into non-overlapping passages of 256 tokens and uses the best score. Paths over 512 UTF-8 bytes are excluded from semantic lookup. Against the original PyTorch worker, the Rust ONNX encoder's vectors had a minimum cosine of 0.9999996 across queries, tags, Unicode and split excerpts. The development set below gave identical results. The pilot keeps search scores of at least 0.28 and within 0.05 of the best score. For excerpts it uses 0.255 and 0.025 respectively. The eight-prompt development set in `model_development_set` in [tests/semantic.rs](../tests/semantic.rs) improved from one to four top hits in five relevant examples. Gardening still missed. All three unrelated prompts returned no matches. These examples informed the cutoffs and do not measure independent accuracy. These thresholds are experimental. Scores are not probabilities.

The built-in model runs offline. Requests travel through pipes or same-user Unix sockets. The worker does not log document text, persist document vectors or change assignments. These are application-level protections. The worker runs with the same OS privileges as Heddly.
