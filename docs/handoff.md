# Handoff

Two pieces of work are open: the OKF notes folder with its conflict merging, and semantic suggestions on the Mac and Windows.

## OKF notes folder and conflict merging

Updated December 22, 2026. Heddly is moving to Open Knowledge Format (OKF) notes: Markdown files with a YAML header, copied between devices by Syncthing. [The OKF direction](okf-direction.md) is the design. [The OKF notes folder](okf-folder.md) describes what is built.

**Built and on `main`.** The `okf-folder` pilot landed on December 20, ending at `2be03fb`.

- `heddly okf` commands browse, search, review and add notes in a chosen folder.
- The Linux, macOS and Windows pickers have a notes mode.
- `heddly okf merge` combines Syncthing conflict copies, on one device chosen with `heddly okf merger on`. The code is in `src/okf/merge.rs`; the tests are in `tests/okf_merge.rs`.
- Heddly reads the shared `okf-index` crate, vendored under `vendor/okf-index`.

**Experiment 1, automatic conflict merging, passed.** [The results](okf-direction.md#experiment-1-results) cover three runs.

- **Phase A:** one host, given the true common ancestor.
- **Phase B:** Strix, the Mac and the XPS over Tailscale.
- **Windows leg:** Strix, the Mac and Windows.

In every run all machines ended with byte-identical files. Clear cases merged on their own; unclear cases went to review with every version kept. The prototype scripts are in [bench/okf-merge](../bench/okf-merge/README.md). They are reference material: the production merger is the Rust code above.

**What the tests found, and where the code stands:**

1. **Delete versus edit is unpredictable.** Depending on timing, the edited card either survives or is deleted with the edit kept as a conflict copy. Handled: the merger sends the second case to review as `original missing` and never restores a deleted note by itself.
2. **Names that differ only in case break the Mac and Windows.** Handled: `review` lists `case_collisions`, the merger won't merge them, and `add` never creates such a name.
3. **A file open on Windows can't be replaced.** Syncthing retries, so the update arrives about 45 seconds after the file is closed. Not yet documented in [the notes folder doc](okf-folder.md); add it to its Limits.

**Gaps:**

- **Two docs disagree.** [The OKF direction](okf-direction.md) says people edit tags in place and Strix merges. [The notes folder doc](okf-folder.md) says Heddly never edits existing notes, and lists changing tags as undecided. The [roadmap](roadmap.md) has two direction notes at the top. Reconcile all three around what shipped.
- **Windows hasn't run the real code.** The notes mode in the Windows picker has only been compiled; run `integrations/windows/check.ps1` there. The macOS and Windows builds have not been tested with Syncthing.
- **Not tested:** real sleep or network loss (the experiments stopped Syncthing instead), failover when the merging device is off (there is none: copies wait), and large folders.

**Who owns what:**

- **Merger and notes folder code:** the agent that maintains the notes folder pilot. Don't start a second implementation.
- **Coordination with Dashtext, and independent acceptance tests:** the "Shared Tailscale sync library" thread.

**Pilot Syncthing installs.** The earlier Syncthing pilots (`syncup-pilot` on Strix, `OKF-Pilot-Syncthing` on the Mac, and the XPS one) were stopped and their autostart turned off on December 21. Their files and pairing data were kept. beefmarchy was offline and still needs the same. Delete the kept data only once nothing still needs it.

**Decisions for Andy:**

- The three questions under "Not yet decided" in [the notes folder doc](okf-folder.md): changing tags on existing notes, links into the existing library, and handing notes to another person or agent.
- When to run experiments 2–5 in [the OKF direction](okf-direction.md#first-experiments): round trip, renaming a tag during an offline edit, a cold index on the Mac and Windows, and an email card.

**Rules for any further experiments:**

- Use synthetic data in disposable folders only.
- Keep test Syncthing instances separate from any other Syncthing setup.
- Lock each instance's network settings in its config file before its first start.
- Keep Tailscale addresses out of this public repository.

## Semantic suggestions on Mac and Windows

Updated December 14, 2026. "Semantic suggestions" means Ctrl+J: Heddly asks a model for an existing tag that is related by meaning to the search text. See [semantic suggestions](semantic-suggestions.md) for how it works today.

As of `d23baaa`, the local model runs on Linux, Apple silicon Macs and 64-bit Windows. Three gaps remain. Do them in this order.

### 1. Add Ctrl+J to the Mac panel

**Gap.** The Heddly CLI on a Mac can run the model, but the [Mac panel](../integrations/macos/README.md) has no key for it. `handle(_:)` in [main.swift](../integrations/macos/main.swift) handles Command shortcuts, arrows, Tab, Delete and Return, and nothing else.

**Approach.** Copy the Windows picker. It is the smallest working version:

- `Lookup()` in [Picker.cs](../integrations/windows/Picker.cs) handles the key, status text and stale replies.
- `Worker.Recommend` in [Worker.cs](../integrations/windows/Worker.cs) runs one request.

Steps:

1. Run each request in its own `heddly api` process, never through the panel's ordered `desktop` worker stream. A slow model must never delay fuzzy results or a pending save. Send `{"version":2,"op":"recommend","query":TEXT,"limit":1}` and stop the process after 30 seconds.
2. Ignore the reply if the query changed or the panel closed. Windows compares a `revision` counter for this.
3. Put the top result in `suggestions`, so the existing Tab key pins it as a filter. Do not stage a tag automatically.
4. Skip the request while editing, when the field is empty, or when the text is over 512 bytes.
5. Show plain status text for "finding", "unavailable" (with the command that turns the model on), "none found" and errors.

**Decide first: which key.** Control+J is the same physical key as on Linux and Windows. Command+J would feel more natural on a Mac. Recommendation: use **Control+J**, so the docs can name one key everywhere. `handle(_:)` currently returns early for any modifier except Command, so allow Control+J explicitly.

**Done when:**
- `integrations/macos/check.sh` covers: a reply, no reply, model off, a stale reply after the user keeps typing, and Tab after a reply.
- The [Mac README](../integrations/macos/README.md) and [semantic suggestions](semantic-suggestions.md) mention the key.
- Someone has tried it on a real Mac with the model installed.

### 2. Decide whether Windows needs a warm mode

**Gap.** On Windows, every memory mode runs on demand. Each Ctrl+J loads the model and releases it, which takes about 1.8–2.1 seconds. On Linux and macOS, Balanced mode keeps the model or its runtime loaded in a background worker, so a repeat request takes about 33–130 ms.

**Why it is missing.** The background worker (`heddly semantic-worker`) talks over a private Unix socket. See `warm_socket` and `worker` in [semantic.rs](../src/semantic.rs). Windows needs a different private channel. The natural choice is a named pipe that only the current user can open.

**Recommendation: measure before building.** Two seconds may be acceptable for an occasional key press. A named-pipe worker means new security-sensitive code: the pipe must reject other users, and a rebuilt binary must never reuse an old worker (the Unix code hashes the executable path, size and modification time for this). Build it only if pilot users press Ctrl+J often enough that the wait bothers them.

If you build it:
- Keep the Unix request format and locking unchanged so both platforms share one code path above the transport.
- Restrict the pipe to the current user's security identifier.
- Remove the Windows branch in `configure` that makes `heddly semantic warmup` refuse.
- Update the Windows sentence in [semantic suggestions](semantic-suggestions.md) and the [roadmap](roadmap.md#windows-pilot).

**Done when:** Balanced and Always ready modes pass the ignored tests in [tests/semantic.rs](../tests/semantic.rs) on Windows, and a repeat request is well under one second.

### 3. Embedding servers on Windows

**Gap.** On Windows, `encode_server` in [semantic.rs](../src/semantic.rs) always fails with "Embedding providers unavailable on Windows". The docs do not say this. A Windows user who picks their own embedding server gets an error instead.

**Steps.**
1. Now: add one sentence to [semantic suggestions](semantic-suggestions.md#use-your-own-server) saying Windows supports only the local model.
2. Later: the Unix version is a file lock around `crate::provider::rank`. Lock files now work on Windows (`834b163`), so this may only need the `cfg(unix)` gate removed. Test it against the fixture in `integrations/omarchy/embeddings-fixture.py` before claiming support.

### Out of scope

Do not add another inference backend, vector database or background service. The [roadmap](roadmap.md) rules these out for the 0.11 pilot.
