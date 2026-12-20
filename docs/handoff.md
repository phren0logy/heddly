# Handoff

Two pieces of work are open: the move to Open Knowledge Format (OKF) files, and semantic suggestions on the Mac and Windows.

## OKF direction: Phase B status

Updated December 19, 2026. Heddly is moving to OKF cards (Markdown files with a YAML header), shared between devices by Syncthing, with Strix merging conflicting edits. See [the OKF direction](okf-direction.md) for the design.

**Done.** Experiment 1, automatic conflict merging, passed both phases. [The results](okf-direction.md#experiment-1-results) are recorded in `21d8926`.

- Phase A ran on one host with the true common ancestor.
- Phase B ran on real machines over Tailscale: Strix, the Mac and the XPS. All three ended with byte-identical files. Clear cases merged on their own. Unclear cases went to review with every version kept.
- The scripts are in [bench/okf-merge](../bench/okf-merge/README.md). `phase-b/merge2.py` is a prototype of the merge rules, not production code.
- All test machines were cleaned up afterwards.

**Two findings to build in:**

1. **Delete versus edit depends on reconnect order.** If the deleting device reconnects first, Syncthing keeps the edited card without Heddly seeing the delete. If the editing device reconnects first, the card is deleted and the edit is left as a conflict copy. Decision: leave the second case in review as "original missing", with the copy recoverable in one step. Never restore a card automatically.
2. **Names that differ only in case break the Mac.** `case.md` and `Case.md` can coexist on Linux, but the Mac keeps one and reports a sync error. Heddly must refuse to create such a name and must report any pairs it finds.

**Not tested yet:** real sleep or network loss (Phase B simulated offline by stopping Syncthing), Windows, handing merging to another device when Strix is down, and large folders.

**Who owns what next:**

- **Production merger:** assigned to the agent that maintains the `okf-folder` branch on the XPS, where the card pilot lives. That branch is local and not pushed yet. Do not start a second implementation here.
- **Coordination:** the "Shared Tailscale sync library" thread coordinates Heddly and Dashtext. It is also running an independent synthetic acceptance suite against the merger.
- **This repository:** keep [the OKF direction](okf-direction.md) and the roadmap in step with what the pilot ships.

**Open decisions for Andy:**

- Whether to push `okf-folder`, so it can be reconciled with `main` and the roadmap.
- Experiments 2–5 in [the OKF direction](okf-direction.md#first-experiments) have not started: round trip, renaming a tag during an offline edit, a cold index on the Mac and Windows, and an email card.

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
