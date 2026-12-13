# Experiment index

Use this index before scheduling another benchmark. All measurements below ran on Strix on December 13, 2026. They use synthetic records. Other workloads were active on the host. Treat timings as observations under variable load, including serial runs. Use correctness and measured sizes as stronger evidence. The JSON files retain individual measurements, including warm samples and validation flags.

| Question | Existing evidence | Use it for |
| --- | --- | --- |
| How do the three engines handle offline changes and recovery? | [Original results](benchmarks.md) · [18 parallel trials](../bench/results/parallel.json) · [3 serial trials](../bench/results/serial.json) | Initial load, new device setup, three peers, competing names, duplicate delivery, selective replay and a dependent edit. |
| How much does loading one bucket help? | [Partition results](partitions.md) · [parallel medians](../bench/results/partitions.csv) · [raw trials](../bench/results/partitions.json) | First open, RSS, warm renames, one, four and all affected buckets, merge time, bytes and process peak. |
| Does running engines separately change the conclusion? | [Serial measurements](../bench/results/partitions-serial.csv) · [raw trials](../bench/results/partitions-serial.json) | Sanity check on the larger dataset. A single trial cannot establish a latency distribution. |
| Do small deltas grow over six months? | [History and reconnect results](history-benchmark.md) · [summary](../bench/results/history.csv) · [raw trials](../bench/results/history.json) · [envelope sizes](../bench/results/envelope.csv) | 1, 5 and 20 edits, snapshot growth, catch-up after 7–180 days, signed and encrypted size model. |
| Do concurrent edits survive reconnection and a killed writer? | [Durable reconnect](durable.md) · [stage medians](../bench/results/durable.csv) · [raw trials](../bench/results/durable.json) | Two offline writers, six crash points, cross-bucket transactions, search rows, outgoing changes, retries and resolution. |
| How were these numbers produced? | [Reproduction guide](../bench/README.md) · [original contract](../bench/contract.md) · [partition contract](../bench/partition.md) | Build instructions, engine-specific assumptions, units and verification without rerunning the engines. |

## When a new run would answer a different question

Repeat a comparison if a dependency, storage layout, workload or hardware target changes enough to affect the decision. Preserve these results and put new measurements under a new filename with the revision and machine. Never pool the original and partitioned numbers. The original RSS includes a retained seed snapshot. Partition RSS is measured on a fresh read after the raw file buffer is released. The original exchange excludes loading, editing and validation. The partition report separates that narrower measurement from the full cycle.

Open questions include power loss, disk-full errors, incremental persistence, long-lived multi-writer history, mixed real-world access patterns and encrypted synchronization on two devices. No trial here measures picker responsiveness, actual idle memory, network latency, or laptop battery use.

## Build and validation record

- The original comparison was committed as `6d0de31`. The partition sweep uses the same Automerge 0.12.0, Loro 1.20.0 and Fly.io CR-SQLite revision `8e32195704ccaea8508f7d378e11dc2dc0bb3d2e`. The partition JSON includes SHA-256 fingerprints for harness sources, wrappers and lockfiles. Refer to [Fly.io build notes](../bench/fly/README.md) for compiler compatibility changes.
- Linux 7.3.6-17-omarchy, Rust 1.100.1, GCC 16.2.1, SQLite 3.54.1 and Clang 23.1.5. The main run used CPU pairs 2–3, 6–7 and 12–13. The serial check used 2–3.
- Each engine passed the 10,000-item partition smoke cases with one image and with 16 and 64 buckets, touching one or all buckets. The original 1,000-item recovery and replay smoke cases passed again after the shared Fly peer refactor. Rust formatting, release Clippy with warnings denied and Fly build script syntax checks passed. These development checks are separate from the timed trial counts.
- From the repository root, verify the stored artifacts with `sha256sum -c bench/results/SHA256SUMS`. The [archive verifier](../bench/archive.py) recomputes partition medians and validates the recorded observations. Use the original JSON files for the single-library results.

## Local pilot

Run `cargo test --locked` from the repository root. The first seven tests passed on Strix on December 13, 2026. These are correctness checks using disposable data. The benchmarks above use separate harnesses.

- [Store tests](../src/store/tests.rs) cover a failed projection write and retry, six concurrent local writers, competing renames, observed removals, duplicate merges, ambiguous same-name tags, rebuilding the index and restarting. A separate test encodes and decodes native Automerge sync messages between two isolated databases and checks that file locations, URLs and draft references stay local.
- [CLI tests](../tests/cli.rs) exercise all three reference kinds, Unicode matching, exact and descendant searches, renames, replacement files, permissions and rejected inputs.

These tests assume trusted synthetic replicas. They do not verify a transport, peer permissions or a private-to-shared conversion. The forced process exits in the [durability study](durable.md) tested its separate transaction wrapper.


## Desktop and application checks

Run `cargo build --locked`, `cargo test --locked` and the following from the repository root. These use disposable libraries. The optional Dashtext binary must support headless new, list and actions check commands.

```sh
PATH="$PWD/target/debug:$PATH" python3 examples/heddly_client.py
PATH="$PWD/target/debug:$PATH" python3 integrations/dashtext/check.py
python3 integrations/desktop/check.py
desktop-file-validate integrations/desktop/*.desktop
```

The [API tests](../tests/api.rs) cover namespaces, aliases, atomic add/remove, missing databases and invalid requests. The [terminal check](../integrations/desktop/check.py) uses a pseudo-terminal for a pending save, retry, concurrent external edit, cancellation and folder selection. It checks Folio details and substitutes a clipboard command and terminal launcher. Set `DASHTEXT_BIN` to a compatible executable to include real draft metadata, native suggestions and action validation. This passed against the local Dashtext debug build on December 13, 2026. The [Dashtext bridge check](../integrations/dashtext/check.py) supplies rendered action inputs and tests a simulated launcher. These checks do not drive a live compositor, app menu, graphical save dialog or Dashtext window.
