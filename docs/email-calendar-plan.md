# Tagging email and calendar events

**Status: largely superseded, December 19, 2026.** Heddly is moving to [OKF files](okf-direction.md). Email and events become cards. Capture through an agent (section 4) and the connector check still apply. The identity encoding, titles and upgrade sections do not.

**Original status: proposal, revised December 14, 2026.** Nothing here is built yet. See the [roadmap](roadmap.md). This version replaces a first draft that identified email by its `Message-ID` header. Two independent reviews showed that the available Gmail connector cannot read that header, and that the draft had no upgrade path for sync. The [changes from the first draft](#changes-from-the-first-draft) are listed at the end.

**Goal.** Tag an email or a calendar event like a file or a web page. A search for `home/kitchen` should show the contractor's quote, the supplier's web page, the delivery email and the site visit on the calendar.

**Scope for the first version.**

| Service | Email | Calendar |
| --- | --- | --- |
| Gmail and Google Calendar | Yes | Yes |
| Microsoft 365 (Outlook) | Yes | Yes |
| Apple Calendar | — | Only events from Google or Microsoft 365 calendars, which are covered through those services |

Out of scope: Apple Mail, iCloud calendars (including a shared family calendar, which you keep viewing in Apple Calendar), and Windows. Windows cannot yet show an agent's proposal for review (see [agent workflow](agent-workflow.md#ask-for-review)).

## The approach

1. **Identity.** Email uses each provider's own message ID. Events use the calendar standard's event ID, so an invitation that appears in both your Google and Microsoft 365 calendars becomes one item.
2. **Link.** Heddly stores the direct web link the connector returns. Pressing Enter opens it.
3. **Title.** Heddly stores the subject or event title so results are readable. You can edit it before saving.
4. **Capture.** An AI agent running on your computer reads the item with its own mail or calendar connector and opens Heddly's picker. You confirm. Heddly never connects to your mail or calendar and stores no passwords for them.

A *connector* is the tool an AI agent uses to read a service, such as the Gmail connector in Claude. A *link* here is an ordinary `https://` address that opens the item in the browser.

## 1. Identity

An item's identity is the text Heddly uses to recognize it. Heddly treats two references as the same item only when the kind and the text match exactly ([sync rules](sync.md#same-item-tagged-on-different-devices)).

### Email: provider ID

The identity is `PROVIDER:ACCOUNT/ID`:

- `PROVIDER` is `gmail` or `outlook`.
- `ACCOUNT` is the mailbox's email address in lowercase. Provider message IDs are only unique within one mailbox.
- `ID` is the provider's message ID, exactly as returned.

Example: `gmail:me@example.com/18c2f0a7b3e4d5f6`.

**Gmail.** Google documents a message's `id` as immutable: it stays the same when you archive, label or move a message. Verify that the connector's `id` is this same value.

**Microsoft 365.** By default, an Outlook message ID changes when the message moves to another folder ([message resource](https://learn.microsoft.com/en-us/graph/api/resources/message?view=graph-rest-1.0)). Microsoft also offers [immutable IDs](https://learn.microsoft.com/en-us/graph/outlook-immutable-id), which do not change on a move. Use only immutable IDs. If the Microsoft 365 connector cannot return them, Outlook email is not supported until it can.

**What this gives up.** The same email in two of your mailboxes, such as a quote forwarded from Gmail to your work address, becomes two items. Both show up in search with their own tags. That is acceptable because most email lives in one mailbox.

**Message, not thread.** Each item is one message. A later reply in the same conversation is not tagged automatically. Tagging whole conversations is a possible later addition, since both services have conversation IDs.

### Events: the calendar standard's event ID

iCalendar is the standard format calendar services use to exchange events. Each event has a `UID` that invitations carry to every invitee. Using it means an event in both of your calendars becomes one item.

**Series and single occurrences.** Tagging a repeating event tags the whole series by default. Tagging one occurrence also stores that occurrence's original start: the start it had before anyone moved it.

**Encoding.** A `UID` can contain any character, so the identity is written in a fixed way:

- The `UID` is percent-encoded: every byte except letters, digits, `-`, `.`, `_` and `~` is written as `%` and two uppercase hexadecimal digits.
- A series is the encoded `UID` alone.
- An occurrence adds `#` and the original start: `20270115T170000Z` (UTC, Coordinated Universal Time) for a timed event, or `20270115` for an all-day event.

**Reading the `UID`.**

| Service | Series `UID` | Occurrence's original start |
| --- | --- | --- |
| Google Calendar | `iCalUID`, shared by every occurrence ([events](https://developers.google.com/workspace/calendar/api/v3/reference/events)) | `originalStartTime`: `dateTime` converted to UTC, or `date` for all-day |
| Microsoft 365 | The series master's `iCalUId`, found through the occurrence's `seriesMasterId` | `originalStart`, already in UTC |

Do not use Microsoft's `uid` field. It exists only in the beta version of the Microsoft Graph API. In the stable version, `iCalUId` differs for every occurrence, which is why the series master is needed.

**Known ways an event tag can be lost.** Document these for users:

- If the organizer moves the whole series to a new time, each occurrence's original start changes. Tags on single occurrences no longer match. Tags on the series still work.
- Editing "this and following events" in Google Calendar is reported to split the series into a new event with a new `UID`. A series tag then covers only the earlier part.
- Microsoft 365 reports an all-day occurrence's start as a time, not a date. A single all-day occurrence may not match across the two services. Whole-series tags are unaffected.

**Fallback.** If the connector check below shows that Microsoft 365's series `iCalUId` does not match Google's `iCalUID` for the same invitation, use provider IDs for events too, in the same form as email.

## 2. Link

The connector returns a direct link when the agent reads the item: Gmail's `viewUrl`, Google Calendar's `htmlLink` and Outlook's `webLink`. Heddly stores it with the item and opens it in the browser when you press Enter.

- Accept only `https://` links on the provider's own hosts. Treat the link as data. Never run it.
- The link is a hint, not part of the identity. If it stops working, for example after the email is deleted, the item stays with its tags. Heddly shows **Link unavailable** and copies the identity so you can search for it.
- A merged event can hold one link from each service. Show the one for the service this device used most recently. Otherwise show the first.
- A Gmail link may open the wrong account if you are signed in to several in one browser. That is a browser limit. Note it in the docs.

## 3. Title

Heddly items have no titles today. Without one, an email result would show only an ID.

- Only `email` and `event` items get a title in this version.
- For email, the title is the subject. For an event, it is the event title. The event's date is stored separately, so it can be shown and sorted.
- The picker shows the title before you save. You can edit it, for example to shorten a confidential subject.
- Heddly removes control characters and text-direction override characters, and limits titles to 200 characters. Subjects are chosen by the sender.
- Titles are searchable and shown in results. They are never returned to agents, and they are never sent to an embedding server for suggestions.
- A title is not part of the identity. Tagging the same item again updates it.

**Which title wins.** Each item ID has at most one title. When two devices change the same item's title while offline, Automerge keeps one of the two values. Automerge is the library that merges edits between devices. It chooses the same value on every device, though not necessarily the later edit. When two devices tag the same event separately, each item keeps its own title. Search shows the title of the item already on this device.

**Privacy.** Titles sync to your other devices. Until now, Heddly has synced tags and references but no content.

- Sync keeps a full history, so an edited or removed title remains in that history on every device. It cannot be recalled.
- Show this in the picker the first time you tag an email, with an option to keep titles local. A local title stays in this device's search index and never syncs. Other devices show the identity instead.
- Update the [sync docs](sync.md) and the README warning before release.

## 4. Capture through an AI agent

A cloud agent cannot open Heddly's picker. This requires an agent running on the same computer, with a mail or calendar connector and the Heddly CLI. For example, Claude Code with the Gmail connector. Supported in the first version on Linux with Omarchy and on macOS, which already support review.

1. You ask, for example: "Tag the email from the cabinet supplier about delivery as `home/kitchen`."
2. The agent finds that one item. If more than one matches, it asks which one you mean. It reads only what it needs: the ID, account, link, subject or title, sender and date.
3. The agent checks the proposed tag names with `suggest`, as the [Heddly skill](../integrations/agents/heddly/SKILL.md) already requires.
4. The agent sends everything to the picker as JSON on standard input. It never puts any of it in command-line arguments. Message IDs and subjects are chosen by the sender and may contain characters a shell treats specially.

   ```sh
   heddly summon capture --review
   ```

   ```json
   {"kind":"email","target":"gmail:me@example.com/18c2f0a7b3e4d5f6",
    "link":"https://mail.google.com/mail/u/0/#all/18c2f0a7b3e4d5f6",
    "title":"Cabinet delivery","sender":"orders@supplier.example",
    "date":"2026-12-10","suggestions":["home/kitchen"]}
   ```

5. The picker shows the title, sender, date, account and the proposed tags, with **Open to check** for the link. You confirm, edit or cancel. Cancelling saves nothing.

**Why the picker shows the sender and date.** The agent reads untrusted email. A message could contain instructions that lead the agent to pair a believable subject with the wrong message. Heddly cannot check that pairing. Showing the sender, date and an **Open to check** link lets you check it.

**What the agent learns from Heddly.** Only what it already learns today: tag names from `suggest`, and whether the dispatch succeeded. Heddly never returns other items' titles, links or identities to an agent.

**Without an agent**, the CLI accepts the same JSON on standard input: `heddly capture`. It is meant for testing and scripts. Gathering IDs by hand is tedious.

## 5. Upgrade and compatibility

Both reviews found this missing from the first draft. Today, a device that receives an unknown item kind or record type rejects the whole exchange ([replication.rs:144](../src/store/replication.rs)). So:

- **Sync.** Adding `email`, `event`, titles and links is a new sync protocol version. Like the 0.9 upgrade, it moves to a new sync namespace (`heddly/3`). Devices on the old version stop exchanging with upgraded devices until they upgrade too. They do not corrupt anything. Document the upgrade order and require a backup first, as in the [upgrade notes](sync.md#upgrade).
- **Database.** Writing the first title, link or new item kind advances the database format. Older binaries refuse to open it. Rolling back needs the backup made before the upgrade.
- **Merging.** Add `event` to the kinds that merge across devices ([assignments.sql](../src/store/assignments.sql)). Add `email` as well, so one Gmail message tagged on two devices becomes one item.
- **Local API.** Stay on version 2. Add capabilities `email_items`, `event_items` and `capture_review`. Apps that ignore unknown kinds keep working. Update the kind lists in the [API docs](app-integration.md), the [agent workflow](agent-workflow.md) and the skill.

## Before building: check the connectors

Everything above depends on what the connectors actually return. Check this first, with real accounts and the connectors you will use.

| Connector | Status | Needed |
| --- | --- | --- |
| Gmail (Claude) | Checked December 14, 2026: returns `id`, `viewUrl`, subject, sender and date. Not the `Message-ID` header. | Confirm `id` is the immutable Gmail ID and the account address is available. |
| Google Calendar | Not checked | `iCalUID`, `originalStartTime`, `htmlLink`, title, start, account |
| Microsoft 365 mail | Not checked | Immutable message ID, `webLink`, subject, sender, date, account |
| Microsoft 365 calendar | Not checked | `seriesMasterId` and the master's `iCalUId`, `originalStart`, `webLink`, account |

Then test these cases, checking both that matching items merge and that different items stay apart:

- **Email:** archive, relabel and move a message, then tag it again. Same item. Two messages with the same subject: different items. Two Gmail accounts: different items. A deleted message: link unavailable, tags kept.
- **Events:** an invitation from Google to Microsoft 365 and the reverse, for a one-time event, a weekly event and an all-day event. Move one occurrence, cancel one, edit "this and following", and change the time zone across a daylight saving change.
- **Capture:** the agent picks between two similar messages, the user edits the title, the user cancels, and a message whose body tries to instruct the agent.
- **Sync:** an upgraded device and an old device, and two devices editing one title offline.

**If the Microsoft 365 connector cannot return immutable message IDs,** ship Gmail and both calendars first.

## Build order

1. Check the connectors and run the event identity tests.
2. Add the new sync protocol, database format, `email` kind, links and titles.
3. Add `capture` and `summon capture --review` with the picker changes, plus the Gmail steps in the skill.
4. Add the `event` kind and calendar steps.
5. Add Microsoft 365 mail once immutable IDs are confirmed.

## Deferred

- Tagging whole conversations.
- Merging the same email across mailboxes by `Message-ID`, if a connector exposes it later.
- Windows, after it supports review.
- iCloud calendars, through the Mac app's built-in calendar access.
- Add-ons inside Gmail, Outlook or Calendar.
- Heddly fetching or refreshing titles itself.

## Changes from the first draft

Claude Fable 5.2 and GPT-6.3 Astra reviewed the first draft independently. Their main findings and what changed:

- **Email identity.** The Gmail connector cannot read `Message-ID`, and the header is less reliable than claimed. Changed to provider IDs plus a stored link.
- **Upgrade path.** Old devices would reject the new data. Added [section 5](#5-upgrade-and-compatibility).
- **Titles.** "Most recent wins" was not possible with Automerge or with separate item IDs. Replaced with the rule above. Titles are now editable, cleaned, limited to email and events, local by choice, and kept out of agent results and embedding requests.
- **Microsoft events.** `uid` is beta-only. Changed to the series master's `iCalUId`.
- **Occurrences.** Added a defined encoding, an all-day form and the known ways a tag can be lost.
- **Opening.** Replaced subject search and calendar-by-date with the connector's own link.
- **Capture safety.** Input moves to standard input. The picker shows the sender, date and an **Open to check** link. Windows and cloud agents are explicitly out of scope.
- **Testing.** The check now starts with the real connectors and includes cases that must fail to match.
