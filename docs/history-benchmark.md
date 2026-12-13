# Six months of tag changes

**Strix, December 13, 2026.** Routine changes stayed small. Across 11,340 batches the largest raw update was 594 bytes. Loro had the quickest warm updates and smallest six-month catch-up. Automerge had the smallest saved bucket and preserved both concurrent names in the [earlier conflict test](benchmarks.md). Keep it as the prototype if retaining both names matters. The latency results make Loro worth keeping as a comparison.

## What crossed between peers

Only synthetic tag assignments changed. Heddly [shares tag metadata](sync.md#what-a-device-knows). A file and a draft can share a tag even if neither is available on another device. Files, draft bodies, local paths and private tags stay out of sync. An engine snapshot here is a saved index of synthetic items and assignments. No user documents were read or transferred.

The [workload](../bench/history.md) models one busy bucket from a 64-bucket library of 100,000 items. It starts with 1,562 items and 7,810 assignments. One writer adds and deactivates 13 assignment tokens every simulated day. That leaves 2,340 inactive tokens after 4,680 edits. This deliberately exercises history growth even when the count of active assignments stays constant. It does not model the distribution of real edits or changes to tag names.

Each engine ran six times in parallel with the others on rotating CPU pairs and once alone. Each run contains 540 routine sends, six snapshot checks and four independent reconnects. All 21 runs passed. Each reconnect checked every changed token, the assignment count and a seed value before and after duplicate replay. The receivers did no independent writing.

## Routine updates

Each cell shows median bytes, then median and p95 milliseconds for a commit, export and verified application to a loaded peer. Each cell covers 1,080 observations across the six parallel runs. Consecutive samples share state. The p95 is the nearest rank within that pool.

| Engine | 1 edit | 5 edits | 20 edits |
| --- | ---: | ---: | ---: |
| Automerge | 113 B · 0.788 / 1.551 | 165 B · 0.912 / 1.767 | 318 B · 1.224 / 2.145 |
| Loro | 105 B · 0.010 / 0.015 | 152 B · 0.019 / 0.027 | 327 B · 0.059 / 0.078 |
| Fly.io CR-SQLite | 53 B · 0.119 / 0.233 | 157 B · 0.157 / 0.294 | 530 B · 0.306 / 0.486 |

For a single edit, the first and last 30 days differed by just 1–2 bytes in each engine. Automerge rose from 0.60 to 1.29 ms, mostly in the receiver's apply and read step. The serial check reproduced that increase (0.57 to 1.16 ms). Loro and Fly.io stayed near 0.01 and 0.12 ms respectively in the parallel runs. This test cannot isolate the impact of a larger map from that of a longer edit history.

## Reconnecting a device

Each cell gives the median raw bytes and milliseconds to export and apply all missing changes once. Peers were restored from earlier snapshots before the timer started. The first import may still incur deferred loading work. All four peers reconnect at day 180.

| Engine | 7 days | 30 days | 90 days | 180 days |
| --- | ---: | ---: | ---: | ---: |
| Automerge | 4,226 · 2.83 | 18,175 · 6.51 | 54,878 · 16.69 | 108,146 · 26.21 |
| Loro | 2,264 · 14.52 | 9,483 · 12.35 | 28,495 · 13.21 | 55,565 · 13.18 |
| Fly.io CR-SQLite | 4,806 · 1.49 | 20,621 · 4.66 | 62,178 · 12.91 | 122,467 · 22.35 |

The solo six-month times were 21.59, 11.49 and 27.97 ms respectively. The order of Fly.io and Automerge changed. Fly.io emits each affected key's latest value in this workload. The fork uses the benchmark's own row encoding. The Rust engines use their native update formats.

## Saved state and message size

| Engine | Seed → day 180 snapshot, bytes | 540 updates, raw bytes | Same updates wrapped, bytes |
| --- | ---: | ---: | ---: |
| Automerge | 24,452 → 47,436 | 108,146 | 186,986 |
| Loro | 142,732 → 218,592 | 105,243 | 184,083 |
| Fly.io CR-SQLite | 1,105,920 → 1,404,928 | 135,031 | 213,871 |

Automerge's 90-day catch-up already exceeds its final saved image. Consider a snapshot merge for long gaps only after proving it preserves unsent local work, provenance and revocation rules. The test did not perform that merge.

The separate [size probe](../bench/envelope.mjs) signed and encrypted dummy buffers matching each measured length. It verified all 11,424 round trips. A 54-byte header (version, library, writer, generation, bucket and sequence range), 64-byte Ed25519 signature, 12-byte nonce and 16-byte AES-GCM tag added 146 bytes per batch. That adds 78,840 bytes to 540 sends. A reconnect here assumes the original writer signs one combined batch. Forwarding individually signed history may cost more. This is an example encoding only. It omits receipts, gaps, key exchange, padding, network framing and transport overhead.

These are in-memory measurements on one host. They exclude durable writes, actual Tailscale traffic, user interaction and cross-bucket recovery. The [partition sweep](partitions.md) covers wider edits. The [durable reconnect test](durable.md) covers interrupted publication and additional edits while updates travel between peers.

See the [raw observations](../bench/results/history.json), [phase timings and checkpoint sizes](../bench/results/history.csv), [envelope totals](../bench/results/envelope.csv) and [reproduction instructions](../bench/README.md#six-month-history).
