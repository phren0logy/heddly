# Offline tag benchmarks on Strix

**December 13, 2026.** Start the next design experiment with Automerge. It was the only engine to expose both conflicting names directly and it had the smallest measured memory footprint. Keep Fly.io in consideration if large exchanges are frequent. Loro's steady-state speed merits a second look with smaller documents.

The [partition sweep](partitions.md) follows up on memory and loading costs. Use its own one-image control for comparison.

## Measurements

Three fresh processes per engine and size ran in rotating CPU pairs on an AMD Ryzen AI Max+ 395 under Linux. The three engines ran concurrently on a working desktop. Values below are medians, not latency guarantees. The large case used 100,000 synthetic items, 1,000 tags and 500,000 assignments. A and B made 185 offline writes in two batches, including 90 new assignments each. C merged in reverse order. No network, personal data or desktop UI was involved.

| 100,000 items | Automerge 0.12.0 | Loro 1.20.0 | Fly.io CR-SQLite 0.17.0 |
| --- | ---: | ---: | ---: |
| Initial seed | 6.40 s | 0.82 s | 3.93 s |
| 10,000 exact lookups | 66.3 ms | 24.7 ms | 36.6 ms |
| Snapshot encoding | 205 ms | 691 ms | 20.6 ms |
| Snapshot size | 1.43 MiB | 10.08 MiB | 66.75 MiB |
| RSS including snapshot | 72.0 MiB | 264.1 MiB | 152.8 MiB |
| Create new writable peer | 431 ms | 750 ms | 7,555 ms |
| Both local offline batches | 3.88 ms | 1,417 ms | 4.73 ms |
| Export and apply both batches | 165 ms | 1,100 ms | 6.85 ms |
| Combined delta | 2,445 B | 2,787 B | 8,656 B |
| Duplicate imports | 0.08 ms | 0.15 ms | 1.32 ms |
| Rebuild without B's edits | 499 ms | 2,016 ms | 7,068 ms |
| Warm one-way rename | 267 µs | 10.6 µs | 211 µs |
| Warm rename delta | 118 B | 101 B | 46 B |

| 10,000 items | Automerge | Loro | Fly.io |
| --- | ---: | ---: | ---: |
| RSS including snapshot | 13.1 MiB | 36.1 MiB | 20.7 MiB |
| Export and apply both batches | 20.9 ms | 91.2 ms | 4.84 ms |
| Warm one-way rename | 275 µs | 10.3 µs | 197 µs |

A serial run at 100,000 items preserved the same winners. The first exchange took 152.5 ms for Automerge, 981.0 ms for Loro and 4.76 ms for Fly.io. Warm renames took 220, 13.3 and 85.5 µs respectively. Treat the small timing differences as workload-specific.

The same change batch cost substantially more in the larger document for both Rust libraries. Fly.io's exchange grew less, but its initial peer setup streamed every record to get a new writer identity. Opening an existing Fly identity from the in-memory image took 20.9 ms. Do not interpret 7.55 seconds as app startup.

## What each engine demonstrated

- **Automerge** returned both *home* and *renovation* from the same field. It had the smallest initial image and fastest selective rebuild. Initial seeding took longest. A later trusted edit was not immediately visible after excluding history.
- **Loro** seeded fastest and handled repeated renames quickly. The first offline edits and imports were much slower than subsequent renames. RSS was highest. The current scalar showed only the winning name. An application needing both should store separate proposals.
- **Fly.io** exchanged the first batches fastest and used the smallest single-edit payload. Its complete uncompressed database image was largest. It exposed one current name. Building this revision on Strix required [two tooling changes](../bench/fly/README.md). Its compact delta encoder belongs to this harness.

Every run agreed on *renovation*, kept the fresh assignment, handled duplicates and rebuilt the checked state with only A's edits. The harness models removal with distinct assignment tokens. These results do not establish every engine's default set semantics.

C then changed an unrelated tag after seeing both writers. We sent only C's new change to a peer rebuilt without B. Fly.io exposed it immediately. Automerge and Loro did not. The missing dependency may be required for correct replay. A real recovery flow must preserve the trusted edit for review without restoring B's disputed edits. None of these probes validates authentication or revocation.

## Limits

All engines were in memory. RSS includes a serialized image and allocator retention. It does not measure idle service memory. The document libraries did not maintain an additional SQLite search view. Fly's database already includes indexes. No engine was tested with disk durability, realistic filenames, sustained history growth, encryption, actual Tailscale traffic or an XPS battery workload. Before selecting a format, repeat with partitioned libraries, equivalent conflict history, durable search projections and abrupt process termination.

See the [reproduction guide](../bench/README.md), [workload](../bench/contract.md), [parallel trials](../bench/results/parallel.json) and [serial check](../bench/results/serial.json).
