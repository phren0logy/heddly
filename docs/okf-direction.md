# Heddly on Open Knowledge Format

**Status: direction agreed, December 19, 2026. Partly piloted.** A first OKF notes mode exists on the unpushed `okf-folder` branch on the XPS. It is described in that branch's `docs/okf-folder.md`, and it uses the shared [`okf-index`](#a-shared-crate-and-the-app) library. Everything else here is proposed. This replaces Heddly's own database and sync engine with ordinary files, copied between devices by [Syncthing](https://syncthing.net/). It also supersedes most of the [email and calendar proposal](email-calendar-plan.md). Earlier storage and sync research stays in `docs/` as history.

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

### A shared crate and the app

**`okf-index` is the shared crate.** It lives in the portable-context-and-interchange repository. Heddly and Dashtext both vendor revision 0e616e2 (version 0.1.1), with checked hashes. It is pure: no file access, database, clock or background process. It covers:

- reading OKF headers;
- Heddly's Unicode tag comparison, so `Work` and `work` match;
- hierarchical tag matching, so `home` finds `home/kitchen`;
- tag counts and an in-memory search of titles, paths and tags.

It has no writing, sync or merge rules. Each app keeps those.

**The Heddly app holds everything else:**

- the pickers and Super+Y;
- the CLI and JSON API for apps and agents;
- the folder walk, its SQLite cache and refresh;
- creating cards and notes, and editing tags;
- file link repair;
- the conflict merge service, run on one device;
- the review list for conflicts and proposals that need a person;
- suggestions, including the local model.

Keep the merge rules in Heddly until a second app needs them. They would fit `okf-index` as a pure function: three versions in, a merged file or a list of conflicting fields out.

Why not the crate alone: only one device should merge conflicts, or merges create new conflicts. File repair, the picker and review also need a running program and a person. Why not the app alone: Dashtext and Heddly must agree on how tags are read and matched, or the same folder shows different results.

Agents need neither part to read tags, since they are plain files. They use Heddly to hand a proposed change to a person for review.

## Folder layout

Everything lives in one OKF folder, copied to every device. Markdown documents anywhere in the folder are tagged in place. They need no card.

Everything else gets a *card*: a short note whose `resource` names the thing. The `okf-folder` pilot already writes cards this way, and this design keeps its format:

- **Name:** `SLUG-HASH.md`, where `SLUG` comes from the title and `HASH` is 8 hexadecimal characters. Two items with the same title get different cards.
- **Location:** the folder root, or a subfolder you choose. The pilot's picker uses an existing `Inbox/` or `Proposals/` folder if there is one. Subfolders such as `cards/web/` are an optional way to organize. Heddly must not require them.
- **Header:** `type: Note`, `title`, `tags` and `resource`, plus an optional body. Heddly stores `resource` as written, trimmed. It does not resolve it.

| Thing | `resource` |
| --- | --- |
| A file in the folder | Path relative to the card |
| A file on one device | `file://DEVICE/absolute/path` |
| A web page | The full URL |
| An email or event | The provider's own link |

To avoid duplicate cards, Heddly looks for an existing card with the same `resource` before creating one.

A file inside the folder is copied to every device, so its card works everywhere. A `file://DEVICE/...` link names the one device that holds the file. On other devices it is inert. They show the card and its tags but never fetch or open the file. Move a file into the folder to make it available everywhere. Large files are copied to every device too. Keep them out of the folder, or exclude them with Syncthing's ignore patterns, unless you want them everywhere.

Cards use only standard OKF fields at first. Information that only matters on one device stays in that device's index, never in the card. Examples are a file's device and inode numbers and its content fingerprint. Add a field to the card only when a real workflow needs it on every device.

Example:

```markdown
---
type: Note
title: Kitchen cabinet quote
tags:
  - home/kitchen
  - quotes
resource: projects/kitchen/quote.pdf
---
```

(Here the card sits at the folder root, so the relative path starts there.)

Heddly's index, settings and caches stay outside the folder, so Syncthing never copies them.

## Writing

Several writers share these files: Heddly, Dashtext, agents and you in a text editor.

**Who may change what:**

- **You edit tags directly.** When you change tags in the picker, Heddly edits the original note or card in place.
- **Agents propose.** An agent's suggestion is saved as a separate draft, with `status: draft` and a `sources` entry pointing at the original, until you approve it. That is how the `okf-folder` pilot handles proposals.
- **Read-only originals get a card.** For a note Heddly cannot or should not edit, such as one owned by another app, Heddly writes a card instead.

**New files and edits take different paths.**

- **New files** use the pilot's method: write to a staging folder, flush to disk, link into place without replacing anything, read back to verify, and keep a journal so an interrupted save can be retried without duplicates.
- **Edits** change only the `tags` part of the header. Every other byte stays as it was, including comments and fields Heddly does not understand. Heddly stops instead of guessing if the header uses a form it cannot edit safely, if the file changed since it was read, or if the file is read-only. Before replacing the file, Heddly keeps a copy of the original outside the folder. Afterwards it reads the result back.

**Limits.** Heddly's own writes take a lock so they don't race each other. Nothing can fully lock out other editors or Syncthing. A final "is it unchanged?" check followed by a rename still leaves a short window, so Heddly must not claim its writes are atomic against other programs. Conflicts that slip through are handled by the merge described next.

**Offline needs nothing special.** Heddly writes the local copy. Syncthing delivers it when devices reconnect.

## Conflicting edits

If two devices change the same file before Syncthing has copied either change, Syncthing keeps one version at the original path. It saves the other beside it as `NAME.sync-conflict-DATE-TIME-DEVICE.md`. Syncthing [does not merge files](https://docs.syncthing.net/users/syncing.html#conflicting-changes). Heddly does, for OKF documents.

**The missing piece: neither side's starting point is known.** A true three-way merge needs the version both sides started from, their *common ancestor*. Syncthing does not record it, and Heddly's last indexed version is not a safe substitute. Example: a card has tags `[a]`. The Mac adds `b`, and Strix indexes `[a, b]`. Meanwhile the XPS, offline and still holding `[a]`, adds `c`. Comparing against `[a, b]` would make the XPS look like it deleted `b`. The merge rules below are built to be safe without a known ancestor.

**Tags: a tag on either side is kept.** A tag is removed only when both versions lack it. This never loses a tag. The cost: a tag removed on one device during a conflict can come back, and you remove it again. A wrongly restored tag is visible. A wrongly lost one is not.

**Other header fields and the body: take a side only when the evidence is clear.** Heddly keeps a short history of the versions it has seen of each document. If one side's value appeared in an earlier version and the other side's value is new, the new value is the change, so Heddly takes it. Otherwise, including when a value was changed back to an earlier one, Heddly asks.

**Some changes affect each other, so Heddly asks** even if each change is clear by itself. Examples: one side changed `resource` while the other changed tags meant for the old target, or one side approved a draft while the other changed its body.

**Heddly asks you** whenever both sides changed the same thing, such as the title or the body. It keeps both versions in a review list. Nothing is lost while it waits. Conflict copies that are byte-identical to the original or to each other are shown once.

**How a merge is carried out:**

1. Copy the original and every conflict copy to a backup outside the folder.
2. Write the merged file to the original path.
3. Read it back and confirm it matches what was merged.
4. Only then delete the conflict copies.

If any file changes during these steps, for example because a new edit arrived, Heddly stops and tries again on the next pass.

**Exactly one device merges.** If several devices merged the same conflict at once, their results could conflict again. A setting names the merging device. By default this is Strix, which is always on and so sees conflicts first. Moving the role to another device is an explicit change of that setting, never automatic. Other devices show a pending conflict until the merged file arrives.

A rename such as `kitchen` → `home/kitchen` rewrites many files on one device. If another device edited one of those files offline, Syncthing reports a conflict for that file, and Heddly merges it as above. Because a tag on either side is kept, the merged card can end up with both `kitchen` and `home/kitchen`. Heddly keeps a record of completed renames and applies them again to every merged file.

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
| Pickers (Omarchy, Mac, Windows), `summon`, review | Keep. The `okf-folder` pilot added a notes mode to all three pickers. It is tested on Linux and macOS, and on Windows only compiled. |
| Search, tag suggestions, local model | Keep, reading the new index. |
| File identity and repair | Keep, with local-only identity data. |
| `store/` (Automerge), `sync/`, replication, `tailnet-sync` dependency | Remove after the pilot. |
| JSON API | Move to version 3. Kinds and IDs change meaning. |
| Current libraries | Retire. They hold nothing worth migrating. |

## First experiments

Use synthetic data in a disposable folder, copied by Syncthing between Strix, the Mac and the XPS laptop over Tailscale.

1. **Automatic conflict merging.** Take the Mac and XPS offline. On the same cards, make every pair of changes: tags added on both sides, added on one and removed on the other, a tag change plus a body edit, two different body edits, and a delete on one side with an edit on the other. Reconnect in every order. Strix must merge everything that is clear, ask about the rest, and create no new conflicts. Phase B adds the cases in the results below.
2. **Round trip.** Tag a file in the folder, a local file and a web page from Super+Y. Find them from a second device. Have an agent without Heddly find them by reading the folder. Delete the index, rebuild it and get the same results.
3. **Rename during an offline edit.** Rename a tag used by 1,000 cards on one device while another device edits 10 of them offline. Every card must end up correct after Strix merges.
4. **Cold index on the Mac and Windows.** Index 100,000 synthetic cards and measure how fast a file change shows up in search.
5. **Email card.** Use the Gmail connector to create one email card through the picker.

If experiments 1–3 pass, build the new storage layer behind the existing pickers. Then remove the old engine.

## Experiment 1 results

**Phase A passed, December 19, 2026.** Three isolated Syncthing 2.2.0 instances ran on Strix, named strix, mac and xps. They connected only over loopback. Mac and xps went offline and edited the same ten cards, then reconnected mac first, xps first, and both together. A [prototype of the merge rules](../bench/okf-merge/README.md) ran on the strix copy.

| Case | Result in all three orders |
| --- | --- |
| Tags added on both sides | Merged |
| Tag added on one side, a different tag removed on the other | Merged |
| Tag removed on one side, another added on the other | Merged. The removal stuck. |
| Tag change plus a body edit | Merged |
| Title change plus a tag change | Merged |
| Unknown header field present on both sides | Merged. The field was kept unchanged. |
| The same change on both sides | No conflict. Syncthing saw identical files. |
| Change on one side only | No conflict |
| Two different body edits | Left for review, as intended |
| Deleted on one side, edited on the other | No conflict. Syncthing kept the edited file. |

After each merge, all three copies settled to identical files with no new conflicts.

**Findings to carry into the design:**

- **Tag order follows the newer version.** Syncthing keeps the newer file at the original path, so the merged list starts with that side's tags. Tag order has no meaning, so this is acceptable.
- **One conflict can leave two identical copies.** In one run, the two body edits left two conflict copies with the same content. Heddly must delete a conflict copy identical to the original or to another copy, and show only distinct versions for review.
- **An edit beats a delete.** If one device deletes a card while another edits it, the card comes back. Deleting a card is therefore not final until every device has seen it. Tell users. Phase B showed it doesn't always happen; see below.

**Limit of phase A: the prototype was given the true common ancestor.** It saved one snapshot before the offline edits and compared against that. A real merger only has what it indexed, which may already include one side's change. The rules above were revised for that after review. One consequence: the "removal stuck" result above would now restore the removed tag. Phase B used a prototype updated to the revised rules.

**Phase B passed, December 19, 2026, with two findings.** Real machines took part: Strix (Linux), the Mac (macOS, Apple silicon) and the XPS (Linux), using Syncthing 2.2.0 over Tailscale. Each machine ran a throwaway Syncthing instance with a new identity and its own config, separate from any other Syncthing setup. Each instance was locked to its Tailscale or loopback address before its first start, with discovery, relays and NAT off. The [updated merger](../bench/okf-merge/README.md) ran on Strix every half second, using only the history it had recorded itself.

"Offline" here means that laptop's Syncthing instance was stopped. The laptops were not actually asleep or off the network. Real sleep and network loss are still untested.

| Case | Result |
| --- | --- |
| Ten pairs of changes, with the Mac reconnecting first and then the XPS first: tags added on both sides; added on one side and removed on the other; tags plus body; title plus tags; the same change on both sides; tags written as `[a, b]`; two body edits; a status change plus a body edit; tags in an unsupported layout; delete versus edit | All clear cases merged in both orders. The two body edits, the status change plus body edit, and the unsupported layout were left for review, as intended. Delete versus edit depended on order (below). |
| Misleading base: Strix recorded the Mac's change before the XPS's offline change arrived | Merged correctly. Tags added on each side were both kept. A new title from the Mac and a tag added on the XPS were both kept. |
| Strix, the Mac and the XPS editing the same card at once | A tag added on each machine: all three merged. A different body on each machine: left for review, with both conflict copies kept. |
| Strix's history deleted between edits | Left for review, as intended. Without history Strix cannot tell which title is new. Both versions were kept; nothing was lost. |
| A device edits a card while Strix is merging it | Strix noticed the change, discarded its write, retried and merged correctly. |
| Delay until a change appears elsewhere, with no forced rescan | 2.5–4.1 seconds |
| Reconnect until all three machines hold identical files | 8–15 seconds |

At the end, all three machines held byte-identical files. The checks above compared parsed fields and tag sets, separately from byte equality. Every merge first saved a backup of the original and the conflict copies on Strix: 75 backups in all. Each test machine deleted its folder and Syncthing afterwards and confirmed that nothing was left running.

**Finding 1: delete versus edit is unpredictable.** The Mac deleted the card and the other laptop edited it. In the XPS run, with the Mac reconnecting first, the edited card survived, as in phase A. With the XPS reconnecting first, the card ended up deleted and the edit survived only as a conflict copy. In the Windows run, the card ended up deleted in both orders. So the outcome depends on timing, not only on order. When the card was deleted, Strix left it for review as "original missing."

Recommendation: keep that case in review, and don't restore the card automatically. The edit is safe as long as the conflict copy is kept and shown in review, where one choice brings the card back. Restoring automatically would undo deletes people meant. Sometimes Syncthing itself keeps the edited card, and then Heddly can't see that a delete happened. Tell users that a delete is final only after every device has seen it.

**Finding 2: names differing only in case break the Mac and Windows.** When two cards named `case.md` and `Case.md` existed, the Mac and Windows each kept only one. Syncthing reported an error on both and stopped syncing that file until one card was removed. Linux kept both. Heddly must refuse to create a card whose name differs from an existing one only in case, and must report any such pairs it finds.

**Windows leg, December 21, 2026.** The run was repeated with Windows (64-bit, Syncthing 2.2.0) in place of the XPS: Strix, the Mac and Windows. It added a test where Windows keeps a card open, as an editor might, while Strix changes it. Every case matched the XPS run except delete versus edit (finding 1). Changes appeared elsewhere in 2.5–3.8 seconds, and all three machines ended with byte-identical files. Both laptops deleted their test folders and Syncthing afterwards.

**Finding 3: a file open on Windows delays syncing.** While the card was open, Windows could not replace it and reported "being used by another process." The new version arrived about 69 seconds after the change, roughly 45 seconds after the file was closed, because Syncthing retries on a timer. Nothing was lost and no conflict copy was made. On Linux the same test applied at once. Heddly on Windows must expect updates to open cards to lag, and must not treat the error as a conflict.

**Still untested:** real sleep and network loss, a Strix failover to another merging device, and large folders.
