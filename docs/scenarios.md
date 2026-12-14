# Acceptance scenarios

This is the acceptance plan. The [experiment index](experiments.md) lists completed tests and outstanding questions. Run the same scenarios against every candidate. Use fictional data and isolated profiles. The names A, B and C mean three personal devices. Only A and B are needed for the first user trial.

## The kitchen renovation

Alex saves a contractor's quote on A, tags a supplier page on B and writes a question in Dashtext on A. All three belong to `home/kitchen`. The PDF and draft exist only on A. The URL contains a private query parameter.

1. **Capture.** Invoke the picker for the PDF. Verify the displayed target before committing. Change window focus while the picker is open. Saving must still affect that PDF or fail visibly. Esc must leave no new association. Repeating the same request must not create a second result.
2. **Recall.** Use the keyboard to find the kitchen items, narrow to quotes and remove that filter. Open the draft by its ID after editing its title. No result may open an unrelated object with the same name.
3. **Availability.** B must distinguish a remote reference from a usable local file. Unmounting a drive does not remove tags. Restoring access must not create duplicates. Refuse to guess when two byte-identical copies exist.
4. **Privacy.** Inspect the decoded outbound payload in a controlled test. Expect the original path and complete synthetic URL. Check that file contents, a draft title, a local path override and a search phrase are absent. Repeat after reconnect and recovery.
5. **Isolation.** Disable Heddly or remove an adapter. Files and native app tags remain usable. Starting the tag picker must never start indexing the entire home directory.

## Two-machine project test

Run this on demand from the checkout on an Omarchy machine. Replace `HOST` with a trusted Linux SSH host on the same Tailscale account. Both machines need Python 3, Tailscale and permission to run the same Linux binaries. The peer needs `timeout` and must accept TCP 49375 from this machine. Use noninteractive SSH. Run one sync test at a time.

```sh
cargo build --release --locked
python3 integrations/sync/project.py HOST
```

The initiating machine needs native Dashtext on PATH, the Omarchy shell, Quickshell, Sway, swaymsg, wtype and groff. The script copies the two application binaries and a test script into a private temporary directory on the peer. It creates fresh profiles and removes the test directories on exit. The editor and picker run inside a headless Sway session with their own keyboard.

- Open the shared picker from Dashtext with Ctrl+Alt+Shift+T. Cancel once, then save the renovation tag. Check that Dashtext's own tags stay unchanged.
- Sync Heddly over Tailscale using a random test collection. The peer must keep the PDF unbound and the missing draft unavailable even with an identical title in its library.
- Deliver the draft separately using Dashtext backup and restore into a fresh profile. Verify that a title edit preserves the binding. Make independent tag edits, reconnect and check that repeating the exchange applies zero changes.
- Focus a different draft with the same title. Open the project and verify that only the intended draft enters Trash and that restoring it brings back the same assignments. The test records PDF and URL launch destinations without starting a viewer or browser.

Dashtext sync stays disabled. This exercises delayed delivery without connecting a test library to everyday Dashtext peers. It does not test Dashtext's network transport or the desktop's global shortcut registration.

Append `--model` to exercise the installed local 0.6B model in the default Balanced mode. The test reports time from the shortcut to picker focus and to suggestions, then checks that the second review reuses the same model worker. The test expects the renovation tag for a fictional cabinet replacement and no suggestions for cello practice. It checks cancellation and explicit acceptance with Alt+1. No model download or external provider is needed.

## Evidence required for a decision

For each run record the candidate version, hardware, operating system, dataset, peer graph, network conditions, trial count and failures. Measure both cold and warm behavior. Count a wrong open, hidden lost edit, privacy leak or divergent final view as a failed run regardless of speed.

Ask the pilot user to find a quote a week later without naming the app. Record whether they opened the correct source, how often they had to repair a link, and whether the combined search saved a step. Collect these observations manually. No usage telemetry is required.

## Replication and failure cases

| Exercise | Pass condition |
| --- | --- |
| Partition A, B and C. Apply each [conflict scenario](sync.md#offline-edits). Deliver changes in different orders with duplication, extreme clock skew and restarts. | After complete delivery, all shared IDs, labels, associations, archive states and review entries agree. Private views may differ. |
| Send A's batches 1 and 3 through C. Hold 2, replay 1 and then supply 2. | The gap stays visible until filled. No edit applies twice. Dependent edits eventually appear without restaging. |
| Interrupt a local save, truncate a batch and fill the disk during import. | Reopening shows complete transactions only. The source survives and retry succeeds. |
| Copy, rename, move, replace and edit a file by atomic save. Try a removable drive, Git checkout and a synced directory. | No silent misidentification. Count confirmed relinks separately from incorrect opens. |
| Rename a draft, trash it and restore it. Swap in a library with a colliding ID. | A title edit preserves the link. The other library never opens without approval. |
| Compare fragment links, signed URLs and same-title pages. Feed a non-web scheme or a remote launch command. | Distinct references stay distinct. Invalid actions never execute. |
| Restore an old backup while another device advances. Rebuild the index on a clean device. | No reused writer sequence, lost acknowledged edit or resurrected assignment. Verify local-only recovery separately. |

## Transport checks

| Exercise | Pass condition |
| --- | --- |
| Connect A and B over Tailscale without a folder. Try an excluded device and an address reassigned to a different device. | Only an eligible device receives changes. The service is unreachable over public and ordinary LAN interfaces. |
| Switch between direct and relayed paths. Sleep B after commit but before acknowledgement. | A retries only outstanding work. The edit appears once and A reports confirmation only after receiving evidence. |
| Pause sync, stop Tailscale and edit on both machines. Restart Tailscale while paused. | Local edits remain available. Nothing transfers until resumed. No fallback listener opens. |
| Send A's changes to C, shut down A and then start B. | C forwards the original Automerge changes. A does not report B as current based solely on C's receipt. |

## Pilot targets

These are proposed budgets, not measurements. Use the XPS on battery and Strix, with 10,000 and 100,000 synthetic items, 1,000 tags and five assignments per item. Test a skewed dataset with one very popular tag. Measure at least 100 interactive trials per dataset and report the 95th percentile.

- Warm picker visible within 100 ms, cold within 300 ms, filtered results within 50 ms and local save confirmation within 100 ms. Measure from the input event, excluding human typing.
- Aim for under 20 MiB incremental idle resident memory for the core. Report the picker separately. Measure idle wakeups and CPU over ten minutes with sync idle. No periodic home-directory scan.
- Record first sync time, incremental bytes for one change, peak memory, index rebuild time and disk growth after repeated add/remove cycles. Repeat after a simulated 90-day absence. No automatic expiry of offline edits.
- During a two-week pilot, investigate any wrong open immediately. Revisit file mapping if more than one in twenty ordinary edits needs manual repair. If week two has no useful cross-app retrieval, reconsider the standalone product before expanding scope.

## Project preview pilot checks

Run the [headless picker checks](../integrations/omarchy/README.md#try-it-without-changing-your-desktop), the [isolated Dashtext check](../integrations/dashtext/README.md#test-from-the-checkout) and the [two-device test](sync.md#isolated-testing). The two-device test uses the real Heddly worker and a disposable Dashtext command to control the order in which tags and drafts arrive. The separate Dashtext check uses the real CLI.

Run `python3 integrations/omarchy/benchmark.py --large` after a release build. The larger fixture has 100,000 synthetic items, 1,000 tags and five assignments per item. One tag covers the entire project. Timings measure the worker through the first 50 results. They exclude shell rendering, network mounts and external app launches.

| December 2026 pilot measurement | XPS | Strix |
| --- | ---: | ---: |
| 10,000 items, first preview, median of 10 | 44 ms | 52 ms |
| 10,000 items, pinned search to preview, median of 10 | 0.9 ms | 1.6 ms |
| 100,000 items, first preview, single run | 1.21 s | 1.73 s |
| 100,000 items, pinned search to preview, single run | 8.3 ms | 13.5 ms |
| 100,000 items, 95th percentile across 100 warm queries | 16.5 ms | 35.2 ms |
| 100,000 items, peak worker resident memory | 74 MiB | 74 MiB |

Preview reuses the loaded search when the tags and database version match. Loading the entire large project from scratch exceeds the cold-start target. These runs measure individual machines under their current workloads. On the XPS the CPU model's first recommendation took 3.6 seconds and ten warm requests had a 45 ms median. Preview requires no model.

Two isolated sync workers completed a confirmed idle exchange over 75 seconds. The XPS worker and its completed child processes used 0.43 CPU-seconds and the Strix worker used 0.36. Each worker used about 9.6 MiB of resident memory at the start and end of the sample. The ten-minute idle and battery tests remain outstanding.

## Basket and sync checks

In the isolated Omarchy test, add a file and a URL across separate picker sessions. Cancel once, then save both. Confirm existing tags survive, repeated collection is harmless and removing an unsaved reference creates no assignment. The worker tests also cover a different library, a replaced file, a missing draft, an intervening tag edit and a failure on the second write.

Use `python3 integrations/sync/check.py HOST --load` after a release build to exercise the picker while receiving 1,024 extra synthetic references. The test restores a disposable backup with sync off, verifies the index after rebuilding it, then checks resuming sync and sending a later edit separately.

On the XPS, a sample of 85 worker searches during a 2.20-second initial exchange had a 2.2 ms 95th percentile and an 8.7 ms maximum. Peak picker memory was 8.4 MiB. In a separate on-demand CPU test, a first recommendation took 5.7 seconds. The slowest of 225 concurrent searches was 2.25 ms. Both tests used synthetic data and exclude shell rendering. The model's memory is separate from the picker.

## 0.10 pilot

These December 2026 checks used synthetic libraries. They measure the picker worker and CLI on the XPS, excluding desktop rendering. First-load figures are individual runs. The 100,000-item fixture has five assignments per item, 1,000 labels and a project tag covering every item.

- Run `python3 integrations/omarchy/benchmark.py --large`. Filtering tag IDs first and sorting per item reduced first preview from 1,325 ms to 345 ms. This still exceeds the 300 ms goal. Reusing a pinned search took 8 ms. Across 100 warm queries the 95th percentile was 16.7 ms. Peak worker memory was 74 MiB. A bounded project search took 17 ms on the broad filter and about 2 ms on a narrow or missing filter.
- Run `HEDDLY_SEMANTIC_LOAD=1 cargo test --release --test semantic model_pilot -- --ignored --nocapture` with the local lightweight model. These figures came from its Python predecessor, `integrations/semantic/check.py --load`. During the 2.64 s first recommendation, 104 worker queries took 0.38 ms at the 95th percentile, with a maximum of 1.26 ms. The picker peaked at 7.8 MiB excluding the model. The median of ten warm recommendations was 39 ms.
- Run `python3 integrations/sync/check.py HOST --load`. The XPS received 1,024 additional synthetic references from Strix in 1.98 s. Across 78 searches the 95th percentile was 0.8 ms, the maximum was 2.2 ms and peak picker memory was 8.5 MiB. Replay, exclusions, sync off, restore, late drafts and offline edits passed using tailnet-sync 0.1.2.
- Run `python3 integrations/desktop/check-repair.py`. Each operation reopens the library. Moving between Btrfs home storage and temporary memory storage on both machines preserved the item ID and tags. Cancellation, a replaced parent directory, an occupied identical copy and rebuilding the index passed. Reboot and mounted ext4 tests remain open.
- Run `bash integrations/omarchy/check.sh` in a checkout with the release binary. The basket now includes a file, URL and draft. Cancellation writes nothing. A replaced file blocks all three writes. Restoring the original lets the retry succeed. [Item review](agent-workflow.md) checks a misleading filename, cancellation, a selected suggestion, a concurrent rename and refusal of excerpts or prefilled assignments.

## Three-device duplicate check

Use three separate temporary databases with a fresh collection UUID. On Linux, macOS and Windows, independently tag the same URL with one distinct tag per device. Record each local ID. Exchange Mac and Windows changes through Linux, using a separate peer-restricted port for each. On Linux, verify a single result with all three tags, remove the Windows tag using the Linux ID, and add `verified`. Repeat both exchanges.

Expect one result on every device with the original local ID and only `linux`, `mac` and `verified`. Check after reopening. The three-device pilot passed this sequence. The Rust tests also cover a third writer returning with an unseen addition, exact URL differences, separate draft libraries, file conflicts and index rebuilds.
