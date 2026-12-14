# Add Heddly to an application

Use the shared Heddly overlay for editing and reviewing suggestions across applications. Keep object selection, content consent and save timing in the host app. Reuse existing tags and let users combine them before offering to create a new name.

On macOS, invoke `Heddly.app/Contents/Helpers/heddly` inside the installed bundle for `summon` and the JSON API. Each `summon` request opens a separate [native panel](../integrations/macos/README.md#finder-and-application-handoff) using the caller’s library. The panel starts no sync runner. The desktop scripts, basket, hardware bridge and Project Preview below apply to Linux.

On [Windows](../integrations/windows/README.md), install `HeddlyPicker.exe` beside `heddly.exe`. Use `heddly.exe summon browse` for search or `heddly.exe summon file PATH` for editing. Each call opens a separate panel without starting the tray app or sync. Keep paths as separate arguments. Check `capabilities` before sending excerpts. Windows supports manual editing only.

| Goal | Smallest integration |
| --- | --- |
| Tag a local file from a file manager | Use **Open With → Edit Tags in Heddly** or run `heddly-desktop` with one absolute path. |
| Tag a web page, find a file or pick a save location | Launch `heddly-desktop` without arguments. [Desktop setup](../integrations/desktop/README.md) includes the optional shortcut. |
| Use the keyboard editor from a terminal | Run `heddly pick KIND TARGET`. A graphical app needs to launch it in a terminal. |
| Open the shared editor or review recommendations | Use [the shared picker](#shared-picker) with the saved object’s identity. |
| Let users collect a saved object for group tagging | Open the shared editor. Ctrl+B adds the reference to the [basket](../integrations/omarchy/README.md#basket). No app-side queue or new API call is required. |
| Show assigned tags inline or apply a confirmed batch | Call `heddly api` with one JSON request. |
| Find a project without disclosing references | Use [bounded discovery and item review](agent-workflow.md). |
| Find all matching items | Run `heddly find [--exact] [TAG ...]`. Parse one JSON object per line. Limit the results you display to targets your app owns. |
| Connect a specific app | See the [Dashtext actions](../integrations/dashtext/README.md) and [Folio details provider](../integrations/folio/heddly/details). Both use the same interface. |

## Recommended app workflow

See [who owns what](product.md#who-owns-what) for the responsibilities of the host app, Heddly and optional integrations.

1. Save the object in your app first. Give it a durable identifier that stays the same after app sync and restart. For example, a calendar event might use `org.example.calendar:personal/event-42`. Include the workspace when IDs can repeat. Never reuse a retired ID for a recovery copy.
2. Add a **Tags…** action that opens the [shared picker](#shared-picker). For the calendar example, run `heddly summon app org.example.calendar:personal/event-42`. Keep the object fixed during the handoff. Let the shared picker handle confirmation, keyboard shortcuts, accessibility and optional devices.
3. Refresh inline tags with `get` when the view regains focus or the user reloads it. Dispatch success means the launch was requested. The user can still cancel. Never infer a save from the process exit code.
4. Let Heddly run [its own sync](sync.md). Your app continues syncing its own documents. It does not need the transport crate, another listener, a pairing screen, access to the Heddly database or a second copy of Heddly assignments. Keep any app-native tags separate unless users explicitly import them.

**Default sharing matters when choosing a target.** The Omarchy plugin and Mac menu bar app enable sync by default for the standard library. A reference saved through any app can reach eligible devices owned by the same Tailscale user. This includes existing items when sync starts. Use opaque, non-secret IDs. If your app provides a share link containing credentials or a temporary access token, use a stable app ID instead. Never enable sync or change exclusions on a user's behalf. Recommendation permissions are separate from sync.

## First call

The user installs the executable and initializes a library once with `heddly init`. On Linux, the default is `$XDG_DATA_HOME/heddly/library.db`, with `~/.local/share` as the default data directory. An explicit `--db PATH` overrides `HEDDLY_DB`, which overrides the default. Use the same library as the desktop session. A missing library is an error. Never create a different library silently.

Run this example from the repository root with Rust and Python 3. It uses a fresh private database that is removed on exit.

```sh
cargo build --locked
PATH="$PWD/target/debug:$PATH" python3 examples/heddly_client.py
```

The [Python client](../examples/heddly_client.py) uses only the standard library. The same contract works from any language that can start a process, write to standard input and read standard output.

## Shared picker

For an agent proposing existing tags on an item found by ID, use [item review](agent-workflow.md#ask-for-review). It accepts suggestions only. Keep the host application workflow below for editing a known target or reviewing an authorized excerpt.

For ordinary editing invoke one of these commands directly with an argument array. A Dashtext launch takes a bare UUID from the default library. The API instead uses the full `default:UUID` reference.

```sh
heddly summon draft 01234567-89ab-4cde-8fab-0123456789ab
heddly summon file /absolute/path/to/document.pdf
heddly summon url https://example.org/article
heddly summon app calendar:meeting-42
```

Before sending any context, query `heddly api` with `{"version":2,"op":"capabilities"}`. The `features` array reports binary support. It does not check the running shell or model. If `draft_review` is missing or the operation is unknown, offer ordinary editing without context. A matching overlay and worker are required. On desktops without the overlay use the shared terminal picker where supported.

For a saved item, append `--review` to any command above. Write **one** UTF-8 JSON object to stdin, at most 65,536 bytes, then close stdin. Each line below is a separate alternative.

```text
{"context":{"title":"Estimate","text":"Replacement cabinets and countertops"},"prefill":["inbox"]}
{"suggestions":["home/kitchen/renovation","finance/estimates"]}
{"prefill":["work/clients","review"]}
{}
```

- Include `context` only after the user has explicitly requested suggestions. Use the same limits as [recommend](#semantic-recommendations). Do not run inference on every keystroke. If disabled, busy, unavailable or without a match, the editor still allows manual edits.
- Alternatively, supply up to five existing names in ranked order via `suggestions`. The launcher resolves Unicode-equivalent spellings to current names and rejects unknown names. Omit both fields to skip inference.
- Optional `prefill` stages up to 64 typed names alongside saved tags. A prefilled name can be new. Nothing is assigned until confirmation. Save Quick Capture locally first so it has a stable ID.
- When capabilities include `async_review`, the launcher returns after the initial private handoff. Suggestions arrive independently. Older builds may wait for inference. Neither waits for the user to save. Launch asynchronously. On return, refresh tags when the app regains focus. Never replay an edit on a timeout. The reference and library path can appear in process arguments. The excerpt, prefill and suggestions stay out of those arguments.
- On macOS, **Option+1** through **Option+5** or a click toggles suggestions. Return toggles a tag row, Command+Return saves and Esc discards.
- On Omarchy, Alt+1 through Alt+5 toggle numbered suggestions without changing their order or the typed prefix. Click is equivalent. F6 enters or leaves suggestion navigation. Use Left, Right and Space there. In the input field Space types a space. Arrows choose a completion. Tab or Enter accepts it. Enter with an empty field saves. Esc discards the review.
- The picker handles [optional keypad input](review-bridge.md). Apps need no device code or additional permissions.

For a disposable recording-shell test, read newline-delimited JSON from `/tmp/<ticket>/labels` until EOF. The first line includes `prefill`, `names`, `unavailable` and `pending`. Only when `pending` is true, keep the connection open for a second line with `names` and `unavailable`. Closing early cancels delivery. Excerpt text stays out of this handoff. This is an internal test interface. Production clients call `summon`.

## Choose an identity

Always use the same kind and target for the same object across devices. [Independent assignments to identical references](sync.md#same-item-tagged-on-different-devices) appear together, except for files. Heddly item IDs can differ by device. Resolve the local ID before review or removal and keep your own portable object ID. Saved references travel with the assignment history. Send a reference, never a file's contents, draft body, selected text or credentials.

| kind | target | Identity rules |
| --- | --- | --- |
| `file` | `/home/alex/Quotes/kitchen.pdf` | Existing regular file, preferably an absolute UTF-8 path. Resolve file URIs to paths first. The CLI canonicalizes symlinks. Unix device and inode changes block edits until reviewed. |
| `url` | `https://example.org/catalog?q=sink#sizes` | HTTP or HTTPS without embedded credentials or whitespace. Exact spelling, query order and fragments are significant. Avoid private tokens. |
| `draft` | `default:01234567-89ab-4cde-8fab-0123456789ab` | Dashtext library alias and saved draft UUID. Only `default` maps to the active Dashtext profile for opening. The API validates syntax and does not launch Dashtext. |
| `app` | `org.example.calendar:personal/event-42` | Stable application namespace, colon and nonblank external ID. The namespace accepts ASCII letters, digits, dots, underscores and hyphens. Both parts are case-sensitive. |

Use an app-owned reverse domain as the namespace. Include an account or workspace ID when object IDs are only unique within that scope. Avoid mutable titles, row positions, access tokens and transient window IDs. An app reference is opaque. Heddly never executes it. To share tags on a file across applications, use the same `file` identity instead of assigning each app a new reference.

Moving a file does not relink it. Do not treat a replacement at the same path as the original. Heddly can verify a matching copy at the original absolute path. A different path needs an explicit local link. A draft or application must already have a durable ID before the first call.

## Project preview from an app

For cross-app discovery, launch `heddly summon browse`. On Omarchy the user can press Ctrl+P to choose a tag or preview pinned tags. [Project preview](../integrations/omarchy/README.md#project-preview) uses existing assignments. Apps need no project schema or additional permissions. A generic `app` reference stays visible without a launcher. Never embed executable commands in a target.

## Resolve synced items

An app may receive the document first or the reference first. `get` works using the original stable app ID. A valid ID with no local assignments returns an empty array. Do not clear assignments on other devices in response. For Dashtext use the saved UUID with the same library alias. A missing, trashed or inaccessible draft may still have tags. A restored copy with a new UUID is a different object.

Use `heddly find TAG` to list matching items. Read one JSON object per line and ignore unknown fields. Check the kind, exact namespace, account and local access before displaying or opening any object. Resolve app IDs through your own object store. Treat incoming values as data and never execute them. A `reference` status does not guarantee that the app has downloaded the object.

For `"status":"unbound"`, the local `target` is null. An optional `hint` is the remote reference and can help the user identify an item. Never use it as a verified local path. On Omarchy offer `heddly summon browse` for [manual linking](sync.md#link-a-remote-result). Heddly checks file fingerprints on sync and prevents replacing another binding. If two items claim the same local target, inspect both before taking action. Do not auto-create a second assignment to work around a missing file.

## Process contract, version 2

The local JSON API remains at version 2. Version 1 requests are rejected. The sync protocol and the on-disk format have independent versions. See the [upgrade notes](sync.md#upgrade) before rolling back a binary. Use `counts` for the old vocabulary with counts. Every `tags` field now contains display strings.

1. Start the executable with the argument array `["heddly", "api"]` or `["heddly", "--db", path, "api"]`. Use a trusted executable and no shell interpolation. Run off the UI thread.
2. Write **one UTF-8 JSON object** to stdin and close it. The whole request, including whitespace, must fit in 65,536 bytes. No length prefix or persistent connection is used.
3. Drain stdout and stderr and wait for exit. Successful requests return status 0 and one JSON object with `"version":2` and `"ok":true`. Check both. Ignore additional response fields.
4. A rejected API request returns nonzero and normally a JSON object such as `{"version":2,"ok":false,"error":"unsupported API version"}`. Launch failures, crashes and invalid CLI arguments can have no JSON. Treat error text as a human explanation. Do not parse it as a stable code.

Each line below is a **separate invocation**. The examples form a sequence against an empty database.

```jsonl
{"version":2,"op":"create","name":"Today"}
{"version":2,"op":"edit","kind":"app","target":"org.example.calendar:personal/event-42","add":["Today","Home/Kitchen"]}
{"version":2,"op":"get","kind":"app","target":"org.example.calendar:personal/event-42"}
{"version":2,"op":"rename","old":"Today","new":"Next"}
{"version":2,"op":"edit","kind":"app","target":"org.example.calendar:personal/event-42","add":["Review"],"remove":["Next"]}
{"version":2,"op":"tags"}
{"version":2,"op":"counts"}
{"version":2,"op":"suggest","query":"today","limit":5}
{"version":2,"op":"get","kind":"app","target":"org.example.calendar:personal/event-42","query":"ho"}
```

Example responses in order. The item UUID varies.

```jsonl
{"version":2,"ok":true}
{"version":2,"ok":true,"item":"081639b0-6b49-4845-bff1-d20f8c094100","tags":["Home/Kitchen","Today"]}
{"version":2,"ok":true,"tags":["Home/Kitchen","Today"]}
{"version":2,"ok":true}
{"version":2,"ok":true,"item":"081639b0-6b49-4845-bff1-d20f8c094100","tags":["Home/Kitchen","Review"]}
{"version":2,"ok":true,"tags":["Home/Kitchen","Next","Review"]}
{"version":2,"ok":true,"counts":[{"name":"Home/Kitchen","items":1},{"name":"Next","items":0},{"name":"Review","items":1}]}
{"version":2,"ok":true,"suggestions":["Next"],"exact":"Next"}
{"version":2,"ok":true,"tags":["Home/Kitchen","Review"],"suggestions":["Home/Kitchen"],"exact":null}
```

### Operations

| op | Fields beyond version and op | Effect |
| --- | --- | --- |
| `capabilities` | None | Read-only. Returns platform-dependent `features`. Check for `find_kind` before filtering by kind and `item_review` before handing off an item. |
| `tags` | None | All current display names, including unused tags. |
| `counts` | None | Current names with distinct item counts. |
| `find` | One to eight `tags`, optional `limit`, `exact` and `kind` | With `find_kind`, restrict to `file`, `url`, `draft` or `app` before the limit and `more` check. [Matching items](agent-workflow.md) with IDs, kinds, status and one display name per filter. No paths, URLs or host lookups. |
| `suggest` | `query` string, optional `limit` | Bounded prefix matches in `suggestions` and the matching display name in `exact`, or null. |
| `recommend` | Either `query` or `context`, optional `limit` | [Optional semantic suggestions](#semantic-recommendations) for an idea or an excerpt. |
| `create` | `name` string | Create an unused tag. An existing name or alias is a no-op. Assignment also creates missing tags. |
| `get` | `kind`, `target`, optional `query` and `limit` | Current display names on one item. Include `query` to receive suggestions too. An unknown valid reference returns an empty array. A missing file or changed file identity is an error. |
| `edit` | `kind`, `target`, optional `add`, `add_existing` and `remove` arrays of strings | Atomically add and remove assignments for one item. At least one array must be nonempty. Returns the resulting `tags` from that transaction and the item UUID, or null for the UUID when removing from an unknown reference. |
| `rename` | `old`, `new` strings | Change a name **across the library**. The previous name remains searchable. Confirm this scope with the user. An unknown old name or a collision with a different tag fails. |

Prefix suggestions from `suggest` and `get` match the start of a name or previous name. Each matching tag appears once under its current name. Exact matches come first, then more frequently assigned tags, then alphabetical order by normalized name. An empty query returns popular tags. The default limit is 20. Use 1 through 100 and always include `query` with `limit`. Use `exact` to recognize an existing tag without implementing case folding yourself.

Names are Unicode NFC with case-insensitive lookup and trimmed slash segments. No empty segments, control characters or commas. A leading hash is literal. Use the returned spelling in your UI. `home` matches `home/kitchen` in searches. Edits and renames address individual tags. Renaming a parent leaves descendants unchanged.

### Duplicates and offline edits

Independently created equivalent names can appear as `Work ⟦ab12cd34⟧` and `work ⟦ef56ab78⟧`. Show the complete returned strings. The suffix distinguishes two tag IDs temporarily. Never strip it, generate one, or store it as a permanent identifier. A lookup for an ambiguous spelling has `exact: null` even when matching choices exist. Do not automatically create a tag based on that field alone.

Use `add_existing` for a reviewed selection. If a merge, rename or sync makes it stale, reload the selection and ask the user to review it again. Show users **Super+Y → Ctrl+K → Manage tags** for global renames and merges. A merge carries later offline assignments to the destination. A failed or missing lookup never requests deletion.

### Semantic recommendations

Use an explicit user action. Send one of these requests through stdin to `heddly api` and close stdin. Only send content the user has chosen to share with the configured provider. Heddly users can authorize an embedding server for searches and separately for document excerpts. Offer a way to omit context in your app. No draft ID or file path is needed.

```jsonl
{"version":2,"op":"recommend","context":{"title":"Estimate","text":"Replacement cabinets and countertops"},"limit":5}
{"version":2,"op":"recommend","query":"car repair"}
```

The trimmed `query` is limited to 512 UTF-8 bytes. For `context`, supply `title`, `text` or both. Their trimmed contents joined by a newline must fit in 2,048 UTF-8 bytes. Empty input is rejected. Use a limit from 1 to 20. The default is 5.

```json
{"version":2,"ok":true,"available":true,"suggestions":["home/kitchen/renovation"]}
```

The ranked strings are existing full tag paths. An empty array with `available:true` means no match. Off, missing, busy or failed inference returns `available:false` with an empty array. Invalid requests return `ok:false`. Older v2 clients may reject the operation. Keep ordinary prefix search working in all cases. Run asynchronously, allow up to 100 seconds for initial indexing and discard stale results after the user changes drafts. Never assign a suggestion without confirmation. Apply only the chosen changes through `edit`.

See [local model setup and data handling](semantic-suggestions.md). The [synthetic Dashtext-style check](../tests/semantic.rs) (`model_pilot`) demonstrates a positive example and a no-match control without reading any drafts.

### Editing without losing another app's changes

For reviewed names, use `add_existing` after checking the feature flag. Ordinary `add` can create new names. Both can appear in one request.

```json
{"version":2,"op":"edit","kind":"app","target":"calendar:meeting-42","add_existing":["work/clients"],"add":["review"],"remove":["inbox"]}
```

Every guarded name must still be the exact current display name when the transaction runs. Missing, ambiguous or renamed tags fail the whole edit, including typed additions and removals. Refresh and ask the user to review again. Never retry a failed guarded name as a plain addition.

Load `get` with `"query":""` when opening your editor. Display `tags` as the selection and `suggestions` as choices. Keep a copy of the original selection. On Save, send only names the user added or removed in one `edit`. Do not clear everything and re-add it. Tags another app added in the meantime remain untouched. Use the returned `tags` after success. There is no change subscription. Refresh on focus or explicit reload.

Adding an already active tag and removing an absent assignment are safe no-ops. Supplying the same tag in both lists, even through an existing alias, rejects the edit. Conflicting writes to the same assignment are serialized locally. No compare-and-swap or request receipt is exposed. On a timeout after writing the request, the commit may have completed. Reload before retrying. Keep unsaved choices visible if a request fails.

### Save dialogs and file browsers

For an in-app Save As dialog, collect tags alongside the destination and keep them in memory until the document save succeeds. If cancelled, send nothing. After the final write or atomic rename, submit the final path with `edit`. If tagging fails, report “File saved, tags pending” and retry only the tag call. Never repeat the document save to retry tagging. A replaced inode may need a user decision. Apps with stable document identities can instead use an `app` reference.

In a file browser, call `get` for the selected file. Ignore stale replies after selection changes. Refresh the tag display after edits. The current API commits one item at a time, so present partial failures separately for multi-selection. A generic Open With action and the shared menu work without a file-browser extension. The optional Folio plugin adds inline details.

### Access and privacy

This is a local, same-user interface. The JSON API uses stdin and stdout. The independent sync worker listens on the Tailscale interface when enabled. Local reviews and warm inference use private Unix sockets. There are no per-app permission prompts. Namespaces prevent accidental ID collisions and provide no access control. A trusted client with library access can rename tags across all apps. Do not expose this interface directly to untrusted web content. Sandboxed apps need an approved host integration or an explicit user handoff. A sandbox may have its own XDG directory.

The pilot database is unencrypted. Keep paths, tag names, URLs and responses out of logs. Use stdin for sensitive inputs. Reserve command-line arguments for non-sensitive references. Never open the SQLite file directly, copy a live database for sync, or store app commands in an item reference. Full saved URLs, file paths, app identifiers, draft references and tag history can contain personal data and sync by default. File bytes, draft bodies and review excerpts stay out of the sync protocol.

### Integration acceptance checks

Use an explicit disposable `--db` for local checks. Never pass an actual document to a test provider. The [two-host harness](../integrations/sync/check.py) exercises synthetic IDs, offline merges and retry against a named peer.

- Save an item, open the shared editor, cancel, and verify `get` is unchanged. Confirm one edit and verify the exact resulting selection after focus returns.
- Test an unavailable executable, disabled suggestions, an unknown capability and an offline peer. Document editing must remain usable.
- Exchange the same ID on two devices. Test the document arriving both before and after its tags. Verify that a different account, a recycled ID and a missing file never open the wrong object.
- Create equivalent names offline. Confirm both choices are visible, a stale guarded edit fails, and a reviewed merge preserves an assignment made offline.
