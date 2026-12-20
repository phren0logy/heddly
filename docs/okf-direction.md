# Heddly on Open Knowledge Format

**Status: direction agreed, December 19, 2026. Nothing is built yet.** This replaces Heddly's own database and sync engine with ordinary files, copied between devices by [Syncthing](https://syncthing.net/). It also supersedes most of the [email and calendar proposal](email-calendar-plan.md). Earlier storage and sync research stays in `docs/` as history.

## Why change

Tags should outlive any one app. Today they live in Heddly's database and travel through Heddly's own sync engine. Only Heddly can read them.

[Open Knowledge Format](https://github.com/open-knowledge-format/open-knowledge-format/blob/main/SPEC.md) (OKF) is an open format for knowledge stored as a folder of Markdown files. Each file starts with a short YAML header. OKF calls that header *frontmatter*. A file is an OKF document if its header has a `type`. It may also have `title`, `description`, `tags` (a list of strings) and `resource` (a link to the thing it describes). A document's ID is its path in the folder.

The broader approach is described in the portable-context-and-interchange repository's `FOLDERS.md`:

- **The folder is the source of truth.** Every device keeps a full local copy and works on it directly, including offline.
- **Syncthing copies the folder between devices.** It sends changes directly between your devices, encrypted. It can be limited to Tailscale addresses. Strix, the always-on Linux machine, is one more copy. It keeps changes flowing while laptops sleep, but it is not a server.
- **Any app or agent can read and write tags** with ordinary file access, without Heddly.

Heddly does not install, configure or control Syncthing. One tool replicates the folder. Heddly only reads and writes files.

## What Heddly is now

Heddly is the tagging app for an OKF folder. OKF makes tags portable. Heddly makes them fast to apply, easy to find and consistent.

| Heddly keeps | Why OKF alone is not enough |
| --- | --- |
| Super+Y, the Mac and Windows pickers, Project Preview, the basket | OKF has no search interface. |
| Cards for files, web pages, email and events | These cannot hold tags themselves. |
| File link repair | OKF stores a link and never checks it. |
| Tag renames and merges, spelling suggestions, the local model | OKF has no tag vocabulary. |
| Safe writes and automatic merging of conflicting edits | Several apps and devices write the same files. |
| `summon`, the JSON API and the agent skill | Apps and agents still need one way to open the picker. |

| Heddly drops | Replaced by |
| --- | --- |
| Automerge, tag history and the sync engine | Files copied by Syncthing |
| The `tailnet-sync` crate | Syncthing |
| Item IDs | The card's path |
| SQLite as the source of truth | SQLite as a search index that can be deleted and rebuilt |
| Library format versions and sync upgrades | OKF's own `okf_version` |

## Folder layout

Everything lives in one OKF folder, copied to every device. Markdown documents anywhere in the folder are tagged in place. They need no card.

Cards for everything else live under `cards/`, one file each. **Default, to confirm in the pilot:**

| Thing | Card path | `type` | `resource` |
| --- | --- | --- | --- |
| A file in the folder | `cards/files/NAME-HASH.md` | `File` | Path relative to the folder root |
| A file on one device | `cards/files/NAME-HASH.md` | `File` | `file://DEVICE/absolute/path` |
| A web page | `cards/web/SLUG-HASH.md` | `WebPage` | The full URL |
| An email | `cards/mail/PROVIDER/ACCOUNT/ID.md` | `Email` | The provider's link |
| A calendar event | `cards/events/PROVIDER/ACCOUNT/ID.md` | `Event` | The provider's link |

`HASH` is a short hash of the `resource`, so two different files with the same name get different cards. An email or event card's path comes from the provider's ID, so tagging the same item twice finds the existing card.

A file inside the folder is copied to every device, so its card works everywhere. A `file://DEVICE/...` link names the one device that holds the file. Other devices show the card and its tags but cannot open the file, as Heddly does today. Move a file into the folder to make it available everywhere. Large files are copied to every device too. Keep them out of the folder, or exclude them with Syncthing's ignore patterns, unless you want them everywhere.

Cards use only standard OKF fields at first: `type`, `title`, `description`, `tags` and `resource`. Information that only matters on one device stays in that device's index, never in the card. Examples are a file's device and inode numbers and its content fingerprint. Add a field to the card only when a real workflow needs it on every device.

Example:

```markdown
---
type: File
title: Kitchen cabinet quote
tags:
  - home/kitchen
  - quotes
resource: projects/kitchen/quote.pdf
---
```

Heddly's index, settings and caches stay outside the folder, so Syncthing never copies them.

## Writing

Several writers share these files: Heddly, Dashtext, agents and you in a text editor.

1. **Heddly changes only what it means to change.** To add a tag, it rewrites the `tags` list and keeps every other byte of the file as it was. That includes fields and text Heddly does not understand.
2. **Heddly writes only if the file is unchanged since it read it.** It writes a temporary file and renames it into place, so other apps never see a half-written file. This protects against another app on the same device. It cannot detect an edit made on another device that has not arrived yet. Syncthing handles that case, as described next.
3. **Offline needs nothing special.** Heddly writes the local copy. Syncthing delivers it when devices reconnect.

## Conflicting edits

If two devices change the same file before Syncthing has copied either change, Syncthing keeps one version at the original path. It saves the other beside it as `NAME.sync-conflict-DATE-TIME-DEVICE.md`. Syncthing [does not merge files](https://docs.syncthing.net/users/syncing.html#conflicting-changes). Heddly does, for OKF documents.

**Heddly merges automatically when the two versions changed different things.** It compares both versions with the last version it indexed before the conflict, called the *base*:

- **Tags are merged one by one.** A tag added on either side is added. A tag removed on one side and untouched on the other is removed. If one side added a tag and the other removed it, the tag is kept. Removing it again is easy. A lost tag is invisible.
- **Each other header field** takes whichever side changed it.
- **The body** takes whichever side changed it.

Heddly writes the merged file to the original path and deletes the conflict copy.

**Heddly asks you only when both sides changed the same thing**, such as the same title or the body. It keeps both versions and shows them in a review list. Nothing is lost while it waits.

**Only Strix merges, by default.** If several devices merged the same conflict at once, their merged files could conflict again. Strix is always on, so it sees conflicts first and resolves them within seconds. Other devices show a pending conflict until Strix's result arrives. If Strix is away for long, run `heddly resolve` on any one device.

If Strix never indexed the base, for example for a card created offline on two devices at once, Heddly combines both versions' tags. It asks about any other field that differs.

A rename such as `kitchen` → `home/kitchen` rewrites many files on one device. If another device edited one of those files offline, Syncthing reports a conflict for that file, and Heddly merges it as above.

## Search index

Each device indexes its own local copy into SQLite: paths, types, titles, tags and resources. Deleting the index loses nothing. Heddly rebuilds it from the files.

The index stays current by watching the folder for changes with the operating system's file notifications. On Strix, reading 100,000 synthetic cards from disk into an index took 0.86 seconds with the files already in memory. Local indexing is not a bottleneck at the sizes expected here. Measure a cold start on the Mac and Windows during the pilot.

## Tag renames and merges

A rename rewrites the `tags` list of every document that uses the tag, including descendants: renaming `kitchen` to `home/kitchen` also renames `kitchen/quotes`. Heddly records the planned changes first, then applies each one with a safe write. An interrupted rename resumes where it stopped. Running it twice changes nothing more.

Heddly's current aliases, which keep old tag names searchable, have no OKF equivalent. They are dropped for now.

## Email and calendar

An email or event is a card. Its title is the subject or event title, and its `resource` is the provider's own link. An agent with a mail or calendar connector creates the card and opens Heddly's picker for review, as in the [earlier proposal](email-calendar-plan.md#4-capture-through-an-ai-agent). The earlier proposal's sections on identity encoding, sync protocol and database upgrades no longer apply.

**Privacy.** Subjects and event titles now sit in plain files on every device that has the folder. Syncthing encrypts them in transit but not on disk, so use full-disk encryption. Give the picker an option to replace the title before saving.

## The existing code

| Part | Fate |
| --- | --- |
| Pickers (Omarchy, Mac, Windows), `summon`, review | Keep. Point them at cards instead of the database. |
| Search, tag suggestions, local model | Keep, reading the new index. |
| File identity and repair | Keep, with local-only identity data. |
| `store/` (Automerge), `sync/`, replication, `tailnet-sync` dependency | Remove after the pilot. |
| JSON API | Move to version 3. Kinds and IDs change meaning. |
| Current libraries | Retire. They hold nothing worth migrating. |

## First experiments

Use synthetic data in a disposable folder, copied by Syncthing between Strix, the Mac and the XPS laptop over Tailscale.

1. **Automatic conflict merging.** Take the Mac and XPS offline. On the same cards, make every pair of changes: tags added on both sides, added on one and removed on the other, a tag change plus a body edit, two different body edits, and a delete on one side with an edit on the other. Reconnect in both orders. Strix must merge everything except the two body edits, without creating new conflicts. Also check what Syncthing does with a delete against an edit.
2. **Round trip.** Tag a file in the folder, a local file and a web page from Super+Y. Find them from a second device. Have an agent without Heddly find them by reading the folder. Delete the index, rebuild it and get the same results.
3. **Rename during an offline edit.** Rename a tag used by 1,000 cards on one device while another device edits 10 of them offline. Every card must end up correct after Strix merges.
4. **Cold index on the Mac and Windows.** Index 100,000 synthetic cards and measure how fast a file change shows up in search.
5. **Email card.** Use the Gmail connector to create one email card through the picker.

If experiments 1–3 pass, build the new storage layer behind the existing pickers. Then remove the old engine.
