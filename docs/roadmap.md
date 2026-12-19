# Heddly roadmap

**New direction, December 19, 2026.** Heddly is moving from its own database and sync engine to [ordinary OKF files copied between devices by Syncthing](okf-direction.md). Run that plan's first experiments before further work on sync or storage below. The pickers, search and agent work carry over.

## 0.11 priorities, in order

1. **AI agent integration.** Use the [Heddly skill](../integrations/agents/heddly/SKILL.md) and [agent workflow](agent-workflow.md) to narrow mixed results, explain matches and hand off a proposal without exposing targets or writing tags. Verify ambiguous results, partial pages, cancellation and unavailable review.
2. **Cross-platform sync and duplicates.** The pilot uses tailnet-sync 0.2.0. Three replicas now [combine exact portable references](sync.md#same-item-tagged-on-different-devices) while preserving local IDs. Keep file conflicts visible and test interruptions on real networks. A wrong open blocks rollout.
3. **Native desktop testing.** Run the [on-demand desktop tests](desktop-testing.md) for shortcut handling, Explorer and Finder handoffs, picker edits and [staged cross-platform rollback](desktop-testing.md#3-exercise-real-desktop-behavior). The Mac regression test now covers ten reopen cycles. Keep [private rehearsals](desktop-testing.md#2-make-live-runs-safe-and-repeatable) separate from remaining interactive checks for actual shortcut ownership, menus and desktop focus. The [two-machine project test](scenarios.md#two-machine-project-test) covers the Omarchy and Dashtext handoff, delayed draft arrival, same-title drafts and recovery from Trash.

**Proposed direction: one notes folder.** Each person picks a normal folder of notes that follow OKF v0.3. Any sync tool, such as Syncthing, or none can copy it between devices. The experimental [OKF notes folder](okf-folder.md) browses and searches such a folder by tag without changing existing notes. It lists the decisions still needed before it can replace sync.

Use the [project boundaries](product.md#who-owns-what) to route issues and the [acceptance scenarios](scenarios.md) to reproduce them with disposable data.

Use pilot results to decide what needs work next. Keep the current CPU model and optional external server. No additional inference backend, vector database or sync service is planned.

[Project preview](../integrations/omarchy/README.md#project-preview) is ready for pilot testing. Next, check partial launch failures and selection across pages.

The [cross-app basket](../integrations/omarchy/README.md#basket) is ready for isolated testing. Collect a file, a URL and a draft, cancel once, then retry with a changed file. Verify that a failed batch leaves every assignment intact.

Keep device discovery, connections and common status rules in [tailnet-sync](sync.md#ownership-and-status). A missing local target belongs in the picker.

See the [cross-app retrieval proposal](retrieval-plan.md) for follow-up experiments and ownership boundaries.

## Pilot progress

The 0.10 [acceptance checks](scenarios.md#010-pilot) cover repair across filesystems, basket failure and retry with three item kinds, and a reviewed edit by ID. No library migration is required from 0.9. Measure typing latency and memory during a large initial sync and cold suggestion request during pilot testing.

## Follow-up experiments

1. **Repair verification.** [Locate file](sync.md#repair-a-file) and alias search shipped in the 0.9 pilot. Repeat the [repair matrix](retrieval-plan.md#first-pilot) across restarts, storage devices and filesystems. Check creation-time availability and keep ambiguous items separate.
2. **Project retrieval.** Try Ctrl+K → Preview items tagged… on a result. Test Project Preview and the basket in real workflows before adding saved filters or multi-file input. Keep explicit connections on paper until there is a portable identity for connections and a compatible protocol. See the [decision criteria](retrieval-plan.md).
3. **Email and calendar events.** Tag Gmail and Microsoft 365 messages and events through a local AI agent, with a stored link and an editable title. See the [design proposal](email-calendar-plan.md). First check what each connector returns.
4. **Interoperability.** Consider selected-file metadata import only with a real consumer and a confirmation preview. Keep native writes, additional platforms and background indexing deferred.

## macOS pilot

The [native Mac panel](../integrations/macos/README.md) uses the same Rust search, editing and sync code as Linux. The pilot includes a single-file Finder service and a separate panel for each application request. Test the actual Finder menu, focus across Spaces and Option+Y conflicts in a logged-in desktop session before expanding the panel.

Mac and Linux have each initiated a successful two-device exchange. A disposable Mac sync process also recovered after suspension, delivered an edit made while paused and received a new Linux record. Repeat after real sleep and network changes.

## Windows pilot

The [x64 CLI, native picker and Explorer action](../integrations/windows/README.md) use the shared Rust core. Native Windows tests covered file replacement, repair, Unicode search and sync notifications. Windows and Linux exchanged synthetic URLs and edits automatically. Each kept the other’s file unbound.

The [local model](semantic-suggestions.md) now runs on Windows, and Ctrl+J finds related tags in the picker. Each request loads and releases the model, so it takes about two seconds. Decide whether a warm mode is worth its memory before adding one.

Offscreen tests cover hotkey notifications, unsaved edits, cancellation and reversible Explorer registration. Next, test Ctrl+Alt+Y, the live Explorer menu, opening a document and Unicode clipboard paths on the desktop. Add private review handoff before advertising review capabilities. Keep startup and shell registration reversible.

## Before public release

A preliminary [USPTO search](https://tmsearch.uspto.gov/) found no exact HEDDLY word mark. The live [HEDDLE application, serial 99768659](https://tsdr.uspto.gov/#caseNumber=99768659&caseSearchType=US_APPLICATION&caseType=DEFAULT&searchType=statusSearch) includes hosted analysis and organization of user data. Review the similar name and overlapping software descriptions before public distribution. This screening does not establish trademark clearance in the US or elsewhere.

Keep Linux as the first supported platform. Ship the [Omarchy integration](../integrations/omarchy/README.md) as a separately installable, first-class component in this repository. Give it the same release and testing priority as the core. The plugin owns Super+Y, shell presentation, theme, language and session startup. Keep tag operations and the app API usable without Omarchy. Isolate shell dispatch behind the existing picker entry point so host apps need no desktop-specific logic.

Test clean installs, coordinated upgrades and rollback with disposable data, with and without the plugin. Verify existing app calls, a remapped shortcut, disabled sync and a two-device exchange.

## AI agent integration

The 0.10 pilot implements [bounded project discovery and reviewed edits](agent-workflow.md). The CLI and shared picker cover the synthetic workflow. A mixed project with seven links and two files exposed a gap in filtering partial pages. The optional `find_kind` capability lets clients restrict the search before the result limit. The skill teaches agents how to handle ambiguous or incomplete answers.

- **CLI and JSON API** own search, stable identifiers, matching, validation and edits. Give scripts structured results. Use the shared picker for human review. Keep the existing API as the single implementation of tag rules.
- **Skills** teach agents when to search, how to narrow a result, how to state uncertainty and when to request confirmation. A skill cannot enforce access controls. Avoid duplicating CLI logic or embedding library data in instructions.
- **Model Context Protocol (MCP)** is optional. Try a thin adapter only for clients that cannot use the CLI well or need scoped tool discovery. Start with bounded read-only results. Require a demonstrated benefit before adding writes or another process. No permanent server by default.

Treat results as untrusted data. Minimize returned paths and URLs, keep host content access separate, and require explicit approval for mutations and external disclosure. Never give an agent direct database access or implicit permission to send content to a model. Compare setup effort, latency, context size, correctness and unwanted side effects before choosing a default.
