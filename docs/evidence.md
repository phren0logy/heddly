# What existing tools give us

These are design inputs, not guarantees about future versions. Only [isolated engines](benchmarks.md) have been benchmarked.

## Dashtext 0.7

The [CLI at a49d034](https://github.com/phren0logy/dashtext/blob/a49d034d5bbf10e596dd75d733c41006e319514f/crates/dashtext/src/cli.rs#L397-L430) lists non-trash drafts with IDs, titles, tags, folder, flags, modification time and pin status. It opens a draft by ID. It has no command for changing an existing draft's tags. The list is a full snapshot. It opens the store, so even a listing may trigger database migration. Only use the user's installed, compatible binary.

A draft title can be its entire first line. Treat titles as private content. Never forward a raw listing to another machine. A missing row could mean Trash, a different library or a failed refresh. It does not establish deletion.

[Dashtext's tag parser](https://github.com/phren0logy/dashtext/blob/a49d034d5bbf10e596dd75d733c41006e319514f/crates/dashtext-core/src/store.rs#L210-L229) splits on commas, removes leading hashes, trims slash-separated segments, ignores empty segments, lowercases and deduplicates. A [parent matches descendants](https://github.com/phren0logy/dashtext/blob/a49d034d5bbf10e596dd75d733c41006e319514f/crates/dashtext-core/src/draft.rs#L166-L174). It exposes names, not portable IDs for tags.

## Desktop

On the development machine running Omarchy 4.6.1, Super+T already toggles floating and Super+Ctrl+V opens clipboard history. Check the live keybindings menu on each machine before assigning anything. The [GlobalShortcuts portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html) can register shortcuts on supporting desktops. It does not tell us which file or browser tab a user means.

## Storage and replication

- SQLite documents [the WAL and its relationship to the database](https://www.sqlite.org/wal.html) and a [consistent online backup API](https://www.sqlite.org/backup.html). A snapshot solves recovery at a point in time. Merging two writable histories is a separate problem.
- [CR-SQLite](https://github.com/vlcn-io/cr-sqlite) can merge independent database writes. Check how it represents competing names and removals, and what it would cost to maintain on every target.
- [Automerge conflicts](https://automerge.org/docs/reference/documents/conflicts/) explain why reading one visible value can hide another concurrent value. Its [sync protocol](https://automerge.org/automerge/automerge/sync/index.html) assumes a reliable ordered stream. Pairing and permission checks are separate design work.
- [SQLite Session](https://sqlite.org/sessionintro.html) captures changesets and exposes conflict callbacks. The application still decides which outcomes users should see.
