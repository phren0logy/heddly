# Tailscale sync pilot

The Omarchy plugin, [Mac app](../integrations/macos/README.md) and [Windows tray app](../integrations/windows/README.md) run `heddly sync run` for the default library while active. On other Linux desktops run that command in the foreground after `heddly init`. Ordinary tag commands work offline. Sync is enabled by default. Run `heddly sync off` **before** loading the plugin or opening either desktop app if you want to keep your library local.

**Use this only on a tailnet where you trust every eligible device.** Eligible devices must belong to the same Tailscale user on the same network and be untagged. Shared-in devices, other owners, expired devices and ambiguous identities are excluded. All compatible default libraries on eligible machines can exchange full histories, including previously created tags and existing references. This is device trust. Anyone who can run a compatible program on an eligible device can participate. Separate OS users, workspaces or applications on a machine are not separate Tailscale identities.

## Ownership and status

Tailscale provides device identity and network policy. The shared `tailnet-sync` library owns discovery, eligibility, connections and common status rules. Compatible apps sync automatically on eligible devices. There is no separate app pairing or device list to maintain.

Heddly schedules tag exchanges and owns its data, conflict handling and recovery. Only after both sides confirm their commits does Heddly update the peer’s `last_sync` through `tailnet-sync`. That timestamp is the last confirmed tag exchange. An online device may have no compatible app running, and a successful exchange can be followed by new edits.

Version 0.1.3 provides shared policy code and separate policy files for each app. Existing opt-outs remain local to that app. A connection attempt ends on error. Heddly schedules the next attempt. There is no central status service or stored error history. A future common status query belongs in the shared library. Heddly shows issues it can resolve, such as an item needing a local link.

## Controls

- **Super+Y → Ctrl+K → Settings** switches Tailscale sync off or on.
- `heddly sync` shows the local policy even offline. Enabled means permitted. It does not prove a runner is active.
- `heddly sync devices` lists eligible devices, stable IDs, exclusions and last successful exchanges in Unix seconds.
- `heddly sync exclude NODE_ID` blocks direct traffic in both directions. Use `heddly sync include NODE_ID` to undo it. Use the ID from the device list.
- `heddly sync off` stops incoming and outgoing exchanges. `heddly sync on` resumes them in a running worker. Local edits survive both.
- `heddly sync now NODE_ID` requests one exchange with a running peer.

Policy is local to each library in a sibling file ending in `.sync.json`. Back it up alongside the database. Missing policy means defaults. Invalid policy stops sync. The database also records its first tailnet and collection. Switching networks pauses exchange. Exclusions do not recall data or prevent another eligible peer from forwarding history. A device that registers again may get a new ID. Review exclusions after re-registration. For network-wide removal use Tailscale's device controls.

## Scope and transport

[tailnet-sync](https://github.com/phren0logy/tailnet-sync) checks the local Tailscale daemon, the connected device, membership and policy during an exchange. Heddly uses the system Tailscale IPv4 address, the `tailscale` CLI and TCP 49373. Windows uses native directory notifications and Winsock events to wake the runner. Since tailnet-sync 0.1.5, Linux and macOS also bind sockets to the Tailscale interface. On macOS the transport can find the CLI inside the Tailscale app bundle. Since 0.1.6 it runs that CLI in command-line mode, so sync also works when Heddly is opened from Finder. No router, Tailscale or firewall configuration is changed. The runner watches SQLite changes and policy replacements and retries discovery about once a minute. After a successful exchange, the device with the lower stable ID normally initiates the next idle check. The other retries if the last success is at least 90 seconds old. Startup, changes and manual exchanges bypass this delay. Each side needs connectivity at the same time, directly or via another replica that later forwards history.

The network protocol is `heddly/2/default` for the standard library. The local sync scope is `heddly/1/default`. All peers must use the Heddly namespace. Custom libraries require an explicit matching collection UUID on each device, for example `heddly --db /path/to/library.db sync --collection UUID run --peer NODE_ID`. Use a fresh database and writer per device. Never copy an active SQLite database to create another writer. The collection UUID separates datasets and is not a password. Dashtext has independent policy, data and protocol.

## What sync shares

Sync covers existing and new items by default. Tag names, aliases, merges, item IDs, kinds, assignment history and saved references can reach every eligible peer. A first exchange records the original reference in the history. **Full URLs include query strings and fragments.** Avoid signed links and credentials. File paths can reveal user names and project names. To keep a library private, use `heddly sync off` before starting the worker. Switching sync back on includes edits made while offline. There is no per-tag opt-out.

| Reference | What another device receives | How it becomes usable |
| --- | --- | --- |
| Web | Exact HTTP or HTTPS address | Open explicitly in the browser. Sync never fetches the page. |
| Dashtext | Library alias and draft UUID | The default alias uses the active Dashtext profile. Dashtext delivers its own draft independently. |
| App | Namespace and external ID | The owning app looks up its object. Heddly never executes an app reference. |
| File | Absolute path and, when available, a SHA-256 content fingerprint | A regular file at that exact path with matching bytes gets a local binding. The local filesystem identity protects subsequent opens. |

The first exchange fingerprints readable files up to 64 MiB if their local identity still matches. Missing, changed, inaccessible or larger files may need manual linking. A later exchange retries unresolved fingerprint matches. Heddly does not search other directories. File bytes, draft bodies, review excerpts, suggestion models, provider credentials, device/inode numbers and recent-open history stay outside sync.

### Same item tagged on different devices

If you independently tag the same URL on two devices, a search after sync shows one result with both sets of tags. You can filter by tags from different devices together. Each device keeps the ID it already used for that target. Use the ID returned by the current device when editing. A previously unbound duplicate ID cannot be linked elsewhere once grouped.

Heddly groups only the same kind and exact saved reference. That includes the complete URL, the library alias and draft UUID together, or an app namespace and external ID together. Query strings, fragments and case matter. A different manual binding stays separate. File records stay separate even when paths or fingerprints agree. Use [file repair](#repair-a-file) to inspect conflicting paths.

The combined result is a local view of the original records. No remote IDs are rewritten. Removing a tag removes all its observed assignments across the group in one transaction. An unseen offline addition can still arrive later. [Duplicate tag names](#offline-edits) require a separate decision.

Older clients can exchange the same history, but may still show separate results. Update each device for consistent search and removal behavior.

### Link a remote result

Windows represents drive paths as slash-rooted hints such as `/C:/Projects/quote.txt` during exchange. Linux and macOS retain these hints without searching local storage for the drive. Windows also leaves Unix paths unbound. A missing local file is never a deletion request.

In **Super+Y**, search for a tag. Press Enter on a remote result, paste the matching local target and press Enter to link. Esc returns without writing. Linking does not open the object or change the tag assignments. A different local path stays on this device. Existing bindings are never overwritten. A target already used by another item requires review.

For the CLI, use `heddly find TAG`. An unbound row has `"target":null` and may include a `hint` showing the original reference. Use the row's Heddly `id` in `heddly link ITEM_ID file /absolute/path/to/file`. Other kinds accept the same references as `heddly tag`. For a draft, the CLI takes `default:UUID` and the picker accepts a bare UUID or Dashtext link.

### Repair a file

In **Super+Y**, select a missing or changed file and press Enter. Paste its absolute path or a local file URI. For a replacement at the original path, check the prefilled path. Press Enter to review. **Cancel** is selected first. Press Tab, then Enter to use the file. Esc returns without writing. The repair never opens the file.

In a terminal, use `heddly find TAG` to get the item ID and `heddly repair ITEM_ID "/absolute/path/to/file"`. Type `repair` to confirm. Blank input cancels. Use a direct, canonical path. Directories and symlinks are refused.

Review the evidence. A matching device and file number is a clue. A matching SHA-256 fingerprint means the bytes match the original synced copy. Equal copies can be distinct documents, and a moved document can have changed. Without either match, verify the file yourself. Heddly checks the candidate again when you confirm. If a second item already owns the path, review both tag lists. Neither record is merged or reassigned.

Repair preserves the item ID and tag history. An existing synced path stays unchanged and other devices retain their own bindings. Before first sync, a repaired path can become the shared reference. An exchange racing the repair can publish the earlier path. Treat both as potentially shared.

New and repaired bindings record filesystem creation time when available alongside the device and inode (the file number). In-place writes normally preserve these. Older records and some filesystems only have the file number and device, which can be reused. These checks cannot guarantee identity across all replacements or eliminate the gap between a check and an external application opening the path.

### Upgrade

The 0.9 pilot uses a new data directory and sync namespace. Upgrade the CLI and plugin on both peers together. Existing pilots need a one-time migration of the library, sync scope, settings and model paths before restarting sync. Earlier binaries may treat newer local file identities as changed. The local app API stays at v2. Recording portable references, a merge or duplicate display names advances the database format to 2. Older binaries cannot open that format. Back up a stopped library and its policy before upgrading. A rollback needs the matching pre-upgrade backup.

## Offline edits

The [native Automerge protocol](https://automerge.org/automerge/automerge/sync/index.html) reconciles the catalogue and 16 item buckets. The sender splits a turn into 1 MiB frames. Exchanges stop after 16 rounds or a turn over 16 MiB. Larger histories may need a future streaming format. Both replicas compare the resulting history tips, then merge onto the latest local state in a SQLite transaction. The search index commits with the changes. Last success requires both commit acknowledgments. After interruption the next exchange resumes from durable history.

Renames retain the tag ID and older spellings remain searchable. Removing an assignment clears only additions the writer observed. Invalid relationships roll back the incoming transaction.

- **Duplicate names.** Separate tags created offline with the same Unicode lookup key appear with short ID suffixes such as `Work ⟦ab12cd34⟧`. Searching the original name finds both. A write to the ambiguous name fails. Inspect each row in **Manage tags**, then rename with Ctrl+R or merge with Ctrl+M. A suffix disappears when the name is unique again.
- **Merge during an offline edit.** Existing and late assignments follow the destination, including through a chain of merges. Child paths stay unchanged. The CLI equivalent is `heddly merge 'SOURCE' 'DESTINATION'` using the exact current names. Merging is permanent.
- **Competing merges.** Automerge selects a consistent destination for concurrent edits of one source. If a chain loops, the smallest tag UUID in that loop survives. Every replica uses the same rule. Other independent destinations remain available.

## Isolated testing

Run `cargo test --locked` for replay, interrupted acknowledgments, rollback, policy, edits during transfer and scope changes. The earlier inbox experiment in `store::sync_pilot` is test-only.

After `cargo build --release --locked`, run `python3 integrations/sync/check.py HOST` with a trusted SSH host on the same tailnet and a compatible Linux ABI. The harness copies the test binary to a private temporary directory, uses fresh libraries and one random collection, restricts the runner to the named peer and removes the fixtures on exit. It uses port 49375 on both machines and a synthetic Dashtext command to check project availability before and after a draft arrives. It verifies both success receipts and restores an isolated backup with sync disabled. It does not use either installed library.

To test mixed versions, set `HEDDLY_SYNC_BINARY` and `HEDDLY_SYNC_REMOTE_BINARY` to the builds for this machine and the remote machine. Both default to `target/release/heddly`.

Append `--load` to seed 1,024 additional synthetic references on the remote machine and time picker searches during the first exchange. The measurements cover the local worker and exclude rendering.

Run the [two-machine project test](scenarios.md#two-machine-project-test) to exercise the real Dashtext editor, shared picker and Heddly sync with disposable data. It also checks delayed draft arrival, opening the right draft when titles match, and recovery from Trash.
