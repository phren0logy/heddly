# Heddly graphical picker

With the Omarchy 4.6 plugin enabled, **Super+Y** opens a focused search field. Folio and Dashtext open the editor directly for a selected target. If the helper is missing or the shell declines a request, the launcher falls back to the terminal. Run `heddly menu` to request the terminal explicitly.

## Try it without changing your desktop

From the checkout on Omarchy, run the following commands. The headless check needs Python 3, jq, Sway, wtype, Quickshell and the installed Omarchy shell components. It runs a private compositor, temporary homes and libraries, and a fake Dashtext. It never needs your live drafts. The test shell implements just the launch and inspection methods. It cannot test plugin discovery or the Hyprland focus and frame timing on your actual desktop.

```sh
cargo build --release --locked
omarchy plugin validate integrations/omarchy/local.heddly
bash integrations/omarchy/check.sh
python3 integrations/omarchy/benchmark.py
```

The check measures elapsed milliseconds from delivery in the test shell until the first search results and a synthetic key sent after a 15 ms delay. The separate benchmark measures 30 fresh Rust processes for each synthetic library size. It includes process startup for the first two timings and measures the last query within an open session. The item benchmark measures 10 new workers, five searches per worker, and peak resident memory. Neither test includes launching a desktop action.

The check also switches through the installed Omarchy palettes with generated shell settings and four user font sizes. It replaces the language file atomically, checks keyboard focus and unfinished edits, and simulates Hyprland rounding and animation settings through the shell style parser. It tests an external database write and a delayed draft title.

## Desktop preferences

The overlay uses the shell’s menu palette and spacing. The user’s `[font]` setting `base-size` in `~/.config/omarchy/shell.toml` takes precedence over the theme. Omarchy handles Hyprland configuration reloads and reduced motion. The shell reads `$XDG_CONFIG_HOME/omarchy/language` (normally `~/.config/omarchy/language`). Controls ship in English, Spanish and Arabic with English fallback. The shell mirrors the layout for right-to-left languages. File names, tags, draft titles and backend diagnostics pass through unchanged.

For [reversible upgrades](../desktop/README.md#reversible-upgrades), keep the previous built package and install the binary, launchers, desktop entries and overlay together.

## Enable for one user

Use the matching Heddly 0.10 CLI and overlay. Folio and Dashtext use [API v2](../../docs/app-integration.md). Keep a backup of earlier pilot binaries and clients together. Sync, merges and duplicate tags can upgrade the library format. Read the [backup and upgrade notes](../../docs/sync.md#upgrade) first. For a fresh installation, follow the [desktop setup](../desktop/README.md) first. Ensure the running shell can find the new `heddly` on its PATH.

From the checkout, with no previous copy of this plugin or helper installed, run the following commands.

```sh
(
  set -eu
  plugins="${XDG_CONFIG_HOME:-$HOME/.config}/omarchy/plugins"
  test ! -e "$plugins/local.heddly"
  test ! -e "$HOME/.local/bin/heddly-overlay"
  mkdir -p "$plugins" "$HOME/.local/bin"
  cp -R integrations/omarchy/local.heddly "$plugins/"
  omarchy-shell shell rescanPlugins
  omarchy plugin enable local.heddly
  install -m 755 integrations/omarchy/heddly-overlay "$HOME/.local/bin/"
)
```

Use Folio’s **Edit Tags…**, Dashtext’s **Edit tags in picker**, or `heddly-overlay browse`. To return to the terminal picker, run `omarchy plugin disable local.heddly`. No keyboard binding changes are required.

For a disposable manual check, use a new terminal and run the following commands. Close the picker before removing the temporary directory.

```sh
scratch=$(mktemp -d)
touch "$scratch/sample.txt"
HEDDLY_DB="$scratch/test.db" heddly init
HEDDLY_DB="$scratch/test.db" heddly-overlay file "$scratch/sample.txt"
# After saving
HEDDLY_DB="$scratch/test.db" heddly-overlay browse
```

## Interaction

Buttons show their shortcuts. The guide below the results changes with the current screen, typed text and suggestion focus. In the Actions menu, keys beside an item are shortcuts from search.

| Key | Search | Tag editor |
| --- | --- | --- |
| Type | Search by name, path, URL, draft title or tag | Find a tag by prefix or choose the create row |
| ↑ / ↓ or Page Up / Page Down | Move through results | Move through tags |
| Tab | Pin the first suggested tag | |
| Enter | Open the highlighted result | Toggle a tag |
| Ctrl+Enter | Edit the highlighted result | Save (Ctrl+S also works) |
| Backspace with empty input | Remove the last filter | Remove the last chip |
| Esc | Clear text, remove a filter, go back or close | Clear text or cancel, with confirmation for changed tags |
| Ctrl+K | Show actions | |
| Ctrl+B | Add the selected result to the basket | Add the current item to the basket |
| Ctrl+P | Preview a project | |
| Ctrl+J | Find related tags | |

Try `ktch` for `home/kitchen` or `cafe qts` for a file called Café with the tag Quotes. Each word can match a different field. The search worker ranks the complete set before returning up to 50 results and five tag suggestions. Pinned tags use the library's normal match-all rules, including descendants and aliases. Suggestions narrow as you pin tags. The editor keeps prefix matching so a fuzzy match cannot silently change a tag.

**Actions** lets you tag a path or link, choose a saved Dashtext draft, or copy a file or folder path for an Open or Save As dialog. You can also paste an absolute path, local file URI, HTTP(S) URL or Dashtext link into search and press Enter. A missing file with an existing parent directory uses the floating terminal for confirmation after the file is saved. This releases keyboard focus for the app doing the save. The picker never reads the clipboard automatically.

### Review suggested tags

Applications open the [shared picker](../../docs/app-integration.md#shared-picker) with `--review` after saving the item. Context suggestions arrive asynchronously. You can type, save or cancel during loading. Numbered suggestions stay in place. Alt+1 through Alt+5 or a click toggles a suggestion. Already assigned and typed tags appear checked and cannot be removed from the numbered row. Use the separate tag chips to edit those assignments. F6 enters suggestion navigation, Left and Right move, and Space toggles. F6 returns to typing. A partial prefix stays intact while toggling. Tab or Enter completes it. Enter with an empty field saves. Esc discards the entire review.

For optional hardware selection, see [review keypad support](../../docs/review-bridge.md). The picker owns all staging, saving and cancellation.

## Discovery

Before you type, the picker puts recently opened items first. The first successful open through the overlay or terminal browser creates a local SQLite table called `recent_opens`. It keeps up to 20 distinct item IDs in opening order. Searches, copies, edits and failed launches do not enter this list. This history stays out of the Automerge documents. The picker still applies pinned filters. Once you type, text relevance determines the order.

The five suggested tags show how many items in the current selection use each tag. An empty search puts the most common tags first. Pin a tag with Tab to narrow the results and recalculate the counts. Matches are highlighted within names, folders and full tag paths. For example, `qts` can show both `#home/kitchen/quotes` and `#work/contracts/quotes` on the same result.

### Related tags

The loaded plugin starts [Tailscale sync](../../docs/sync.md) for the default library. Run `heddly sync off` before loading it to keep data local. Use **Ctrl+K → Settings** to switch sync on or off, change providers, choose On demand, Balanced or Always ready under **0.6B memory use** and toggle an installed MasterHUB helper. The picker preserves custom helper paths. Update the CLI and overlay together. After an upgrade, `omarchy-shell shell call local.heddly hasOwnProperty loadingSuggestions` should return `true`. A stale shell may require a new session.

With a [semantic provider](../../docs/semantic-suggestions.md) enabled, type a phrase like `car repair` and press **Ctrl+J**, or choose **Ctrl+K → Related tags**. Enter submits a new phrase or pins the selected result. Esc cancels and restores the original search. A suggestion like `#personal/vehicle/maintenance` filters the library. It never changes an assignment. The model runs only on request. To include the installed 0.6B model in the isolated overlay check, run `bash integrations/omarchy/check.sh --semantic`.

## Basket

Press **Ctrl+B** on a search result, in Project Preview, in the draft list or in an app’s shared editor. Collecting the same reference twice leaves one entry. Collecting from an editor keeps the text and suggestions in place. Only the saved reference goes into the basket.

1. Open **Super+Y → Ctrl+K → Basket**, or click the basket count in search.
2. Review all entries. Delete removes the highlighted entry. Clear basket removes the group. Both leave the original items and existing tags intact.
3. Press Enter to choose tags. Type a tag and press Enter to toggle it. Press Ctrl+Enter to add all chosen tags to every item. Esc backs out and keeps the basket.

The picker checks the library, files and drafts again before writing. It adds tags in one local transaction and preserves concurrent additions. If an item has changed or is unavailable, no tags are applied. Remove or recollect the affected item and retry. A successful save clears the basket. Normal tag sync applies to saved assignments.

Each library has a separate in-memory basket of up to 32 references, subject to the picker message size limit. Closing the picker keeps the basket. Restarting the shell or unloading the plugin clears it.

## Unavailable items

Open **Super+Y → Ctrl+K → Settings → Unavailable on this device** to check saved references. Type to filter, use Page Up and Page Down to move through results, and press F5 to recheck. Enter on **Needs link** lets you identify a local copy. For **Missing file** and **File changed**, Enter starts [Locate file](../../docs/sync.md#repair-a-file). The same action runs when you choose a stale file in ordinary search. Enter the path, review both locations, then use Tab and Enter to confirm. An editor that replaced the original file can leave it at the same path. In that case the picker fills the path for you. If a draft is missing, wait for its app to sync and refresh. The check never opens a URL or deletes a reference.

## Project preview

To explore a result, highlight it and press **Ctrl+K**. Choose **Preview items tagged…** for one of its tags. Type part of the tag to narrow the actions. The project opens with nothing selected. No links are stored.

Open **Super+Y → Ctrl+P** or **Ctrl+K → Project preview**. Choose a tag, or pin tags with Tab before entering preview. A project is just the intersection of those tags. For example, pinning `home/kitchen` and `active` includes an active quote under `home/kitchen/quotes`. No project record or saved list is created.

| Control | Result |
| --- | --- |
| Type | Narrow the project. Spaces are ordinary search characters. |
| ↑ / ↓ or Page Up / Page Down | Move between items or pages of 50. |
| Enter or click | Toggle an available item. Everything starts unchecked. |
| Ctrl+Enter or Open selected | Open all checked items, including selections on other pages or hidden by the current filter. The button shows the total. |
| F5 | Clear checks and refresh availability, including the active Dashtext profile. |
| Esc | Discard checks and return to the original search and pins. |

Files must still match their local identity. For **Needs link**, return to ordinary search and link the remote result there. Web links open through the desktop handler. Preview never contacts a site to test availability. App-only references have no generic launcher. Drafts remain visible while Dashtext checks the active profile. Press F5 if a draft arrives later.

Opening rechecks the selected files and drafts. A changed library requires a fresh selection. If only some launches succeed, the picker reports the counts and marks the failures. Focus moves to the first visible failure. Select it again to retry without reopening successful items. Only successful handoffs enter recent history. The picker cannot tell whether a browser finished loading a page.

## Manage tags

Press **Super+Y → Ctrl+K → Manage tags**. Type to filter full tag paths. Counts show direct assignments. Viewing a parent includes its descendants.

| Key | Action |
| --- | --- |
| ↑ / ↓ | Select a tag |
| Page Up / Page Down | Move between pages of 50 tags |
| Ctrl+U | Toggle unused tags |
| Enter | View items with the selected tag as the only filter |
| Ctrl+R | Edit the full tag name |
| Ctrl+M | Choose an existing tag to merge into |
| Esc | Cancel a change, clear a filter or return to search |

Press Enter to review a rename or merge. The confirmation starts on **Cancel**. Press Tab and Enter to confirm. Both operations affect only the selected tag. Child tags keep their own paths. Search and Manage tags match former names and show the current path with the matching alias. Completion uses the current name. A merge moves every direct assignment to the destination, keeping one link when an item already has both tags. **There is no undo for a confirmed merge.** If another process changes the library during review, go back and reselect the tag. The manager works on Heddly labels only. It leaves Dashtext’s native tags untouched.

## Matching

The Rust worker uses [nucleo-matcher](https://docs.rs/nucleo-matcher/0.3.1/nucleo_matcher/) with case-insensitive matching and smart accent normalization. Punctuation is literal. Name prefixes rank first. A name match gets extra weight relative to a path or tag. Suggestions break score ties by usage. The matcher reuses scratch memory while the picker is open. No daemon, additional on-disk index or public API change is required.

## Process and data boundaries

The plugin stays loaded. Each picker runs its own `heddly --db PATH overlay` worker with a private pipe. The worker keeps the original file path, canonical path, device and inode, initial tags and library connection. At save it rechecks the target and applies only added and removed tags. Draft edits verify availability through the current default Dashtext profile. Super+Y reads tagged references from SQLite. When a tagged default draft is present, the worker requests titles from `dashtext list --json` in the background. Only a draft ID is needed for the initial results. The draft action can also list untagged drafts. If Dashtext is unavailable, file and URL search still work. Changes do not change Dashtext’s own tags or text. A direct edit closes on save. Editing from search returns to the previous filters. The worker exits on save and close or explicit cancellation. If the shell dismisses an unfinished tag edit, the worker stays in memory and the next launch resumes the edit. A shell restart ends that session. The picker refreshes on focus, reveal, SQLite write-log changes and a single notification when draft titles arrive. Its line protocol is internal. Other applications should use `heddly api`.

The launcher sends a library path and target via local shell arguments. These can appear in process listings. It never sends file contents or draft text. A second launch leaves the first edit intact. Retry the second launch after closing the first. After a timeout or disconnect, reopen to check what was saved before retrying.

## Synced results

**Ctrl+K → Settings** controls [automatic sync](../../docs/sync.md). It includes saved file paths, full URLs, app IDs and draft references. Remote files with matching paths and fingerprints link automatically. For an unbound result, press Enter, paste the local target and press Enter again. Esc cancels. Opening is a separate action.

Duplicate names in the manager have short ID suffixes. Inspect the matching items for each name. Use Ctrl+R to distinguish the names or Ctrl+M to consolidate them. Later offline assignments follow the merge.
