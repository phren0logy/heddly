# Should Heddly use a distributed SQLite fork?

**Decision.** Use [Automerge with local SQLite](decisions.md#storage-decision). The comparison below records the alternatives considered before the [experiments](experiments.md).

## Three separate jobs

1. **Save locally.** SQLite commits a change and updates the search results atomically. A laptop can save with every other device asleep.
2. **Exchange changes.** Paired devices send missing changes over Tailscale or carry encrypted bundles. Neither transport decides which edits survive.
3. **Merge meaningfully.** Heddly defines what a rename, removal, archive and restore mean. A database can implement parts of those rules. Agreement on one final row is insufficient if the user needs to review the alternative.

## What the alternatives buy

| Approach | What it gives us | Decision |
| --- | --- | --- |
| Ordinary SQLite and signed edits | A durable transaction for history, search and receipt tracking. [SQLite Session](https://sqlite.org/sessionintro.html) can capture row changes and invoke conflict callbacks. | Baseline. Use explicit tag edits so intent survives replay. We own convergence, replay and history growth. |
| [CR-SQLite](https://github.com/vlcn-io/cr-sqlite) | A SQLite extension that exchanges changes through `crsql_changes` and merges independent writes. We choose the transport. | Reserve option. Require an active distribution path and a recovery demonstration. |
| [Fly.io CR-SQLite](https://github.com/superfly/cr-sqlite) | A divergent extension used by Corrosion. It tracks versions per writer. | SQL-native finalist. Requires application-level buffering, gap detection and a migration plan. |
| [Corrosion](https://github.com/superfly/corrosion) | CR-SQLite with gossip and a peer network built for distributed service discovery. | Revisit if we need continuous cluster propagation. It adds a second networking design alongside our offline bundle path. |
| [libSQL](https://github.com/tursodatabase/libsql) embedded replicas | A SQLite fork. [Default writes go to a remote primary](https://docs.turso.tech/features/embedded-replicas/introduction). | A poor match for two disconnected writers. Reconsider if a primary becomes acceptable. |
| [Turso Sync](https://docs.turso.tech/sync/usage) | Offline local writes with push and pull against a sync endpoint. Turso Database is a separate SQLite-compatible engine. | Useful for a hosted product. The documented remote workflow does not demonstrate equal peers exchanging changes via USB. |
| [SQLite Sync](https://github.com/sqliteai/sqlite-sync) | An extension with automatic merges and documented SQLite Cloud, PostgreSQL and Supabase backends. | Revisit if a supported peer-only exchange covers the same recovery tests. Custom networking alone does not prove this. |
| [rqlite](https://rqlite.io/docs/faq/) | Strong consistency through a leader and majority agreement. | Ruled out. An isolated minority must still be able to save. |
| [Automerge](https://automerge.org/docs/reference/documents/conflicts/) with SQLite | A separate merge engine that exposes competing values. SQLite provides local search. | First library to evaluate. Measure the cost of projecting changes into SQL and preserving trusted device history. |
| [Loro](https://loro.dev/docs/tutorial/encoding) with SQLite | A Rust merge engine with incremental updates and snapshots. | Compare offline bundle size, history recovery and the work needed to retain competing names. |

## The experiment that decides it

Use a shared tag called *house*. Both devices have seen its assignment to a quote. Disconnect them.

- A renames the tag *home* and removes it from the quote.
- B renames it *renovation*, removes the original assignment and explicitly adds it again.
- C receives B's signed changes, forwards them to A, then goes offline. A later receives the same edits from B in reverse batch order.

Every device must show one tag identity, the same display name and a reviewable alternative. B's new assignment survives because A never saw that addition. A subsequent removal after reconciliation clears it everywhere. Rebuilding from accepted history must produce the same answer. Repeat with B revoked at the common pre-edit boundary. B's disputed rename and assignment changes must be excluded from the active view and available for review.

For the baseline, record each addition separately, retain which additions a removal observed and store competing rename operations until resolved. For CR-SQLite, test distinct addition IDs and explicit rename candidates before relying on any built-in merge policy. A single mutable membership flag loses the distinction between a new addition and a stale copy. For Automerge and Loro, check that conflict resolution and restoration keep the same evidence and that rejecting one writer does not silently discard unrelated edits.

**Switch criteria.** First pass every [acceptance scenario](scenarios.md), including recovery and data isolation. Then compare application-owned merge rules, duplicate histories, package dependencies, upgrade and rollback effort, memory, disk growth and transferred bytes. Adopt an alternative if it removes meaningful correctness work and meets the pilot budgets. If it still needs the full custom merge path plus its own replication history, reassess the baseline before starting another prototype. If none pass, stop before using personal data.
