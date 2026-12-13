# Partitioned tag benchmarks on Strix

**December 13, 2026.** Use **16 item buckets and one shared tag catalogue** as the next Automerge prototype. This is a working default for a mixed workload. The 64-bucket option is attractive for larger libraries with localized edits. Fly.io led the large-library sync timings. Automerge retained both competing names directly, while Loro and Fly.io exposed only the winner.

## Method

The [experiment index](experiments.md) links the raw data, CSV summaries, verification commands and earlier comparison. Use the new one-image rows here as the control. These runs start with saved images. The earlier [three-peer experiment](benchmarks.md) included fresh provisioning and measured memory at a different point.

The main run used 24 initial datasets and 162 fresh probe processes. Three engine processes ran in parallel on separate CPU pairs. Each combination of engine, library size, layout and number of affected buckets ran three times with rotating CPU placement. The host was a working AMD Ryzen AI Max+ 395 desktop running Omarchy. Read the [contract](../bench/partition.md) for the exact synthetic keys.

- Each item has five tag assignments. One image holds everything in the control. Split layouts keep 1,000 tag names in one catalogue. Item IDs use contiguous ranges. The last bucket takes the remainder.
- A and B edit offline. They rename the same tag, remove the same link and B adds it again with a fresh token. Each creates 90 further assignments. Every pattern applies the same 185 writes, spread across one, four or all item buckets. The catalogue also changes.
- Each probe opens the catalogue and first bucket, reads three values and samples resident memory. It tests 21 tag renames separately. It then reloads untouched starting images for the offline test, processing one pair at a time. No changes are written back.
- Timings include file reads from tmpfs. A fresh process does not imply a cold disk cache. Results include library-specific deferred work. The complete cycle is the most useful comparison for this layout.

## Results

Values are medians except **Image**, which is one writer's total seed size measured once. **Open** and **RSS** use the one-bucket probes. **Peak** is the median process high-water mark for all-bucket probes, including both peers and temporary buffers. **One**, **Four** and **All** time loading, editing, exchanging, checking, replaying and releasing the affected pairs. **All KiB** counts the two offline deltas across all buckets, before routing or encryption. Identical columns at one or four buckets refer to the same trials.

### 100,000 items

| Engine | Parts | Open ms | RSS MiB | Peak MiB | One ms | Four ms | All ms | All KiB | Image MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Automerge | 1 | 427.1 | 35.3 | 203.1 | 991.4 | — | 991.4 | 2.39 | 1.43 |
| Automerge | 4 | 96.7 | 12.3 | 53.8 | 244.7 | 601.5 | 601.5 | 3.60 | 1.33 |
| Automerge | 16 | 22.5 | 6.7 | 16.9 | 50.8 | 151.9 | 531.9 | 6.16 | 1.32 |
| Automerge | 64 | 7.6 | 5.2 | 7.8 | 18.4 | 44.4 | 516.0 | 15.84 | 1.37 |
| Loro | 1 | 721.3 | 134.5 | 670.8 | 6726.3 | — | 6726.3 | 2.72 | 10.08 |
| Loro | 4 | 107.6 | 38.2 | 174.9 | 1223.2 | 4394.1 | 4394.1 | 3.82 | 9.79 |
| Loro | 16 | 15.7 | 14.1 | 49.9 | 180.3 | 788.5 | 3076.0 | 6.16 | 9.27 |
| Loro | 64 | 3.9 | 8.1 | 17.5 | 42.8 | 136.2 | 2165.0 | 14.67 | 8.76 |
| Fly.io | 1 | 56.5 | 73.1 | 207.2 | 124.6 | — | 124.6 | 8.45 | 66.75 |
| Fly.io | 4 | 13.9 | 23.1 | 88.8 | 49.3 | 134.1 | 134.1 | 10.46 | 66.91 |
| Fly.io | 16 | 4.1 | 10.7 | 19.7 | 17.0 | 33.2 | 116.8 | 10.56 | 65.84 |
| Fly.io | 64 | 2.3 | 7.9 | 10.5 | 10.6 | 18.5 | 190.1 | 10.58 | 71.23 |

### 10,000 items

| Engine | Parts | Open ms | RSS MiB | Peak MiB | One ms | Four ms | All ms | All KiB | Image MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Automerge | 1 | 33.1 | 7.7 | 24.3 | 88.1 | — | 88.1 | 2.39 | 0.14 |
| Automerge | 4 | 10.3 | 5.8 | 9.6 | 29.5 | 56.0 | 56.0 | 3.46 | 0.14 |
| Automerge | 16 | 3.3 | 5.1 | 5.9 | 13.0 | 24.3 | 57.1 | 5.96 | 0.14 |
| Automerge | 64 | 1.6 | 5.0 | 5.0 | 9.2 | 10.3 | 76.3 | 15.67 | 0.14 |
| Loro | 1 | 22.4 | 18.9 | 76.7 | 328.9 | — | 328.9 | 2.72 | 0.95 |
| Loro | 4 | 4.2 | 9.4 | 24.0 | 49.0 | 196.2 | 196.2 | 3.68 | 0.89 |
| Loro | 16 | 1.8 | 7.0 | 10.6 | 11.3 | 33.7 | 144.7 | 5.93 | 0.90 |
| Loro | 64 | 1.0 | 6.3 | 7.5 | 5.0 | 11.3 | 124.6 | 14.43 | 0.91 |
| Fly.io | 1 | 5.5 | 12.8 | 44.9 | 19.4 | — | 19.4 | 8.45 | 6.40 |
| Fly.io | 4 | 2.5 | 8.4 | 15.6 | 11.1 | 28.4 | 28.4 | 10.33 | 6.74 |
| Fly.io | 16 | 1.7 | 7.3 | 9.0 | 9.1 | 15.9 | 38.2 | 10.39 | 8.24 |
| Fly.io | 64 | 1.3 | 7.0 | 7.8 | 7.4 | 19.7 | 115.6 | 10.41 | 13.20 |

## Small, frequent changes

At 100,000 items, the 185 writes touching one item bucket produced nearly identical Automerge deltas with 16 and 64 buckets (2,654 and 2,652 bytes). Loading the two peers took 39.0 and 10.9 ms respectively. With four affected buckets the deltas were still only 3,637 and 3,541 bytes. If edits usually touch a handful of items, favor 64 buckets for large libraries and transfer only changed buckets in one batch. Keep 16 as the mixed-workload baseline. The extra 9.68 KiB for a change across every bucket matters less than how many images have to be opened.

The test varies where writes land and keeps the write count fixed. It cannot predict growth over time. The [six-month follow-up](history-benchmark.md) covers 1, 5 and 20 edits, recent and long-offline peers, snapshot growth and an example encrypted envelope.

## Serial check

The [serial run](../bench/results/partitions-serial.csv) used nine seeds and 21 probes at 100,000 items. All checks passed. Moving from 16 to 64 buckets reduced one-bucket cycles for Automerge (64.3 to 17.2 ms), Loro (277.9 to 37.1 ms) and Fly.io (15.1 to 10.0 ms). Fly.io still led broad sync and still slowed down with 64 buckets. Broad Loro sync at 64 buckets took 1.26 seconds alone versus 2.17 seconds in parallel. Treat the timings as host-dependent. The serial check has one sample per case.

## What changes with the workload

**Automerge 0.12.0.** At 100,000 items, 16 buckets cut first-open memory by 81% and made a localized cycle about 19.5 times faster. Going from 16 to 64 reduced localized time from 50.8 to 18.4 ms, but the all-bucket delta grew from 6.16 to 15.84 KiB. All-bucket time changed little at 100,000 and worsened at 10,000. The test does not justify a universal 64-bucket default.

**Loro 1.20.0.** The largest relative gain came from splitting its large document. With 64 buckets the peak for the all-bucket probe fell from 671 to 17.5 MiB. The initial read is fast, but a broad sync still takes over two seconds on the larger dataset. Measure real edit locality before selecting it for latency-sensitive background work.

**Fly.io CR-SQLite 0.17.0.** At 100,000 items the 16-bucket layout finished the broad cycle in 117 ms. With 64 buckets, the localized cycle fell to 10.6 ms but broad work rose to 190 ms. At 10,000 items, 64 databases plus the catalogue more than doubled the initial size versus a single database. A database per small bucket carries overhead.

## Limits and next decision

All measured pairs must agree on the visible name and changed links before and after duplicate delivery. We tested two writable replicas in memory. A per-image pass does not prove atomic updates across images. The [previous recovery results](benchmarks.md) apply to a single library only. No authentication, actual device revocation or network traffic was tested.

The [durable reconnect test](durable.md) exercises a persistent search view and interruptions across the catalogue and two buckets. Measure the distribution of touched buckets, including a skewed popular tag. A uniformly scattered workload may approach the broad case. An open-engine RSS sample under 20 MiB cannot establish the idle memory of a complete service.
