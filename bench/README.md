# Reproducing the engine comparison

This directory contains disposable-data benchmarks only. Build on Linux with Rust, Cargo, Python 3, taskset and the [Fly.io build prerequisites](fly/README.md). Run from the repository root.

```sh
(cd bench/auto && cargo build --locked --release)
(cd bench/loro && cargo build --locked --release)
bench/fly/build.sh
python3 bench/compare.py /tmp/heddly-parallel.json
python3 bench/compare.py /tmp/heddly-serial.json --serial --rounds 1 --sizes 100000
```

The default lanes are CPU pairs 2,3 and 6,7 and 12,13 on Strix. Override with `--lanes 0 1 2` for three individual cores, for example. Each parallel round starts three fresh processes on distinct lanes and rotates placement between rounds. Serial mode uses the first lane for all engines. Choose a new output path for every run. Each engine wrapper takes a single item count. A short smoke run uses `--sizes 1000 --rounds 1`.

## What the numbers mean

Read the [workload](contract.md) before comparing results. The harness uses synthetic keys and scalar strings in memory, with one initial transaction and one offline transaction per writer. Ninety edits per writer represent accumulated work. The harness does not advance a clock by 90 days. Numbers include key formatting, engine operations and any lazy initialization charged to the measured step. They exclude network latency, encryption, durable disk I/O, GUI rendering and a separate SQLite search index for the document engines.

- **Snapshot** measures a complete serialized image after the initial seed. Simple repetitive strings compress particularly well. The SQLite image includes tables and indexes. The document images omit any extra SQL projection. Snapshot bytes are not disk usage after months of edits.
- **Memory** samples process RSS after encoding with one writer and the image in memory. This includes allocator retention. It measures neither idle service memory nor peak consumption across peers.
- **Load** creates a distinct writer. [Automerge](auto/README.md) and Loro load native snapshots. [Fly.io](fly/README.md) additionally imports the seed into a new database to avoid duplicating a writer ID. The separately reported Fly restart retains the same identity.
- **First exchange** sums the time to export both independent batches and import both into the opposite peers. Local offline editing is timed separately. Delta bytes count both directions before transport framing. Fly uses the harness's compact uncompressed encoding.
- **Warm rename** measures one local label update through a verified read on the peer. The report uses the median of the last 20 edits in each trial and then the median across trials. Timings below one millisecond are sensitive to scheduling.
- **Recovery** reloads the base image and applies only the accepted A batch. C's later edit is a separate probe. A hidden edit may be waiting for an unmet dependency. An immediately visible edit has not been verified for safety.
- **Pass criteria** check the conflicting fields, assignment counts, changed tokens and untouched samples. They do not compare every row or prove convergence for every possible edit order. The extra flags for name visibility and dependent edits describe behavior, not unconditional pass or fail.

Loro 1.20.0 uses scalar values in three root maps, distinct numeric peer IDs, a full snapshot and version-vector update exports. Its load touches all three maps. The first mutation or import may do deferred work. The benchmark does not attribute that cost to a particular internal algorithm.

## Partition sweep

The [partition report](../docs/partitions.md) and [experiment index](../docs/experiments.md) describe existing results. To check archived evidence without executing benchmarks, run the following from the repository root at the benchmark revision.

```sh
python3 bench/archive.py | diff - bench/results/partitions.csv
python3 bench/archive.py --serial | diff - bench/results/partitions-serial.csv
```

The verifier checks the saved harness fingerprints, run matrix, flags, timing bounds and medians. It compares outcomes with this specific run, including the winning name. The lockfiles pin Rust dependencies. The [Fly build](fly/README.md) identifies the upstream revision, build adjustments and toolchain. To reproduce **new** measurements, use the release builds above, then choose fresh output paths.

```sh
python3 bench/partitions.py /tmp/new-sweep.json
python3 bench/partitions.py /tmp/new-serial.json --serial --rounds 1 --sizes 100000 --parts 1 16 64
```

The [partition workload](partition.md) covers one monolithic control and three bucket counts. Timed processes reload immutable snapshots from a temporary directory. Temporary storage here was tmpfs. No OS cache flush occurs. S=1 includes the tags in the same image. Other layouts have a separate catalogue. Counts exclude that catalogue unless labeled images. Each probe modifies exactly 185 fields across the two peers. A warm rename is measured independently before starting fresh from the seed for the timed sync phase.

JSON median keys use item count, engine, layout and number of touched item buckets, in that order. A final zero identifies a seed. Each seed ran once and each main probe ran three times. Per-row `warm_ms` contains the 21 individual measurements. The summary reports the median of the last 20 in microseconds. The CSV repeats the seed values for convenience. Do not count them as new trials. See the [original workload](contract.md) for the different timing boundaries of the earlier experiment.

## Six-month history

See the [workload](history.md) and [results](../docs/history-benchmark.md). Verify the archived JSON, source fingerprints, batch order, checkpoint schedule, sample bounds and summaries from the repository root. The Node.js size check uses synthetic buffers and ephemeral keys. It reproduces the byte counts without rerunning the engines.

```sh
sha256sum -c bench/results/SHA256SUMS
python3 bench/history.py --verify bench/results/history.json | diff - bench/results/history.csv
node bench/envelope.mjs bench/results/history.json | diff - bench/results/envelope.csv
```

For a fresh run, first build the Fly extension above. The recorded run used Node.js 26.13.1 and the [previous engine versions and host](../docs/experiments.md#build-and-validation-record). Choose unused output names.

```sh
(cd bench/auto && cargo build --locked --release --bin history)
(cd bench/loro && cargo build --locked --release --bin history)
(cd bench/fly && g++ -O3 -Wall -Wextra -Werror -std=c++20 history.cpp -lsqlite3 -o build/history)
python3 bench/history.py /tmp/new-history.json > /tmp/new-history.csv
node bench/envelope.mjs /tmp/new-history.json > /tmp/new-envelope.csv
```

The summary pools six parallel runs separately from one serial run. Total time sums the measured phases of each observation before computing medians. Snapshot totals include serialization and reload. Reconnect totals include export and apply. Peak memory in the JSON includes the four offline replicas and instrumentation.

## Durable storage and concurrent reconnect

Read the [results](../docs/durable.md) and [adapter contract](durable.md) before running again. From the repository root, verify the checksums and regenerate the summary without starting any adapters.

```sh
sha256sum -c bench/results/SHA256SUMS
python3 bench/durable.py --verify bench/results/durable.json | diff - bench/results/durable.csv
```

For new measurements, use a disk-backed Linux checkout with Python 3, util-linux and SQLite. Build the Fly extension as described above. Use fresh output names.

```sh
(cd bench/auto && cargo build --release --locked --bin durable)
(cd bench/loro && cargo build --release --locked --bin durable)
(cd bench/fly && g++ -O3 -Wall -Wextra -Werror -Wno-unused-function -std=c++20 durable.cpp -lsqlite3 -o build/durable)
python3 bench/durable.py /tmp/new-durable.json > /tmp/new-durable.csv
```

The runner creates private temporary directories under bench on the checkout filesystem. It sends SIGKILL only to disposable writer subprocesses. It uses the standard three CPU pairs or accepts `--lanes` as above. The raw report includes every checkpoint. The CSV shows stage medians from three serial runs per engine. Compare stage 1 for the first exchange and stage 2 for the in-flight changes. The verifier checks fingerprints, matrix completeness, observed state, retry and acknowledgement flags, timing bounds and conflict outcomes. Checksums cover the archive itself.
