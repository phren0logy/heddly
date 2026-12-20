# Heddly on Open Knowledge Format

**Status: direction agreed, December 19, 2026. Nothing is built yet.** This replaces Heddly's own database and sync engine with ordinary files. It also supersedes most of the [email and calendar proposal](email-calendar-plan.md). Earlier storage and sync research stays in `docs/` as history.

## Why change

Tags should outlive any one app. Today they live in Heddly's database and travel through Heddly's own sync engine. Only Heddly can read them.

[Open Knowledge Format](https://github.com/open-knowledge-format/open-knowledge-format/blob/main/SPEC.md) (OKF) is an open format for knowledge stored as a folder of Markdown files. Each file starts with a short YAML header. OKF calls that header *frontmatter*. A file is an OKF document if its header has a `type`. It may also have `title`, `description`, `tags` (a list of strings) and `resource` (a link to the thing it describes). A document's ID is its path in the folder.

The broader decision is recorded in `docs/okf-interchange.md` in the tailnet-sync repository, which is not yet published. In short:

- **The source of truth is files** in one OKF folder on Strix, the always-on Linux machine.
- **Other devices reach the folder** through [Taildrive](https://tailscale.com/kb/1369/taildrive), Tailscale's file sharing.
- **Any app or agent can read and write tags** without Heddly.

## What Heddly is now

Heddly is the tagging app for an OKF folder. OKF makes tags portable. Heddly makes them fast to apply, easy to find and consistent.

| Heddly keeps | Why OKF alone is not enough |
| --- | --- |
| Super+Y, the Mac and Windows pickers, Project Preview, the basket | OKF has no search interface. |
| Cards for files, web pages, email and events | These cannot hold tags themselves. |
| File link repair | OKF stores a link and never checks it. |
| Tag renames and merges, spelling suggestions, the local model | OKF has no tag vocabulary. |
| Safe writes and an offline queue | Several apps and devices write the same files. |
| `summon`, the JSON API and the agent skill | Apps and agents still need one way to open the picker. |

| Heddly drops | Replaced by |
| --- | --- |
| Automerge, tag history and the sync engine | Files on Strix, reached through Taildrive |
| Heddly's own sync through the `tailnet-sync` crate | Taildrive |
| Item IDs | The card's path |
| SQLite as the source of truth | SQLite as a search index that can be deleted and rebuilt |
| Library format versions and sync upgrades | OKF's own `okf_version` |

## Folder layout

Everything lives in one OKF folder on Strix, shared through Taildrive. Use a dedicated share for this folder, not a broad one. Every device that can open the share can read and change every card.

Markdown documents anywhere in the folder are tagged in place. They need no card.

Cards for everything else live under `cards/`, one file each. **Default, to confirm in the pilot:**

| Thing | Card path | `type` | `resource` |
| --- | --- | --- | --- |
| A file in the share | `cards/files/NAME-HASH.md` | `File` | Path relative to the folder root |
| A file on one device | `cards/files/NAME-HASH.md` | `File` | `file://DEVICE/absolute/path` |
| A web page | `cards/web/SLUG-HASH.md` | `WebPage` | The full URL |
| An email | `cards/mail/PROVIDER/ACCOUNT/ID.md` | `Email` | The provider's link |
| A calendar event | `cards/events/PROVIDER/ACCOUNT/ID.md` | `Event` | The provider's link |

`HASH` is a short hash of the `resource`, so two different files with the same name get different cards. An email or event card's path comes from the provider's ID, so tagging the same item twice finds the existing card.

A `file://DEVICE/...` link names the device that holds the file. Other devices show the card and its tags but cannot open the file. That matches Heddly's current behavior. Move a file into the share to make it reachable everywhere.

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

## Writing and offline changes

Several writers share these files: Heddly on each device, Dashtext, agents and you in a text editor. Heddly never overwrites a change it has not seen.

1. **Each change is an operation**, such as "add `quotes` to this card" or "remove `draft`". Heddly does not save a whole copy of the file.
2. **Heddly writes only if the file is unchanged.** It reads the card, applies the operation and writes it back only if the file is still what it read. Otherwise it reads again and retries. Over Taildrive's WebDAV access, this uses a conditional write (HTTP `If-Match`). Other parts of the file, including fields and text Heddly does not understand, are kept exactly as they were.
3. **Offline, operations wait in a queue on the device.** On reconnect, Heddly applies them in order using step 2.
4. **Merging is automatic.** Adding and removing tags gives the same result whatever order devices reconnect in, so most changes need no attention.
5. **Heddly asks you only when**:
   - a queued change targets a card that was deleted or moved, or
   - two devices disagree about the same tag on the same card, one adding it and one removing it.

   Both should be rare for one person. Until you decide, the change stays queued. Nothing is lost.

Offline, search uses the device's last index, and new cards wait in the queue like any other change.

## Search index

Each device keeps a SQLite index of the folder: paths, types, titles, tags and resources. Deleting the index loses nothing. Heddly rebuilds it from the files.

**Open question: where should the index live?** Each device indexing the folder over Taildrive needs no server. However, Taildrive was slow on the Mac in the pilot, and it does not notify devices about changes. Heddly would have to re-list the folder to notice edits. A few thousand cards are probably fine. At 100,000 cards it is likely too slow. The alternative is for Strix to keep the index and answer searches, which adds a small server. Measure before choosing. See experiment 1.

## Tag renames and merges

A rename rewrites the `tags` list of every document that uses the tag, including descendants: renaming `kitchen` to `home/kitchen` also renames `kitchen/quotes`. Heddly records the planned changes first, then applies each one with a safe write. An interrupted rename resumes where it stopped. Running it twice changes nothing more.

Heddly's current aliases, which keep old tag names searchable, have no OKF equivalent. They are dropped for now.

## Email and calendar

An email or event is a card. Its title is the subject or event title, and its `resource` is the provider's own link. An agent with a mail or calendar connector creates the card and opens Heddly's picker for review, as in the [earlier proposal](email-calendar-plan.md#4-capture-through-an-ai-agent). The earlier proposal's sections on identity encoding, sync protocol and database upgrades no longer apply.

**Privacy.** Subjects and event titles now sit in plain files that every device with access to the share can read. They are no longer only in a local database. The share's permissions are the only protection. Give the picker an option to replace the title before saving.

## The existing code

| Part | Fate |
| --- | --- |
| Pickers (Omarchy, Mac, Windows), `summon`, review | Keep. Point them at cards instead of the database. |
| Search, tag suggestions, local model | Keep, reading the new index. |
| File identity and repair | Keep, with local-only identity data. |
| `store/` (Automerge), `sync/`, replication, `tailnet-sync` dependency | Remove after the pilot. |
| JSON API | Move to version 3. Kinds and IDs change meaning. |
| Current libraries | Export once to cards, then retire. |

## First experiments

Use synthetic data in a disposable share on Strix.

1. **Index at scale.** Generate 1,000, 10,000 and 100,000 cards on Strix. From the Mac and the Linux desktop, measure a full index build and a check for changes over Taildrive. **Decides:** whether each device indexes or Strix answers searches.
2. **Round trip.** Tag a shared file, a local file and a web page from Super+Y. Find them from a second device. Have an agent without Heddly find them by reading the folder. Delete the index, rebuild it and get the same results.
3. **Offline merge.** Take two devices offline. Tag the same card on both while Dashtext edits its body on Strix. Reconnect in both orders. The tags must merge, the body edit must survive, and only the add-versus-remove case may ask you.
4. **Rename.** Rename a tag used by 1,000 cards. Interrupt the rename, resume it and confirm every card ends correct.
5. **Email card.** Use the Gmail connector to create one email card through the picker.

If experiments 1–3 pass, build the new storage layer behind the existing pickers. Then export current libraries and remove the old engine.
