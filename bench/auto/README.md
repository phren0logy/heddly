# Automerge benchmark

Build on Linux from this directory with `cargo build --release --locked`. Run `./run 10000` for one trial of the [common workload](../contract.md). The runner expects a default Cargo output directory.

Automerge 0.12.0 stores scalar strings in three maps in one document. A separate schema commit creates the maps. One transaction seeds them. Each peer has a fixed, distinct 16-byte actor ID. The initial snapshot uses `save`, both deltas use `save_after` from the shared heads, and each receiver calls `load_incremental`. The checks compare heads and visible values before and after duplicate delivery, then use `get_all` on the current tag field to inspect concurrent names. RSS includes the encoded snapshot and any retained allocator memory.

Recovery loads the original snapshot and replays only A's independent delta. This tests selective replay from a known checkpoint. No signatures, membership checks, persistent SQL projection, network or disk writes are measured.

After recovery timing, C renames a separate tag after observing A and B. Only that new change reaches the rebuilt peer. `dependent_visible` tests immediate visibility without B. Automerge can hold a change pending until all its dependencies arrive. A false result does not imply that the change was discarded.

## Partition probe

Build both binaries with `cargo build --release --locked --offline -j4` after fetching dependencies. The [partition workload](../partition.md) stores one complete Automerge snapshot per image. Each image contains three maps and only the records assigned to that image. The two simulated peers open the same seed with distinct actor IDs. No source file changes during the probe. Measurement includes raw file reads and decoding, and excludes saving edited images.

For example, choose a fresh temporary directory and pass its absolute path to `./partition seed 10000 16 DIR`, then `./partition probe 10000 16 DIR 1` or `./partition probe 10000 16 DIR 16`. The first probe changes one bucket and the catalogue, and the second changes all 16 buckets and the catalogue.
