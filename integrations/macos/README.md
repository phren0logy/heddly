# Heddly for macOS

The pilot is a native menu bar app for macOS 13 or newer. It bundles the Rust command-line tool and uses one local process per panel. The app has been built and tested on Apple Silicon. It has a local signature and has not been notarized for public distribution.

## Try it without syncing

Quit any running copy first. In Terminal, point the installed app at a disposable library. This skips automatic sync and leaves your standard library alone.

```sh
app="$HOME/Applications/Heddly.app"
trial=$(mktemp -d)
HEDDLY_DB="$trial/library.db" "$app/Contents/MacOS/Heddly"
```

1. Paste `https://example.org/kitchen` and press **Return**. Type `home/kitchen`, select the create row with **Return**, then save with **⌘Return**.
2. Press **⌥Y** (Option+Y) or choose **Search Heddly** from the tag icon in the menu bar. If another app owns the shortcut, use the menu.
3. Type `ktch`. Use **↑↓** to select the result. **Return** opens it. **⌘Return** edits its tags. Try toggling a tag and press **Esc** to discard. Search again to verify the original tag remains.
4. Choose **Tag a File…** from the menu or paste an existing absolute file path and press **Return**. Assign the same tag. In search, **Tab** pins the suggested tag as a filter. **Delete** with an empty field removes the last filter.

Use **Quit Heddly** in the menu when finished. Closing the panel leaves the menu bar app running. The disposable library stays in `$trial` until you remove it.

## Finder and application handoff

Select one regular file in Finder and choose **Services → Tag in Heddly**. The service reads the selected file URL from Finder. A folder or multiple selections are rejected. If you already have an edit or search in progress, finish it first. **Tag a File…** in the menu bar is also available if the service isn't listed. Starting the app through Finder uses the standard library and sync settings.

Apps can use the [shared picker](../../docs/app-integration.md#shared-picker) without a running menu bar app. Use the helper inside the bundle. With an initialized disposable library, try the following from Terminal.

```sh
cli="$HOME/Applications/Heddly.app/Contents/Helpers/heddly"
export HEDDLY_DB="$trial/library.db"
"$cli" summon browse
"$cli" summon app calendar:meeting-42
printf '%s\n' '{"prefill":["inbox"],"suggestions":["home/kitchen"]}' |
    "$cli" summon url https://example.org/quote --review
unset HEDDLY_DB
```

The last command assumes you created `home/kitchen` above. Click a suggestion or use **⌥1–⌥5** to toggle it. Assigned and typed tags appear checked and can be changed through the tag list. **Return** toggles a list row. Clear or accept any partial input before pressing **⌘Return** to save. **Esc** discards the whole edit. If suggestions are unavailable, manual editing still works.

Each request opens its own panel without starting sync or taking over Option+Y. The panel exits when closed. A successful launch only confirms dispatch. A host should refresh assignments when it regains focus. Draft editing also requires access to the host's local Dashtext data.

## Standard library

Opening the app normally creates `~/Library/Application Support/Heddly/library.db` on first use and runs [sync](../../docs/sync.md) while the app is running. An absolute `XDG_DATA_HOME` overrides the default directory with `$XDG_DATA_HOME/heddly`. Eligible Tailscale devices under the same owner can receive tag history, paths, full URLs and app references. Documents stay on their original devices.

To keep a fresh standard library local, run these commands **before the first normal launch** in a terminal without custom library variables. Skip `init` for an existing library.

```sh
cli="$HOME/Applications/Heddly.app/Contents/Helpers/heddly"
"$cli" init
"$cli" sync off
"$cli" sync status
```

Run `"$cli" sync on` to opt back in. No login item is installed.

## Build and verify

With Rust and Apple's command line developer tools installed, run from the repository root on a Mac.

```sh
# SQLite refuses symlinked paths such as /var/folders. Use the physical path.
export TMPDIR="$(cd "${TMPDIR:-/private/tmp}" && pwd -P)"
cargo test --locked
bash integrations/macos/build.sh
trial=$(mktemp -d)
HEDDLY_DB="$trial/library.db" target/release/Heddly.app/Contents/MacOS/Heddly --smoke-test
```

The smoke test requires a new absolute database path. It checks the bundled helper, tag creation, fuzzy search, cancellation and saving without opening a window or starting sync. For manual testing, use the steps above with `app="$PWD/target/release/Heddly.app"`.

Run `./test-desktop` from the repository root in a logged-in Mac session to exercise native controls offscreen. It builds a separate test bundle, uses a private pasteboard and checks focus, keyboard selection, cancellation and review through the bundled CLI. It also runs [ten cancel and reopen cycles](../../docs/desktop-testing.md#1-mac-panel-lifecycle-and-pasteboard-diagnostics) in one picker and checks worker shutdown and saved tags. It does not verify the Finder menu listing, global shortcut conflicts or switching between Spaces.

The Mac panel covers search, single-item tagging and review. Basket and Project Preview remain Linux features. Use the bundled CLI for file repair.
