# Loro 1.20.0 benchmarks

From this directory, build both executables with `cargo build --release --locked`. The [single-document harness](../contract.md) runs with `./run 10000`. The [partitioned harness](../partition.md) uses a disposable directory for each library layout.

```sh
dir=$(mktemp -d)
./partition seed 10000 16 "$dir"
./partition probe 10000 16 "$dir" 1
./partition probe 10000 16 "$dir" 16
```

Each image is a full Loro snapshot with three root maps. Both writers independently read the same seed file with distinct peer IDs. A probe never overwrites the seed. The opening measurement touches three keys and samples resident memory before discarding the first bucket. Warm renames touch only the catalogue. Offline sync opens a fresh pair of documents per affected image and exchanges updates from the shared version vector. Compare complete sync times because decoding, first reads, edits and cleanup can incur different costs. No on-disk updates, network calls or SQLite projections occur inside this probe.

## Validation on Strix

Formatting and release Clippy passed. Smoke tests with 10,000 items used one, 16 and 64 buckets. Both the single-bucket and all-bucket edit patterns passed convergence, membership, assignment-count and duplicate-delivery checks. Loro reported *renovation* as the visible name in all five probes. Iterating the current map did not expose the other rename. This check does not attempt historical retrieval.

The original single-document harness separately tests three replicas, selective reconstruction and the visibility of a dependent change. See the [earlier findings](../../docs/benchmarks.md). The partition probe uses two writers and does not rerun the recovery scenario.
