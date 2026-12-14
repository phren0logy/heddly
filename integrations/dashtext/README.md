# Edit Heddly from Dashtext

In a saved draft, press **Ctrl+Shift+P**, type `@heddly`, and choose **Add tag**, **Remove tag** or **Edit tags in picker**. Add and remove take one tag at a time. Check the preview before confirming. The picker uses the [Omarchy overlay](../omarchy/README.md) when enabled and falls back to a floating terminal. Use the matching Heddly executable for API v2.

These actions change the draft's Heddly assignments. Dashtext keeps its own tags and text. The actions pass the saved UUID and any typed tag. The picker also requests metadata through `dashtext list --json`. Use these actions with the default Dashtext library only.

## Shared editor for Dashtext clients

Use `heddly summon draft UUID` for normal editing. For recommendation review, follow the [shared picker contract](../../docs/app-integration.md#shared-picker). Save Quick Capture first. Pass pending tags in `prefill` and an optional consented excerpt via stdin. The existing action scripts above send no draft content.

## Install on Linux

Make sure `heddly` and `dashtext` are on the desktop session's PATH. The helper is a shell shim for `heddly dashtext-action`. The picker also needs Omarchy. Initialize Heddly once with `heddly init` on a fresh installation. Review the files, then run from the Heddly checkout.

```sh
actions="${XDG_CONFIG_HOME:-$HOME/.config}/dashtext/actions"
mkdir -p "$actions"
cp -n integrations/dashtext/heddly-action integrations/dashtext/*.action.json "$actions/"
```

Reopen the action palette. If you use a custom library, start Dashtext with the same `HEDDLY_DB` as the CLI. The CLI resolves the default library.

Dashtext may also list the executable `heddly-action` itself. Choose the grouped actions. The helper rejects standalone execution from Dashtext before reading the draft.

## Remove

Delete only the installed action files. Your tag library stays in place.

```sh
actions="${XDG_CONFIG_HOME:-$HOME/.config}/dashtext/actions"
rm -i "$actions/heddly-action" "$actions/heddly-add.action.json" \
  "$actions/heddly-remove.action.json" "$actions/heddly-pick.action.json"
```

## Test from the checkout

Run `cargo build --locked`, then `PATH="$PWD/target/debug:$PATH" python3 integrations/dashtext/check.py`. This simulates the rendered action inputs with an isolated database and a fake terminal launcher. Check each action definition separately with `dashtext actions check FILE`.

For project preview, run `cargo build --release --locked` and `python3 integrations/dashtext/check-preview.py` with the Dashtext CLI on PATH. The check creates a synthetic draft with a native tag in a private home, runs the Heddly picker worker, checks the title and project assignment, and verifies that Dashtext's list is unchanged. No editor window opens. Without a reachable Dashtext CLI the preview shows draft references as unavailable and still supports files and web links.

Run the [two-machine project test](../../docs/scenarios.md#two-machine-project-test) to exercise the real Dashtext editor, shared picker and Heddly sync with disposable data. It also checks delayed draft arrival, opening the right draft when titles match, and recovery from Trash.
