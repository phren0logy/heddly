# Why this design

Fable 5.2 and Astra 6.3 received the same brief independently, without access to each other's work. Read the separate summaries from [Fable](research/fable.md) and [Astra](research/astra.md). This document records the synthesis. Agreement is useful evidence of fit, not a correctness proof.

## How the ideas fit together

| Question | Fable | Astra | Proposed choice and reason |
| --- | --- | --- | --- |
| How does sync start? | Encrypted folder first | Direct peers plus bundles | Use Astra's direct peer approach over Tailscale and Fable's encrypted bundles for Taildrop, folders and USB. Both are first-release features. |
| What makes the picker useful? | Tag the focused thing, errands | Show target, availability, broken links | Accept an explicit target and show it. Astra's missing-link view makes remote references honest. |
| How do files travel? | Write a file ID in metadata | Local bindings and suggested matches | Start with bindings. File metadata can disappear or be copied to a different file. |
| How do links travel? | Strip fragments and trackers | Keep the exact URL | Preserve meaningful anchors and query strings. Preview any disclosure or cleanup. |
| How do names collide? | Merge matching names | Combine results and ask | Keep IDs separate. Two independent projects can be called “work”. |
| What happens after deletion? | A new add revives the tag | Hide and retain history | Archive and surface unseen edits for review. Avoid silent resurrection and silent loss. |
| Who can remove a device? | Any peer, with recovery override | Owner authority | One owner reduces conflicting revocations. It makes recovery material important. |
| What comes later? | Timed tagging, device errands | Basket and working sets | Prefer explicit group actions. Automatic capture risks classifying private material. |

Both proposed a signed history and a rebuildable SQLite search index. Both favor stable IDs, removals limited to observed additions and a small portable core. We retain those semantics without assuming a homegrown replication engine will be safe or cheaper.

## Storage decision

Use **Automerge 0.12.0 for mergeable history and SQLite for durable local storage and search**. Automerge preserved both competing names after restart in the [reconnect test](durable.md) and kept the saved images compact. All three candidates recovered correctly under the same SQLite wrapper. Host load varied during the [experiments](experiments.md), so the choice does not depend on a speed ranking.

The local pilot uses one catalogue and 16 item documents. The first byte of a random item UUID modulo 16 selects the bucket. This keeps routing stable as the library grows. The [partition benchmark](partitions.md) used contiguous ranges instead. Treat 16 as a starting point. Changing this count later requires a migration.

Each addition gets its own token. Removing a tag deletes only tokens visible to that writer. Renames retain the tag ID. The index includes old and concurrent names and displays Automerge's visible value. The pilot does not yet enforce the proposed writer-ID tie-break or offer a conflict review interface.

Each write takes a SQLite immediate transaction before loading the latest documents. It saves changed snapshots and refreshes the matching index rows before committing with WAL and synchronous FULL. File locations, URL strings and draft references live in a separate local bindings table. The [schema](../src/schema.sql) and [store](../src/store.rs) implement only the local pilot.

All current pilot data is private, including tag names. The test harness treats disposable documents as two replicas and exercises native Automerge sync messages. Never send an existing private document wholesale when adding device sync. Create a separate shared history with explicit consent. Authentication, signed edits, encrypted transfer, durable outgoing messages, receipts, revocation and recovery still need implementation and review.

## Pilot sequence

**Local pilot.** Use shared desktop actions and a writable local API first. Optional Dashtext actions can edit Heddly associations directly. Keep draft contents and native tags under Dashtext control. Test local export and recovery. Keep publishing disabled. Confirm that cross-app retrieval is valuable.

**Two-device pilot.** Pair Strix and the XPS only with owner consent. Start with synthetic records, then try a small chosen library. Exercise automatic sync over Tailscale, manual Taildrop and USB transfers, disconnected edits, loss and rejoin. Test three-way delivery in simulation even if only two machines are available.

**Release decision.** Require the [acceptance scenarios](scenarios.md), reviewed security design, successful restore and a two-week usability trial. Check that a user can complete setup without a shared folder and that the offline path works without Tailscale. No release, installation or network access is authorized by this plan.

## Decisions for the owner

The draft assumes one trusted person, a separate Heddly vocabulary, per-item sharing and optional Tailscale access. The choices most likely to change the architecture are whether a tag must immediately appear in its source app and whether shared references should expose useful labels automatically. Until reviewed, the conservative defaults in the product proposal apply.
