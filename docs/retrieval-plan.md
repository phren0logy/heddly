# Finding related work across apps

Heddly 0.9 includes file repair, alias search and a shortcut into Project Preview. The remaining ideas are experiments. See the [roadmap](roadmap.md).

**Start with repair.** A kitchen estimate, the contractor's website and a Dashtext draft should be easy to find together. If the estimate moves, the user should be able to fix that one result without retagging it. A richer way to connect items is of little value if opening one can lead to the wrong file.

## First pilot

The picker offers **Locate file** on both missing files and **File changed** results. Editors can replace a file at the same path when saving. For that case, preselect the current path. Show the old and proposed paths. Describe the evidence plainly. The local device and file number may match, the bytes may match the original shared fingerprint, or neither match can be established. File numbers can be reused. The optional fingerprint covers readable files up to 64 MiB at first exchange and is never refreshed. Neither proves which copy the user meant.

Require one confirmation. Include the note “If this item has never synced, the selected path may be shared on first sync.” An existing [shared reference](../src/store/references.rs) must stay unchanged. Other devices keep the original path as their hint and can only match automatically there. Keep the existing link command for items with no local binding.

| Disposable test | Required outcome |
| --- | --- |
| Rename, move and edit, replace in place or choose an identical copy | After confirmation update only the local binding. Preserve the item ID and assignments. Never open as part of repair. |
| Retag a moved file before repair | Refuse to take the target from the second item. Identify that item and show both tag sets. Leave both intact. This does not resolve the split. Defer tag transfer until its effects on other devices are understood. |
| Cancel, substitute a symlink, change the selection or change the binding during review | Recheck at commit. Cancel or refuse without changing the original record. |
| Repair before, during and after first exchange, then restart and reconnect a second device | Publish at most one reference. Never overwrite a published path or another device's binding. |
| Delete and recreate on ext4, or reboot and recheck device numbers | Check for mistaken identity. A wrong open blocks rollout. Record any limits of device and file numbers before promising detection. |

**Alias search.** Super+Y item search and Manage tags show the current full path and matching former spelling. Completion offers the current name. The CLI accepts former names for direct assignments.

**Try Project Preview.** Pin tags with Tab, then use Ctrl+P to review the intersection. Try a project with a broad tag such as `inbox` and several specific tags. Record failed opens and repeated queries. Folio and the desktop launcher currently pass one file at a time. Ctrl+B collects up to 32 items across apps.

## What to try only if the pilot shows friction

| Observed problem | Smallest experiment | Reason to stop |
| --- | --- | --- |
| Users rebuild a filter repeatedly | Save the tag combination. A favorite is a saved one-tag filter. Recompute results on use. | Pinning already meets the need. Avoid separate project records, favorites lists and a query language. |
| Starting from an item requires retyping its tags | Offer **Show related**. Let the user choose which of its tags to pin, show why results match and reuse Project Preview. | A shortcut into the existing filter is enough. Avoid ranking every shared label or silently opening results. |
| Users tag several files from one selection | Hand the explicit selection to the existing batch review. Test a changed file, cancellation and all-or-nothing confirmation. | The file manager cannot pass the selection reliably or the basket already works well. |
| Users cannot distinguish two estimates within a project | Try a manual connection between the precise estimate and the negotiation draft. | A narrower tag or a host app's own link solves it. |

### When a direct connection would earn its place

[Hookmark](https://hookproductivity.com/help/hook-window/link-to-copied-address/) makes an explicit link navigable from either end. That is useful for an exact pair. A project of 100 items would generate 4,950 pairs if every shared tag created a link. Membership should stay a live search.

Use a paper test only. Can users return to the exact document faster from either end than with filters? Can they explain the difference between **Connected** and a shared tag? Removing a connection should leave the items and their tags intact.

Defer implementation. Basket entries can lack IDs, and two devices can create different IDs for the same draft or URL offline. Resolve duplicate identities first. Synced connections would require a new protocol version because [current clients reject unknown records](../src/store/replication.rs). Saved filter experiments stay local.

## Filesystem tags and portability

Keep Heddly authoritative for its own assignments. Filesystem metadata can help exchange labels with another program. It cannot guarantee identity. Linux [extended attributes](https://man7.org/linux/man-pages/man7/xattr.7.html) attach metadata to the underlying file. Hard links share it. A replacement file can lose it and a copy can duplicate it or omit it. For example, [rsync](https://download.samba.org/pub/rsync/rsync.html) has a separate option to copy extended attributes.

| Platform | Practical opportunity | Limitation |
| --- | --- | --- |
| Linux | KDE reads and writes [comma-separated tags](https://raw.githubusercontent.com/KDE/kfilemetadata/master/src/usermetadata.cpp) under [user.xdg.tags](https://raw.githubusercontent.com/KDE/kfilemetadata/master/src/xattr_p.h). Test a real consumer on selected files. | File systems, permissions and file managers vary. Do not assume Folio displays them. |
| macOS | Use Apple's [tag names API](https://developer.apple.com/documentation/foundation/urlresourcekey/tagnameskey) if a Mac pilot is requested. | Finder integration alone leaves file identity, launching, picker behavior and sync to validate. |
| Windows | [System.Keywords](https://learn.microsoft.com/en-us/windows/win32/properties/props-system-keywords) represents multiple labels. | [Format-specific handlers](https://learn.microsoft.com/en-us/windows/win32/properties/building-property-handlers-properties) can write into documents. Support varies by file type. |

Only prototype import for a demonstrated migration need. Read explicitly selected files, preview raw labels and proposed mappings, flag ambiguous separators, hierarchy and aliases, then confirm additions. Explain that imported tags and saved references can sync. Unsupported reads and absent labels never remove assignments. Leave files unchanged. Revisit deliberate, additive publishing only when a named consumer needs it. Writing metadata can expose private labels when files leave the device. Avoid background mirroring, hidden identity attributes, filename changes and sidecar files.

Stay Linux-first. Exercise the existing CLI and desktop fallback outside Omarchy before funding another desktop. Keep platform-specific file identity, launch, notifications and private process communication separate as those areas change. A port needs real-device tests for those behaviors and transport verification. A successful build of [tailnet-sync](https://github.com/phren0logy/tailnet-sync) alone establishes little. Defer a portability framework and additional desktop UIs.

## Integration limits

Follow the [ownership agreement](product.md#who-owns-what) and [existing app workflow](app-integration.md#recommended-app-workflow). Heddly repairs local file bindings. No new host API or transport work is needed.

- Dashtext controls opening and Trash. Keep a missing draft unresolved, even indefinitely. Restoring its original ID reconnects it. Never transfer assignments to a recovery copy with a fresh ID. Keep titles and bodies out of synced draft references.
- Each app's sync controls remain independent. Switching off Dashtext sync can leave Heddly references without local drafts. Missing items and offline peers never imply deletion. Any future removal must survive replay from an older replica.

## What other systems teach us

- [Finder](https://support.apple.com/en-euro/guide/mac-help/mchlp15236/27/mac/27) puts frequent tags where users save files. [Dolphin](https://docs.kde.org/stable_kf6/en/dolphin/dolphin/quick-tips.html) saves searches in Places. Borrow convenient reuse through one saved filter if needed.
- [TMSU repair](https://github.com/oniony/TMSU/wiki/Repairing) uses fingerprints to locate candidates. [TagStudio](https://docs.tagstud.io/tags/) supports aliases. Prioritize safe repair and predictable old-name searches.
- [TagSpaces](https://docs.tagspaces.org/tagging/) makes metadata travel using filenames or companion files. That creates maintenance work when other tools move files. Prefer a documented, user-requested export of names, aliases, item IDs and assignments if people need to leave Heddly. Treat a restorable backup as a separate requirement.
- [Tabbles](https://tabbles.net/en/feature-list/) integrates multiple applications. Keep the shared picker as the integration point. Avoid requiring every host to implement its own tag editor, synchronization or matching rules.

Keep the current pilot checks for latency, offline changes and recovery. Leave model selection, transport, folder indexing and browser automation out of this work.
