# Heddly

Heddly takes its name from the [heddle](https://home.nps.gov/articles/000/glossary-of-weaving-terms.htm), the part of a loom that guides a thread through a small eye. A shared tag gives you a thread to follow from a file to a web page to a draft. And the **two d’s**? A **double dose of tagging**.

Use one set of tags across your desktop. Tag a contractor’s quote and a supplier’s web page with `home/kitchen`, then find both with **Super+Y** on Omarchy or `heddly browse` in a terminal.

## Start here

- **New to Heddly?** [Try the user tutorial](docs/tutorial.md). Build a small project, find it again and repair a moved file in a temporary library.
- **Linux x86-64 download** · [Get the Flatpak](https://github.com/phren0logy/heddly/releases/download/v0.10.0/Heddly-0.10.0-x86_64.flatpak) for a local terminal picker with a separate library. See [installation and permissions](integrations/flatpak/README.md).
- **Want Omarchy or device sync?** Follow the [Linux installation guide](integrations/desktop/README.md) and optionally enable the [Omarchy picker](integrations/omarchy/README.md).
- **On a Mac?** [Try the menu bar pilot](integrations/macos/README.md) with **Option+Y** and a disposable library.
- **On Windows?** Open [Heddly for Windows](integrations/windows/README.md) and press **Ctrl+Alt+Y**, or right-click a file and choose **Tag in Heddly**.
- **Working with an AI agent?** [Find a project and review suggested tags](docs/agent-workflow.md) without returning file paths or URLs to the agent. An optional [Heddly skill](integrations/agents/heddly/SKILL.md) guides the workflow.
- **Adding Heddly to an app?** Use the [shared picker and JSON API](docs/app-integration.md) with the [Python example](examples/heddly_client.py).

**Pilot 0.10 · Linux, macOS and Windows · API v2.** Install matching versions of the command-line tool and picker. See the [roadmap](docs/roadmap.md), [project boundaries](docs/product.md#who-owns-what) and [upgrade notes](docs/sync.md#upgrade).

**Before tagging private items**, check [sync settings](docs/sync.md). The Omarchy plugin, Mac app and Windows tray app start sync by default for the standard library. Eligible devices under your Tailscale account can receive tag history, file paths, full URLs, draft IDs and app references. Original documents stay with their apps. To keep the library local, run `heddly sync off` after initialization and before enabling the plugin or opening the Mac app. The local database is unencrypted.

## Everyday shortcuts

| In Super+Y | What happens |
| --- | --- |
| Type a name or tag, then press Tab | Pin the first suggested tag. Add another to narrow the results. |
| Enter on a result | Open the item, or [locate a missing or replaced file](docs/sync.md#repair-a-file). |
| Ctrl+Enter on a result | Edit its tags. Press Ctrl+Enter again to save. |
| Ctrl+P | [Preview a project](integrations/omarchy/README.md#project-preview) and choose what to open. |
| Ctrl+B | Collect an item. Use Ctrl+K → [Basket](integrations/omarchy/README.md#basket) to tag the group. |
| Ctrl+K | Show actions, including [Manage tags](integrations/omarchy/README.md#manage-tags) and Settings. |
| Ctrl+J | Find related tags if you have enabled [semantic suggestions](docs/semantic-suggestions.md). |

Text search works offline without a model. Under **Ctrl+K → Settings**, choose the optional local 0.6B CPU model or your own embedding server. A configured server can receive tag names and search phrases. Sending document excerpts requires separate permission.

Optional integrations include [Dashtext actions](integrations/dashtext/README.md), [Folio details](integrations/desktop/README.md#optional-folio-integration) and [MasterHUB review keys](docs/review-bridge.md).

## Omarchy acceptance criteria

- Keep the terminal picker and desktop launcher usable without Omarchy, Folio or Dashtext.
- Check `omarchy menu keybindings --print` before assigning Super+Y. Leave existing bindings, plugin placement and user preferences alone.
- Keep the picker keyboard accessible. Preserve focus, typed text and pending tag edits when desktop preferences change.
- Follow shell colors, font size, spacing, rounding, reduced motion and language. Translate controls and leave user content intact.
- Refresh on changes and reveal. Keep the idle picker free of polling. Test [upgrades and rollback](integrations/desktop/README.md#reversible-upgrades) in a disposable home.

## Try it

For an installed copy, start with the [tutorial](docs/tutorial.md). To try the source checkout, build with Rust and a C compiler. Run these commands from the repository root in Bash. The example creates a fresh temporary library and a sample file.

```sh
cargo build --locked
demo=$(mktemp -d)
export HEDDLY_DB="$demo/library.db"
target/debug/heddly init
printf 'Sample quote\n' > "$demo/quote.txt"
target/debug/heddly tag file "$demo/quote.txt" home/kitchen quotes
target/debug/heddly tag url 'https://example.org/sink#sizes' home/kitchen
target/debug/heddly tag draft demo:01234567-89ab-4cde-8fab-0123456789ab home/kitchen
target/debug/heddly find home
target/debug/heddly find home quotes
```

Run `target/debug/heddly menu` in the same terminal to try the picker. Unset `HEDDLY_DB` when finished. The default library is `$XDG_DATA_HOME/heddly/library.db` or `~/.local/share/heddly/library.db`. Override it with `--db PATH` or `HEDDLY_DB`. The library is unencrypted. Use disposable data while the format evolves. Arguments may appear in process lists or shell history. Search results include local paths and full URLs.

- `tag` prints a stable local item ID. Independent tags on the same URL, draft or app reference [appear together after sync](docs/sync.md#same-item-tagged-on-different-devices). Use `untag ITEM_ID quotes` to remove an assignment. Items with no tags disappear from results.
- `find` prints one JSON object per matching item. It combines tags with AND and includes slash descendants. Add `--exact` to skip descendants. Run `tags` to see item counts.
- `find quotes` shows saved references. For an unbound result press Enter in Super+Y and paste a local target, or run `heddly link ITEM_ID file /absolute/path`.
- In **Ctrl+K → Manage tags**, duplicate names have short ID suffixes. Inspect each tag’s items before choosing **Ctrl+R** to rename or **Ctrl+M** to merge.
- `rename quotes estimates` keeps the old name searchable. `reindex` rebuilds search tables from local Automerge documents and preserves local references.
- Files use canonical paths. On Unix, a changed device or inode flags the binding for review. Moving a file does not automatically relink it. Draft references require a library alias and UUID. Run `heddly dashtext` to select by title and choose native tag suggestions. `heddly browse --dashtext` includes titles when searching. Only `default:UUID` references open through Dashtext. Heddly never reads its database directly.
- Use `heddly pick file PATH` to edit one file, `heddly prompt` to paste a target or `heddly browse --edit` to change tags on an existing item. Apps can call `heddly api` without opening a picker.

**Test the desktop locally** with `./test-desktop` on Linux or macOS, or `.\test-desktop.ps1` in Windows PowerShell. The [desktop tests](docs/desktop-testing.md) build from source and use disposable libraries. They run only when requested. Rehearse [live test isolation](docs/desktop-testing.md#2-make-live-runs-safe-and-repeatable) with `./test-desktop --check-live` or `.\test-desktop.ps1 -CheckLive`.

Run `cargo test --locked` for the [pilot checks](docs/experiments.md#local-pilot). See the [engine decision](docs/decisions.md#storage-decision) for what the pilot tests and the original design tradeoffs.

## Project scope and design history

Automerge stores tag history. SQLite holds the search index and local references alongside that history.

- [Experiment index](docs/experiments.md) links the [first comparison](docs/benchmarks.md), [partition sweep](docs/partitions.md), [six-month simulation](docs/history-benchmark.md), [crash and reconnect tests](docs/durable.md) and archived measurements.

- [Data and sync](docs/sync.md) defines identity, offline conflicts, device exclusions, recovery and what crosses devices.
- [Three finalists](docs/finalists.md) compares Automerge, Loro and Fly.io CR-SQLite on the same offline edits.
- [Storage options](docs/storage.md) compares SQLite, CR-SQLite and other merge engines.
- [Maintenance review](docs/maintenance.md) examines release activity, contributors and downstream adoption.
- [Acceptance scenarios](docs/scenarios.md) describe how to prove the design works.
- [Design choices](docs/decisions.md) compares the independent [Fable 5.2](docs/research/fable.md) and [Astra 6.3](docs/research/astra.md) proposals.
- [Integration evidence](docs/evidence.md) records what Dashtext, Omarchy and the storage tools provide today.

The central decision is to sync **tag relationships**. A tag can help you find a file without sending its contents anywhere. A separate file or application sync tool can make the original available on another device.

## License

Heddly is available under the [MIT License](LICENSE). Third-party dependencies and optional embedding models retain their own licenses.
