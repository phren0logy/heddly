# Three ways to merge offline tags

**Design review · December 13, 2026.** The [pilot decision](decisions.md#storage-decision) selects Automerge after testing Loro and Fly.io CR-SQLite. This is the API and architecture comparison. The [experiment index](experiments.md) covers both the original and partitioned benchmarks.

The deciding question is how much application logic remains after a library makes two replicas agree. Heddly needs to explain disputed edits and recover from a lost device. A consistent display alone does not prove either.

## What the user sees

Suppose two laptops rename the same tag to *home* and *renovation* while offline. One laptop also removes a quote from that tag. The other removes the original link and adds a new one. On reunion there must be one tag with both names available for review. The new link survives. A later explicit resolution ends the dispute on every device.

| Question | Automerge 0.12.0 | Loro 1.20.0 | Fly.io CR-SQLite 0.17 line |
| --- | --- | --- | --- |
| What does one label field retain for review? | Rust can read all concurrent values and their operation IDs. | A map key shows one winner. Model distinct proposals. | A column shows one winner. Store proposals in separate rows. |
| What travels between peers? | Changes since known document heads or an ordered sync conversation. | Updates from a version vector or a snapshot. | Changed cells with writer and version information. The app handles gaps and partial batches. |
| Where do searches run? | SQLite view derived from documents. | SQLite view derived from documents. | SQL directly over replicated tables and local joins. |
| What complicates recovery? | Later changes may depend on rejected history. | The same dependency issue, plus a cutoff if using shallow snapshots. | Superseded values can disappear. Preserve signed evidence separately. |
| What could justify choosing it? | Fewer custom conflict and sync rules. | Better measured resource use or simpler file exchange at equivalent correctness. | One SQL transaction and fewer projections, if this avoids duplicate bookkeeping in practice. |

### Automerge

Use a single stable tag object per ID. Store the label as an atomic scalar so two renames cannot interleave characters. [ReadDoc::get_all](https://docs.rs/automerge/0.12.0/automerge/trait.ReadDoc.html#tymethod.get_all) exposes the competing values. Apply the Heddly writer ordering to the causally current candidates. Never assume the library's default visible value matches that ordering. A resolution must observe both proposals. A third unseen rename must still surface.

[Native sync](https://docs.rs/automerge/latest/automerge/sync/index.html) assumes a reliable ordered stream. [Change export](https://docs.rs/automerge/0.12.0/automerge/struct.Automerge.html#method.get_changes) also supports a common batch path for file and live transfers. Prefer that path for the comparison. Native sync is only useful if we can verify each original author's authorization before changes become trusted. Measure document load time and memory with full history.

### Loro

[Loro maps](https://www.loro.dev/docs/tutorial/map) resolve a key by last writer using logical time. Store each proposal under its own unique ID with the earlier candidates it supersedes. Display the surviving candidates using the same rule as Automerge. Avoid concurrently creating competing child containers at one map key. Check the [Rust map API](https://docs.rs/loro/latest/loro/struct.LoroMap.html) for mergeable containers.

[Version vectors and update exports](https://docs.rs/loro/latest/loro/struct.LoroDoc.html) are a good fit for a laptop carrying a bundle between machines. Keep full history in the pilot. A [shallow snapshot](https://loro.dev/docs/tutorial/encoding) cannot import updates concurrent with its starting version. Test an offline device holding unsent changes before considering any truncation policy. A fresh snapshot alone cannot rescue those changes.

### Fly.io CR-SQLite

Evaluate [Fly.io's fork](https://github.com/superfly/cr-sqlite/tree/8e32195704), independent of the upstream release. A replicated proposal table and a separate table for links let the picker query SQL directly. The extension can simplify local transactions, especially when private location bindings join shared item IDs.

The [fork's bookkeeping rules](https://github.com/superfly/cr-sqlite#per-site-db-version-tracking) leave buffering and gap detection to the caller. An overwritten cell can disappear from an older version. A missing sequence can therefore mean either lost data or a superseded value. Keep signed application sequence numbers distinct from database versions. Require a recovery demonstration with missing and superseded cells. If immutable evidence rows and our own batch tracker already do all the merging, identify what the extension still buys before shipping it. Include a packaged extension load and migration test on each supported platform.

## Same contract, different implementations

- Give each assignment addition a distinct ID. A removal names only observed additions. Test concurrent removal and re-addition explicitly. A single boolean cannot describe that history.
- Keep private bindings out of the shared document or replicated tables. Only export approved fields. For all three, authenticate the original writer even when another paired device forwards a batch. No engine alone supplies Heddly enrollment or revocation.
- For document engines, stage an import and commit its durable bytes, search projection and receipt in one SQLite transaction. Discard or reload in-memory state after a failed commit. For Fly.io, prove an equivalent rollback even if a transaction arrives in fragments.
- Start with one shared library per test. Record any need to partition it, the memory saved and which multi-item operations lose atomicity. Use identical visible data and edit sequences across engines.

## Decision gates

1. **Correctness.** Run the [three-peer dispute](storage.md#the-experiment-that-decides-it) and [fault scenarios](scenarios.md#replication-and-failure-cases). Include a trusted C editing an unrelated tag after observing a later-revoked B edit. Preserve C's intent or queue it visibly for safe reapplication. Never silently drop C's work or reintroduce B's disputed edits. Require a deterministic result on every peer.
2. **Recovery.** Test full rebuild, missing batches, out-of-order USB transfers, long absence and previous-version restore. Distinguish a transport acknowledgement from successful application. Reject any design that can only rebuild using a still-online original device.
3. **Cost.** Use the [pilot budgets](scenarios.md#pilot-targets). Compare cold open, idle memory, incremental bytes, full-history disk size, rebuild time and packaging burden. Count retained histories and the conflict, recovery and transport rules Heddly still owns.
4. **Decision.** Prefer Automerge if it passes and removes the most custom work. Prefer Loro if its measured savings justify the proposal model. Prefer Fly.io if SQL-native storage removes more complexity than extension maintenance and provenance add. If none passes, reopen the design. Plain SQLite with signed edits is the reference model, not an automatic fallback.

Review [maintenance and release evidence](maintenance.md) again before pinning. No library or database format is selected by this document.
