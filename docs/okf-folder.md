# OKF notes folder (experimental)

Heddly can browse and search a plain folder of Markdown notes by tag. The notes follow the [Open Knowledge Format (OKF) v0.3](https://github.com/open-knowledge-format/open-knowledge-format/blob/dfef2d1572aba0f9a1b7d305f6cf02836b62cce1/SPEC.md), with no Heddly extensions. PortableAI v0.3 files that are also OKF concepts, such as personas and software projects, are read as written.

The folder is the source of truth. Heddly needs no server, account, Tailscale or sync tool for it. Each person picks their own folder. If a sync tool such as Syncthing copies that folder between devices, Heddly works with it, but it never needs one.

This sits beside the existing library and Tailscale sync and does not change them. Removing the `okf` command, its settings file and its cache removes it completely.

## For testers

1. Make or pick a folder of notes. A folder with only an `index.md` that says `okf_version: "0.3"` is a valid, empty collection.
2. Choose it once: `heddly okf use ~/Notes`, or open Heddly's menu (`heddly`) and pick **Choose notes folder**.
3. Browse it: menu, **Browse notes folder**. Pick tags, then a note; Heddly opens the file in your usual app.
4. Or search from the command line: `heddly okf find sync`, `heddly okf review`.
5. To try another collection, choose another folder. Results from the old one never show up in the new one.

## In the graphical pickers

The Linux, macOS and Windows pickers have a notes mode that works like the terminal menu.

- **Open it:** Linux, the **Notes folder** action or `heddly summon notes`; macOS, **Notes Folder…** in the menu; Windows, the **Notes…** button or `HeddlyPicker.exe --notes`.
- **Choose the folder:** paste or type its path and press Enter, or press Ctrl+O (Cmd+O on macOS) for a folder dialog. The choice is shared with `heddly okf use`. If another window or the command line switches folders, the open list resets to the new folder and says so.
- **Browse:** type to filter by title or path. Tab filters by the suggested tag and Backspace removes the last tag filter. Enter opens the highlighted note in your usual app. Each row shows the path, the type when it isn't Note, the lifecycle (draft, deprecated, overdue for review), conflicts and "replaced by" links. Note text is never shown or sent to the picker.
- **Live updates:** the list rereads the folder every few seconds. The highlight stays on the same note. If that note disappears, Enter only warns and never opens a different note.
- **Review:** Ctrl+R (Cmd+R) lists conflicting copies, broken replacements, replacements that are drafts pending review, overdue notes, drafts, unknown statuses (shown as written) and incomplete notes. Rows show a draft as "pending review", never as broken or approved.
- **New note:** Ctrl+N (Cmd+N) and type a title. Choose **Save as a note**, or **Save as a draft proposal** about the note that was highlighted (on macOS, a checkbox in the save dialog). Proposals get `status: draft` and a relative link to their source, under `Proposals/` when that folder exists; plain notes go in `Inbox/` when it exists. The status line says whether it was saved only on this device or also delivered to Syncthing peers.
- **Status:** under the search field, the folder and how many notes match, then up to three short lines. Lines that need a look stand out: bold for problems, the accent colour (orange on macOS) for things to check, grey when all is well.
  - **This device:** when this device last read the folder ("folder read just now"), or that the folder is offline or not answering and the list is the last reading, with its age.
  - **Other devices:** only what Syncthing reports. A device counts as "confirmed up to date" only while it is connected and reports having everything. A device that isn't connected is "not connected, unknown", never "delivered". If Heddly can't read Syncthing here, the line says other devices are unknown.
  - **To review:** conflicting copies (and how many have lost their original), names that differ only in case, and other items, with a pointer to Review. The Review shortcut shows the count, for example "Ctrl+R Review (3)".
  - The status never changes a note. Merging stays on the one merging device.

Tested so far, on synthetic notes only:

| Platform | Status |
| --- | --- |
| Linux (Qt) | Built and tested headless on Linux: `HEDDLY_CHECK=notes integrations/omarchy/check.sh` |
| macOS | Built and tested on a Mac: `integrations/macos/check.sh` runs the notes panel test |
| Windows | Compiles with C# 5 against .NET Framework 4.8 on Linux. `integrations/windows/check.ps1` includes a notes run, but it hasn't been run on Windows yet. |

## Commands

```
heddly okf use [FOLDER] [--clear]         # choose the folder, show it, or forget it
heddly okf scan [--rebuild]               # reread the folder; --rebuild starts the index fresh
heddly okf find [TAG]... [--exact] [--current | --stable] [--cached] [--limit N]
heddly okf tags [--cached]
heddly okf review [--cached]              # what needs a person's attention
heddly okf watch [--interval SECONDS]     # follow changes as they happen
heddly okf status                         # local only, or Syncthing and its peers
heddly okf delivery PATH                  # saved here; delivered to peers?
heddly okf add --title T [--resource URL] [--tag T]... [--text TEXT] [--into SUBFOLDER]
               [--draft] [--source PATH_OR_URL]... [--new]
heddly okf merger [on|off]                # is this device the one that merges conflict copies?
heddly okf merge [--dry-run | --watch [--interval SECONDS]] [--state DIR]
```

All commands print JSON. Options that work with any command:

- `--folder FOLDER` uses that folder this once, without changing the chosen one.
- `--timeout SECONDS` (default 20) limits how long Heddly waits for the folder.
- `--view PATH` keeps the index somewhere other than the cache folder.
- `--syncthing-home DIR` points at a Syncthing configuration folder that isn't in the usual place. On Linux and macOS, if that Syncthing's web interface listens on a Unix socket (`unix:///path/gui.sock`, or the bare absolute path that Syncthing 2.x writes), Heddly reads it only when the socket is inside `DIR`, given as an absolute path, is a real socket rather than a link, and belongs to the current user. The API key is sent only over that socket.

What each command does:

- `find` lists notes that have every listed tag, or all notes when no tag is given. `work` also finds `work/clients` unless `--exact` is set. Matching ignores case and Unicode form. Stable notes come first, then drafts, other statuses and deprecated notes. Without a filter, the list is the full history, retired notes included.
  - `--current` keeps current knowledge (OKF §5.4): stable notes and drafts. Drafts carry the `pending-review` label. Deprecated notes and unknown statuses are left out, but a matching deprecated note leads to its replacement: the note its `superseded_by` chain reaches is included, with `replaces` naming the retired note, even when it doesn't have the searched tag.
  - `--stable` keeps only notes ready for use: `status: stable` or no status. A draft replacement isn't offered here.
- `add` creates a new note: `type: Note`, a `title`, optional `tags` and an optional `resource`. A note with a `resource` is a card for that URL or file.
  - `--draft` saves it as a proposal with `status: draft`.
  - `--source` names the note or URL the proposal came from and implies `--draft`. Give a note's path from the folder root. Heddly writes it under `sources` as a `resource`, relative to the new note: for example `../orchard.md` from a note in `Proposals/`. The source must exist in the folder. It is never changed.
- `watch` prints one JSON line per change: notes added, changed or removed; the folder going offline or coming back; or a switch to another folder.

## Labels

Each note in `find` has a `lifecycle` and a list of `labels`:

| Lifecycle or label | Meaning |
| --- | --- |
| `stable` | The default when `status` is missing. Ready for use. |
| `draft` | Not yet reviewed. Current but not ready; labelled `pending-review`. Heddly never approves it. |
| `deprecated` | Kept for links and history. Not current. `replacement` names the note that replaces it, following chains. |
| any other status | Kept as written in `lifecycle`, labelled `unknown-status`, and never treated as current. |
| `replacement-pending-review` | A deprecated note whose `superseded_by` chain ends at a draft. Not broken: the draft waits for a person's review. `replacement` names the draft. |
| `overdue` | `stale_after` has passed, so the note may be out of date. This says nothing about whether anyone checked it. |
| `stale-after-malformed` | `stale_after` can't be read, so the note is also treated as overdue. |
| `incomplete` | The file couldn't be read fully this time, for example while it was still arriving. The last good reading is shown. |
| `conflict-copy`, `has-conflict-copies` | A sync tool kept two versions. Both stay. |
| `replacement-missing`, `-circular`, `-outside`, `-external`, `-not-current` | A `superseded_by` chain that can't be followed to a stable note or a draft in this folder. |

`review` gathers the same things into lists: conflicting copies, broken replacement chains, replacements pending review (`pending_replacements`), overdue notes, drafts, other statuses with their raw value, and incomplete files. Heddly never resolves, retires or promotes anything, and merges only on the one device chosen for it (see [Merging conflict copies](#merging-conflict-copies-pilot)). A person decides the rest. `review` also lists `case_collisions`: names in the folder that differ only in upper and lower case.

## What Heddly reads

Heddly follows OKF's rules for finding concepts (§3.2):

- A `.md` file whose front matter has a non-empty `type` is a note. Every type is included: Note, Project, Persona and types Heddly doesn't know.
- `index.md` and `log.md` are never notes. The root `index.md` can declare `okf_version`.
- A Markdown file without front matter or `type` is a plain file. It stays usable as a file; it just has no tags in the view.
- Names starting with `.` are ignored, and so are symbolic links. Heddly never reads outside the folder.
- A single `tags` value is one tag. Commas never split it. Empty values count as absent.
- `superseded_by` is a path relative to the note, or to the folder root when it starts with `/`.

The index keeps only path, type, title, description, resource, status, `stale_after`, `superseded_by` and tags. It never stores or prints note text. Files stay byte for byte as they were, including keys Heddly doesn't know, PortableAI fields and profile sections.

Note text, tags, metadata and agent claims grant nothing. Heddly only shows them. It never follows instructions in a note, never adds a profile to anything it sends, and never shares a folder or note by itself. Heddly has no command that hands note text to anyone.

## The index

The index is a SQLite file in the user's cache folder, one per notes folder:

| System | Location |
| --- | --- |
| Linux | `$XDG_CACHE_HOME/heddly/okf/` or `~/.cache/heddly/okf/` |
| macOS | `~/Library/Caches/Heddly/okf/` |
| Windows | `%LOCALAPPDATA%\Heddly\cache\okf\` |

Delete it at any time, or run `scan --rebuild`. A scan rereads only files whose size or modification time changed. The chosen folder is remembered in `okf.json` in Heddly's data folder.

## Unreliable folders

- **Offline.** If the folder can't be read, results come from the index, with `"state": "offline"` and the reason.
- **Stalled.** After `--timeout` seconds, results come from the index and the folder counts as offline.
- **Partly readable.** If a subfolder can't be read, its notes keep their last reading, and the state is `partial`.
- **Half written.** A file with no closing front matter line, or that changes while it is read, is skipped and listed under `skipped`. An earlier good reading is kept and labelled `incomplete`.

## Writing safely

Heddly only ever creates new files:

1. Write the note to `.heddly-staging/` inside the folder, flush it to disk, and read it back.
2. Publish it with a hard link to a new name with a random suffix. A hard link fails if the name exists, so no file is ever replaced.
3. Read the published file back, then remove the staged copy.

If the folder can't create hard links, nothing is published and Heddly says so.

### Retrying an unconfirmed add

If the folder stops answering, `add` prints `"saved": "unknown"` with the intended `path` and a `capture` id, and exits with code 75. The note may still land later. Run the same `add` again, at any time within 24 hours:

- If the note has landed, Heddly confirms it (`"retried": true`) and writes nothing new.
- If it hasn't, Heddly writes it under the same name. A late copy and the retry can't both land, because publishing never replaces a file.
- If something else now has that name, Heddly leaves it alone and uses a new name.
- If the folder is still stalled, the result is unknown again, with the same capture id.

To do this, Heddly records each add before writing it, in `okf-captures.json` next to `okf.json`: the folder, the intended path and a hash of the note's bytes, never its text. The record goes away once the note is confirmed or known not to be written. `review` lists open records under `unconfirmed_adds`.

Adds that succeed leave no record, so saving the same note twice on purpose makes two notes. `--new` makes a separate note even while an identical add is unconfirmed.

Heddly never edits, renames or deletes existing notes.

## Saved and delivered

`add` reports `"saved": "local"`: the note is on this device's disk. That is all Heddly can promise by itself.

With Syncthing, `heddly okf delivery PATH` says whether peers have the note:

- `delivered`: every peer sharing the folder has this version.
- `partial`: some peers have it.
- `pending`: no peer has it yet, or Syncthing hasn't noticed the file yet.
- Each peer also has its own state. `waiting: device offline` means that peer isn't connected.
- `local-only`: Syncthing isn't set up on this device, or doesn't share the folder.
- `unknown`: Syncthing is set up here but Heddly can't read it: it is stopped, its web interface is turned off, or it uses a setup Heddly doesn't read. The note is on this disk; whether it reached anyone is unknown.

## Syncthing

Heddly reads Syncthing's state. It never changes Syncthing's settings, starts or stops it, or forces a rescan.

Setup, once per device:

1. Install and run [Syncthing](https://syncthing.net/).
2. In Syncthing's web page, share your notes folder with your other devices. Keep **Watch for Changes** on (the default), so saves go out within seconds.
3. Choose the same folder in Heddly. `heddly okf status` should say `"provider": "syncthing"` and list your devices.

After that, saves go out and changes come in by themselves. While the browse list is open, Heddly rereads the folder every 2 seconds and updates the list. The highlight stays on the same note. If an update moves or removes the highlighted note, the next Enter only warns, so it never opens a different note than the one shown. If another folder is chosen meanwhile, the list closes instead of mixing collections. `heddly okf watch` shows changes as JSON lines. There is no Sync Now button because none is needed.

If Syncthing stops, Heddly keeps working on the local folder and `status` says `unknown`: the note is saved here, and whether other devices have it can't be known until Syncthing answers again. Edits made meanwhile are sent when Syncthing runs again. If two devices change the same note, Syncthing keeps both versions, one as a `.sync-conflict-…` file. Heddly lists them under `review`. It merges them only on a device you chose for that, and only when the result is certain.

Syncthing's automatic sync is separate from any explicit Send in other tools. Heddly never shares a folder: which folders are shared, and with whom, is decided in Syncthing alone.

Heddly finds Syncthing's settings in `STHOMEDIR` or `STCONFDIR`, then `~/.local/state/syncthing` or `~/.config/syncthing` on Linux, `~/Library/Application Support/Syncthing` on macOS and `%LOCALAPPDATA%\Syncthing` on Windows. It talks only to Syncthing's web interface on this device.

## Merging conflict copies (pilot)

When two devices change the same note before they sync, Syncthing keeps both: the note, and a copy named `NOTE.sync-conflict-DATE-TIME-DEVICE.md`. Heddly can combine them, but only on one device you choose. Every other device leaves copies alone. The sync tool only carries files; the merge rules live in Heddly.

```
heddly okf --folder F merger            # show whether this device merges for F
heddly okf --folder F merger on         # make this device the merging device for F
heddly okf --folder F merger off
heddly okf --folder F merge --dry-run   # report what would happen; writes nothing, needs no "on"
heddly okf --folder F merge             # one pass; only on the merging device
heddly okf --folder F merge --watch --interval 2   # a pass every 2 seconds
```

Turn `merger on` for exactly one device per folder. Heddly can't check this: two merging devices could each write a merge and make new conflicts. Nothing turns it on by itself. `--watch` checks the folder on a timer and prints a JSON line only when the results change. Only one merge runs at a time per folder on a device; a second one stops with "another merge is running".

**What merges.** Heddly compares the note with each copy:

- **Tags:** a tag on either side is kept. Case and Unicode form are ignored when comparing, so `Work` and `work` count as one tag. Tags are only ever added, never removed.
- **Anything else** (title, other fields, the text): if both sides agree, keep it. If they differ, Heddly looks at earlier versions it recorded on this device. If one side's value appeared earlier and the other's did not, the other side is the newer change and wins. Otherwise a person decides.
- Earlier versions are evidence only. Heddly never treats the last one it saw as the starting point both sides changed from.

**What goes to a person** (action `review`; every version stays where it is). The `reasons` list says why:

- a field name or `body`: both sides changed it, or Heddly can't tell which change is newer. `no earlier version recorded` is added when Heddly has no history for the note yet.
- `status-with-other-change`: a status change together with any other change, such as an approval and a text edit.
- `resource-with-tag-change`: the link a card points at changed, and so did its tags.
- `unsupported: …`: a header Heddly won't rewrite. Examples: a single tag instead of a list (`tags: work`), single quotes, comments, a byte order mark, Windows line endings, tags written in an unusual layout, a file over 1 MiB, or something the shared OKF reader reads differently.
- `original missing`: the note was deleted on one device and edited on another. Heddly never restores a deleted note by itself.
- `name differs only in case: …`: two names such as `Card.md` and `card.md`. macOS and Windows treat them as the same file.
- `inside a linked folder`: Heddly never follows symbolic links.

**How a merge is written.** Before changing anything, Heddly copies the note and its copies into a backup folder outside the notes folder; the same set of versions is backed up once. It then checks that none of the files changed meanwhile, writes the merged note to a temporary file, replaces the note, reads it back, records the result, and removes each copy only if it still holds the bytes that were merged. If anything changed during the merge, the action is `retry` and the next pass tries again. A copy identical to the note or to another copy is removed after the backup (`removed duplicates`). A copy that matches some older version is not assumed stale; it goes through the rules above.

**Where the state lives.** History (the last 32 versions of each note), backups and a lock file are kept in `okf-merge/` next to Heddly's OKF settings file, in a subfolder per notes folder. `--state DIR` puts them elsewhere; it must be outside the notes folder, so the sync tool never carries them and merges can't feed back into themselves.

**Output.** Each pass prints `{"folder", "dry_run", "results": [{"path", "action", "reasons", "copies"}], "case_collisions", "unreadable", "recorded"}`. Actions are `merged`, `removed duplicates`, `review` and `retry`, or `would merge` and `would remove duplicates` with `--dry-run`.

`heddly okf add` never creates a name that differs only in case from an existing one; it picks a new name instead.

**Testing with your own synthetic files.** `cargo test --release --locked --test okf_merge` runs the merge tests on temporary folders. To run your own cases too, set `HEDDLY_MERGE_FIXTURES` to a folder with one subfolder per case:

```
CASE/steps/01/          files written into an empty notes folder; a merge pass follows
CASE/steps/02/          more files written on top (for example a conflict copy); another pass
CASE/steps/02.delete    optional: paths, one per line, removed before step 02 is written
CASE/expected.json      optional: {"card.md": "merged", ...}, actions from the last pass
CASE/expected/          optional: the whole folder afterwards, byte for byte
```

Each case gets its own settings, merge state and folder, with merging turned on. Use made-up notes only.

**Limits.** There is no automatic failover: if the merging device is off, copies wait. `--watch` polls rather than following change events. A network folder that stops answering can stall a pass.

## Limits

- Syncthing's web interface must use plain HTTP on this device's loopback address, which is the default, or a Unix socket inside an explicit `--syncthing-home`. HTTPS, and Unix sockets anywhere else (including for the graphical pickers, which don't take `--syncthing-home`), show as `unknown`.
- The two-device Syncthing test runs on Linux. The macOS and Windows builds use the same code but were not tested with Syncthing.
- The Windows picker's notes mode hasn't been run on Windows yet; see the table above.
- A network mount that never answers can keep Heddly's process from exiting, even after it has reported a timeout.
- Phones aren't covered. Android has Syncthing-based apps; iOS has no official Syncthing app.

## Not yet decided

1. **Changing tags on existing notes.** That means replacing a file, which many sync tools can't do safely. Options: write a proposal note for the owner to apply, edit only where the disk is local, or keep tags read-only for notes Heddly didn't create.
2. **Links into the existing library.** Whether to export Heddly's tags on files, web pages and drafts as card notes, and how to avoid duplicate cards from several devices, is open.
3. **Explicit handoff.** Sending selected note text to another person or agent isn't built. If it is, it should send only what the person picks, and never profile sections or private notes by default.
