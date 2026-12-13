# Fly.io CR-SQLite benchmark

From this directory, run `./build.sh`, then `./run 1000` for a smoke test. The script requires Git, GNU make, GCC/G++, a C++20 compiler, the SQLite development files, libclang, Cargo and rustc. Use the system Rust binaries on Arch. If using rustup, override the extension's old toolchain file with a recent toolchain. All generated files and the dependency checkout stay in the ignored build directory.

The benchmark uses [Fly.io's 0.17.0 extension](https://github.com/superfly/cr-sqlite/tree/8e32195704ccaea8508f7d378e11dc2dc0bb3d2e) including its pinned sqlite-rs-embedded submodule. Every connection verifies extension version 170000. Tested with Arch SQLite 3.54.1, rustc 1.100.1, Clang 23.1.5 and GCC 16.2.1. The extension requires unstable Rust features, so the script sets `RUSTC_BOOTSTRAP=1` only for the build. Two toolchain fixes are applied to the disposable checkout. Remove the unused, retired `concat_idents` feature gate and update bindgen from 0.68.1 to 0.72.1 with the new callbacks constructor. The original generator produced opaque SQLite API structures here. Neither fix changes the replication algorithm.

## Reading the measurements

- The three tables use text keys and text values. SQLite runs in memory. The initial snapshot is a standalone SQLite database produced with `sqlite3_serialize`. The RSS sample includes the image and writer A. No timed operation touches user data or measures durable disk writes.
- A copied database retains its writer ID. `restart_ms` measures copying and reopening the image with that identity and checking seed values. That copy only supplies changes, never new edits. `load_ms` includes restart and importing all seed changes into a new empty replica with its own site ID. This measures initial provisioning of a new writer, not ordinary application startup. C and the recovery test also import from the initial state.
- Changes are filtered by the local site ID and that writer's previous database version. Deltas encode the complete ten-column `crsql_changes` rows in schema order. Integer fields use unsigned base-128 varints and text/blob fields use a varint byte length and raw bytes. This uncompressed encoding is specific to this fixture. The extension does not define a transport encoding. Seeding another writer streams column values directly into prepared statements.
- One scalar label has a current winner. Superseded names need separate application evidence. A new trusted edit to an unrelated key can be visible without the excluded author's history. The extension does not establish trust or validate that the new edit was independent.
- Each warm update is one transaction on A, one delta, one transaction on B and a verified read. The seed and offline edits are batched as specified in the [common workload](../contract.md).

## Partition comparison

The build script also compiles `partition.cpp` against the same extension and shared peer implementation. Use the [partition contract](../partition.md). Pass an absolute temporary directory reserved for a single combination of item count and bucket count. Each partition has its own SQLite schema, site IDs and version counters. There is no cross-database atomic transaction.

- Seeding writes the primary database images, then streams each image's changes to a second writer with a distinct identity. Both sets are persisted for reuse. Reported snapshot bytes count A only. Additional B setup, including serialization, appears under `provision_ms`.
- Each probe reopens saved images from disk as writable in-memory copies. The initial RSS sample follows release of raw file buffers. Peak RSS includes temporary buffers, SQLite's private copies and any memory retained by the allocator. Interactions never modify the seed files.
- Each touched pair uses its own pre-edit per-writer version. The harness requires the expected row count for every delta, totaling 185 changes. It checks remote assignments, both names' visible winner and duplicate application in each pair. Byte totals exclude partition routing headers. Timings include local SQLite transaction work but no durable merge writes.
- Smoke checks used 10,000 items, a single database, 16 and 64 buckets, with the first and all buckets touched. The single-image regression check used 1,000 items. See the parent benchmark report for controlled measurements.
