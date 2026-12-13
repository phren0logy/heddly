# Durable storage and concurrent reconnect

**Strix, December 13, 2026.** All three engines preserved independent edits across reconnect and replay. All 180 forced writer exits recovered the expected database state. Keep Automerge as the first prototype with an ordinary SQLite transaction around each publication. Its saved images were compact and its API exposed both conflicting names after restart. All engines used the same transaction wrapper, so recovery alone does not distinguish them.

**The host was shared.** Other workloads changed during testing. CPU affinity and serial trials do not control background load, filesystem contention, clock frequency or cache state. Timing ranges below describe these runs only. They cannot establish a speed ranking or a latency target.

## What changed on the two devices

Each of 30 independent simulations started with 1,000 tag names and 3,124 synthetic items in two buckets. Only tags and references were involved. No file contents or drafts crossed devices. Each peer made 90 days of independent assignments, renamed the same tag and prepared outgoing updates. A removed a known assignment while B independently added a fresh token for the same item and tag. Each made two more assignments before receiving the other's first update.

| Stage | Expected and observed outcome |
| --- | --- |
| 0. Save local state | A had 15,801 active tokens and B had 15,803. Each retained its own queued changes. |
| 1. Receive the first updates | Both had 15,982 active tokens. Each still had its own in-flight edits. Only B's new addition survived on the contested link. |
| 2. Receive the later updates | Both had the same 15,984 active tokens, including all four in-flight additions. |
| 3. Deliver both updates again | The active set stayed identical. All three engines showed `renovation`. Only Automerge also exposed `home` as a competing value. |
| 4–5. Resolve and propagate | A renamed the tag to `resolved` and removed B's addition. B received that change. Both had the same 15,983 active tokens and a single resolved name. |

The adapters read back the engine images after restart and exported every active token. An independent model checked the complete token set. The search view indexed item, tag and assignment token plus the winning label for the contested tag. The test does not establish the [specified tie-break](sync.md#offline-edits) for all writer orders, searchable aliases or automatic review of competing names. Loro and Fly.io would need explicit handling for alternatives with this model.

## Crash and retry evidence

The [runner](../bench/durable.py) created one SQLite 3.54.1 database per device on Btrfs, using WAL, synchronous FULL and a 64 KiB page cache to encourage spills. One transaction replaced the catalogue and two engine images, changed the search rows, stored outgoing messages and inserted a unique receipt for the stage. The writer sent its acknowledgement only after commit returned. Each crash point ran once at each of ten device transitions per engine.

| SIGKILL point | Cases | Nonempty WAL on restart | Recovered | Retry |
| --- | ---: | ---: | --- | --- |
| After writing catalogue | 30 | 16 | Previous | Applied |
| After first item bucket | 30 | 28 | Previous | Applied |
| After search updates | 30 | 30 | Previous | Applied |
| Immediately before commit | 30 | 30 | Previous | Applied |
| After commit, before acknowledgement | 30 | 30 | Complete new | Already applied |
| After acknowledgement | 30 | 30 | Complete new | Already applied |

There were 120 more transitions without a kill. All 300 requests were retried with the same stage ID. Each fresh connection checked SQLite integrity, a private sentinel, image bytes, indexed assignments, the label, outgoing messages and receipts. No partial state, missing acknowledged write or additional receipt appeared. The runner retained prepared requests outside the killed writer. The scenario assumes the caller can supply them again.

## Observed costs on a busy host

Medians and full ranges in milliseconds across six observations per cell (both peers in three serial runs). Each observation sums the adapter phase and SQLite transaction before taking the median. The adapter reads staged images, applies changes and serializes the three images. The transaction includes the index diff, database writes and commit. These times exclude process startup, staging outside the adapter, projection extraction, checks, connection setup, checkpoint on close and network traffic.

| Engine | First exchange | In-flight edits | Duplicate replay | First exchange images | First exchange WAL |
| --- | ---: | ---: | ---: | ---: | ---: |
| Automerge | 29.3 (27.1–32.1) | 25.6 (23.9–30.5) | 26.0 (25.6–30.2) | 51.6 KiB | 298 KiB |
| Loro | 59.4 (48.0–63.5) | 56.8 (53.8–62.0) | 12.4 (11.0–13.3) | 304.6 KiB | 668 KiB |
| Fly.io CR-SQLite | 29.3 (28.1–34.7) | 28.8 (23.4–33.7) | 26.1 (23.0–33.8) | 2,424 KiB | 3,782 KiB |

WAL size is the local file length at commit. It does not measure physical bytes written or bytes sent over the network. The harness deliberately rewrote three snapshots even for duplicate replay. Fly.io stored serialized SQLite images inside the outer SQLite database. A native design using one Fly.io database would have different costs. Before optimizing, test skipping known deliveries and saving only changed images.

## Limits

This tests process death at specified boundaries on a running OS. It does not simulate power loss, a torn write inside commit, a full disk, or hardware failure. The two peers interleave deterministic edits across a simulated exchange. They do not race two writers against the same database. The 90-day history is prepared in memory and persisted as one initial publication per peer. No claim is made about per-keystroke durability, signing, revocation or live Tailscale behavior.

[Raw trials](../bench/results/durable.json) · [Serial stage medians](../bench/results/durable.csv) · [Workload](../bench/durable.md) · [Build and verification](../bench/README.md#durable-storage-and-concurrent-reconnect)
