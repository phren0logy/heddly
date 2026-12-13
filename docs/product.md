# Heddly scope

Heddly lets one person tag saved items, find them across apps and keep those relationships consistent across their devices. A user should be able to tag a PDF, a web page and a Dashtext draft with `home/kitchen`, then find all three from one picker. Each app remains responsible for its own content.

## Who owns what

| Project | Responsibility | Handoff |
| --- | --- | --- |
| Heddly | Tag names, aliases, assignments, reference matching, search, the shared picker and conflict handling | Apps pass a stable reference through [the CLI or API](app-integration.md). Heddly stores and syncs tag history and saved references. |
| Dashtext and other host apps | Save, edit, sync, recover and authorize access to their objects. Manage native tags and decide when to offer review. | Save first, open the shared picker, then refresh on focus. A failed tag edit must never repeat a document save. |
| [tailnet-sync](https://github.com/phren0logy/tailnet-sync) | Device discovery and eligibility, verified connections, message delivery, common policy and sync status rules | Tailscale supplies device identity and network policy. Apps schedule exchanges with all eligible peers by default, merge their own data and report confirmed success through the shared library. |
| Omarchy | Desktop shortcuts, shell lifecycle, theme, language and accessibility conventions | The optional Heddly plugin provides the [picker](../integrations/omarchy/README.md). The CLI and API work without the shell. |
| MasterHUB | Hardware access, key images, device events and restoration | The [review helper](review-bridge.md) can toggle staged suggestions. Only the picker can save or cancel. |
| Embedding providers | Compute vectors. External servers manage their own models and acceleration. | Heddly ranks existing tags and presents [optional suggestions](semantic-suggestions.md). The user confirms assignments. |

## Everyday use

- **Tag.** Pass the selected object explicitly. Keep its identity fixed while editing. Esc cancels. Never infer a target from a window title or monitor the clipboard.
- **Find.** Super+Y searches items and tags. Combine tags to narrow the results. A parent matches descendants at a slash boundary, so `home` includes `home/kitchen` and skips `homework`. Renaming a parent leaves child paths unchanged.
- **Open.** Use a verified local target or ask the user to link the item. A missing file or draft can arrive later. Its absence never implies deletion. Remote records cannot supply executable commands.
- **Sync.** [Sync is on by default](sync.md) for eligible devices. Saved paths, full URLs and app IDs travel with tag history. File contents, draft bodies, local overrides and recent opens stay outside sync. Turning sync off cannot recall existing copies.

## Deciding what to add

Start with a concrete failure in tagging, finding, opening or syncing a reference. Fix it in the project that owns the behavior. Prefer an existing command or integration point. Add a shared abstraction only when actual callers need the same behavior. Measure a bottleneck before adding a cache, index, dependency or service.

For example, a missing draft after sync belongs to Dashtext if the draft has not arrived. It belongs to Heddly if the draft exists under the same ID and its tags are missing. A peer identity check that fails for both apps belongs in the transport library.

Directory crawling, document transfer, automatic tagging, general workflow automation and alternate network transports are outside the current scope.
