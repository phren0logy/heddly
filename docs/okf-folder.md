# OKF folder view (experimental)

Heddly can search a plain folder of Markdown notes by tag. The notes follow the [Open Knowledge Format (OKF) v0.3](https://github.com/open-knowledge-format/open-knowledge-format/blob/dfef2d1572aba0f9a1b7d305f6cf02836b62cce1/SPEC.md), with no Heddly extensions. Heddly follows future OKF changes. The folder is the source of truth: a normal folder on Strix, reached from other devices through Tailscale's Taildrive file sharing. Heddly needs no sync, pairing or server of its own for this.

This is a first slice. It sits beside the existing library and Tailscale sync and does not change them. Removing the `okf` command and its cache removes it completely.

## Commands

```
heddly okf scan FOLDER                 # read the folder and refresh the view
heddly okf find FOLDER TAG... [--exact] [--current] [--cached] [--limit N]
heddly okf tags FOLDER [--cached]
heddly okf add FOLDER --title T [--resource URL] [--tag T]... [--text TEXT] [--into SUBFOLDER]
```

All commands print one JSON object. `--view PATH` keeps the view somewhere other than the cache folder. `--timeout SECONDS` (default 20) limits how long Heddly waits for the folder.

- `find` returns notes that have every listed tag. `work` also finds `work/clients` unless `--exact` is set. Matching ignores case and Unicode form, as elsewhere in Heddly. `--current` leaves out notes whose `status` is not `stable`.
- `add` creates a note with `type: Note`, a `title`, optional `tags` and an optional `resource`. A note with a `resource` is a card for that URL or file. Tags are optional.

## What Heddly reads

Heddly follows OKF's rules for finding concepts (§3.2):

- A `.md` file whose front matter has a non-empty `type` is a note. Unknown types are accepted.
- `index.md` and `log.md` are never notes. The root `index.md` can declare `okf_version`; other versions are read on a best-effort basis.
- A Markdown file without front matter or `type` is a plain file. It stays useful as a file; it just has no tags in the view.
- Files and folders whose names start with `.` are ignored, and so are symbolic links. The view never reads outside the folder.
- A scalar `tags` value is one tag. Commas never split it. Empty values count as absent.

The view keeps only what it needs: path, type, title, description, resource, status and tags. Front matter, including keys Heddly doesn't know, stays untouched in the files.

Tags, front matter and note text grant nothing. Heddly only shows them. It never runs, opens or follows anything because of them.

## The view

The view is a SQLite file in the user's cache folder, one per folder:

| System | Location |
| --- | --- |
| Linux | `$XDG_CACHE_HOME/heddly/okf/` or `~/.cache/heddly/okf/` |
| macOS | `~/Library/Caches/Heddly/okf/` |
| Windows | `%LOCALAPPDATA%\Heddly\cache\okf\` |

Delete it at any time; the next scan rebuilds it. A scan rereads only files whose size or modification time changed.

## Unreliable folders

A shared folder can be offline, half written or slow. The view is built for that:

- **Offline.** If the folder can't be read, results come from the view, with `"state": "offline"` and the reason. Nothing is forgotten.
- **Stalled.** A network folder can stop answering for minutes. After `--timeout` seconds, results come from the view and the folder counts as offline. The stuck read is abandoned.
- **Partly readable.** If a subfolder can't be read, its notes keep their last view, and the state is `partial`.
- **Half uploaded.** A file whose front matter has no closing line, or that changes while it is read, is skipped and listed under `skipped`. If an earlier version was readable, the view keeps it, marked with a `problem`, and reads the file again next time.

## Writing safely

Taildrive tests on Strix found that an upload with a stale revision overwrote newer content, and that an interrupted upload left a truncated file. So Heddly only ever creates new files, in three steps:

1. Write the note to `.heddly-staging/` inside the folder, flush it to disk, and read it back.
2. Publish it with a hard link to a new name with a random suffix. A hard link fails if the name exists, so no file is ever replaced.
3. Read the published file back, then remove the staged copy.

If the folder can't create hard links, nothing is published and Heddly says so. If the folder stops answering, Heddly reports that the result is unknown, not success. A staged copy can then remain in `.heddly-staging/`, which is outside the bundle.

Heddly never edits, renames or deletes existing notes.

## Not yet decided

These need a decision before Heddly builds them:

1. **Changing tags on existing notes.** Rewriting a note's front matter means replacing the file. Taildrive offers no safe compare-and-replace, so this slice can't do it. Options: write a separate proposal note for the owner to apply, apply edits only on Strix where the disk is local, or leave tags read-only for notes Heddly didn't create.
2. **Links into the existing library.** Heddly's tags on files, web pages and drafts stay in its own library. Whether to export them as card notes, and how to avoid duplicate cards from several devices, is open.
3. **Writing through a mounted share.** On Strix the folder is local, and publishing works. Through a Taildrive mount on a Mac, Finder or iOS Files, hard-link and rename support is unknown, and a Mac test saw `open()` stall for over two minutes. Heddly refuses to publish where links fail, but a mount that stalls forever can also keep the Heddly process from exiting.
4. **The picker.** The graphical picker and the keyboard menu don't show OKF notes yet.
