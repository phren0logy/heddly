# Sync dependency review · December 13, 2026

**Decision pending.** Upstream CR-SQLite is still receiving changes, but its release cadence and the split between upstream and Fly.io make it a risky default for a new personal library. The [finalist review](finalists.md) compares two Rust libraries and Fly.io’s distinct fork against a SQLite reference model.

## Evidence

The window covers June 16 through December 12, 2026, inclusive, UTC. Counts use the GitHub [commits API](https://docs.github.com/en/rest/commits/commits#list-commits) on each default branch. Count non-merge commits and distinct linked author accounts, excluding logins ending in `[bot]`. Merged pull requests use GitHub's repository-wide merge date search. These numbers include documentation, tooling and language bindings. They indicate activity, not support guarantees or the number of people qualified to maintain the core.

| Project and recent merges | Non-merge commits | Authors | Merged PRs | Release evidence |
| --- | ---: | ---: | ---: | --- |
| [CR-SQLite upstream](https://github.com/vlcn-io/cr-sqlite/pulls?q=is%3Apr+merged%3A2026-06-16..2026-12-12) | 5 | 2 | 5 | [Latest GitHub release 0.16.3](https://github.com/vlcn-io/cr-sqlite/releases/tag/v0.16.3), Jan 17, 2024 |
| [Fly.io CR-SQLite](https://github.com/superfly/cr-sqlite/pulls?q=is%3Apr+merged%3A2026-06-16..2026-12-12) | 4 | 2 | 5 | [README identifies 0.17.0](https://github.com/superfly/cr-sqlite/tree/8e32195704). Test prebuilds do not establish a stable release channel. |
| [SQLite Sync](https://github.com/sqliteai/sqlite-sync/pulls?q=is%3Apr+merged%3A2026-06-16..2026-12-12) | 65 | 3 | 36 | [1.2.4](https://github.com/sqliteai/sqlite-sync/releases/tag/1.2.4), Nov 24, 2026 |
| [Automerge](https://github.com/automerge/automerge/pulls?q=is%3Apr+merged%3A2026-06-16..2026-12-12) | 252 | 10 | 106 | [Rust 0.12.0](https://docs.rs/automerge/0.12.0/automerge/), Sep 16, 2026 |
| [Loro](https://github.com/loro-dev/loro/pulls?q=is%3Apr+merged%3A2026-06-16..2026-12-12) | 234 | 30 | 239 | [Rust 1.20.0](https://docs.rs/loro/1.20.0/loro/), Dec 4, 2026 |
| [rusqlite](https://github.com/rusqlite/rusqlite/pulls?q=is%3Apr+merged%3A2026-06-16..2026-12-12) | 116 | 11 | 97 | [Rust 0.44.0](https://docs.rs/rusqlite/0.44.0/rusqlite/), Dec 10, 2026 |

Rust package dates come from the [Automerge](https://index.crates.io/au/to/automerge), [Loro](https://index.crates.io/lo/ro/loro) and [rusqlite](https://index.crates.io/ru/sq/rusqlite) registry records. These are observations, not version pins.

## How much support would we inherit?

**Upstream CR-SQLite.** The [five recent changes](https://github.com/vlcn-io/cr-sqlite/commits/43ab94cac5/) covered Android, iOS, macOS and Windows builds. They show platform upkeep but little evidence of current merge-engine development. Check the exact files and distribution terms before packaging given the [open licensing question](https://github.com/vlcn-io/cr-sqlite/issues/469).

**Fly.io.** [Corrosion](https://github.com/superfly/corrosion) is a real downstream user of [Fly's fork](https://github.com/superfly/cr-sqlite#relationship-to-upstream). The fork has recent [transaction bookkeeping](https://github.com/superfly/cr-sqlite/commit/8e32195704) and [connection refresh](https://github.com/superfly/cr-sqlite/commit/64077d9) fixes. It requires migration from earlier formats. Applications handle sequence gaps and partial transactions. Superseded changes can disappear from its history-free representation. That complicates proofs of what a revoked peer contributed. Treat it as a distinct dependency, not evidence that upstream users get these fixes.

**Automerge.** The [project names two full-time maintainers](https://github.com/automerge/automerge#status). Its Rust core and [conflict API](https://automerge.org/docs/reference/documents/conflicts/) make it the first library to evaluate for competing names. Verify what is available directly in Rust. Its JavaScript repository helpers do not automatically provide a Rust storage layer.

**Loro.** [Rust, JavaScript and Swift support](https://github.com/loro-dev/loro) and [incremental exports and snapshots](https://loro.dev/docs/tutorial/encoding) fit both live exchange and offline bundles. One account authored 162 of 234 counted commits. Test whether we can recover alternative names and reconstruct state after rejecting an author. A broad contributor count alone does not settle that question.

**SQLite Sync.** Active releases merit attention. Its [documented integrations](https://github.com/sqliteai/sqlite-sync) target database backends. Require a supported example of disconnected peers exchanging changes without a server before adding it to the pilot.

**SQLite baseline.** [SQLite](https://sqlite.org/changes.html) and its Rust bindings have recent releases. That support covers local durability. Our team would own the merge algorithm and its future migrations.

## Before choosing

Require each finalist to restore a previous-version fixture, reopen on a fresh machine, preserve edits during interrupted migration and export enough evidence to recover without the original engine. Record release cadence, concentration of core reviews, responses to correctness bugs, supported platforms and a realistic maintenance fallback. Repeat this review before pinning a version. The activity snapshot cannot establish response times or correctness.
