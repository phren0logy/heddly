#!/bin/bash
# Use a separate test bundle. No user clipboard, global keys, menus or visible windows.
set -euo pipefail
cd "$(dirname "$0")/../.."
bash integrations/macos/build.sh
export PANEL_TEST_DIR
PANEL_TEST_DIR=$(mktemp -d /private/tmp/heddly-panel.XXXXXXXX)
trap 'rm -rf -- "$PANEL_TEST_DIR"' EXIT
export XDG_CONFIG_HOME="$PANEL_TEST_DIR/config"
export XDG_DATA_HOME="$PANEL_TEST_DIR/data"
export HEDDLY_DB="$PANEL_TEST_DIR/test.db"
app="$PANEL_TEST_DIR/Heddly.app"
ditto target/release/Heddly.app "$app"
gui="$app/Contents/MacOS/Heddly"
cli="$app/Contents/Helpers/heddly"
MACOSX_DEPLOYMENT_TARGET=13.0 xcrun swiftc -D PANEL_TEST -parse-as-library -swift-version 5 \
    integrations/macos/{Worker,main}.swift -o "$gui"
codesign --force --sign - "$app"
"$cli" init
"$cli" tag url https://example.org/seed first second
touch "$PANEL_TEST_DIR/Café & 100% 範例.txt"
codesign --verify --deep --strict "$app"
test -s "$app/Contents/Resources/Heddly.icns"
test -s "$app/Contents/Resources/HeddlyTemplate.png"
/usr/libexec/PlistBuddy -c 'Print :NSServices:0:NSMessage' "$app/Contents/Info.plist" | grep -qx tagFile
"$gui"
test -f "$PANEL_TEST_DIR/passed"
rm "$PANEL_TEST_DIR/passed"
test "$("$cli" find | wc -l)" -eq 1
"$gui" --test-save
test -f "$PANEL_TEST_DIR/passed"
rm "$PANEL_TEST_DIR/passed"
"$cli" find | python3 -c 'import json,os,sys
rows=[json.loads(line) for line in sys.stdin]
assert len(rows)==2
file,=[r for r in rows if r["kind"]=="file"]
assert os.path.samefile(file["target"],os.environ["PANEL_TEST_DIR"]+"/Café & 100% 範例.txt")
assert file["status"]=="present" and len(file["tags"])==1'
echo '{"suggestions":["first","second"],"prefill":["inbox"]}' |
    "$cli" summon app demo:panel --review
wait_for_panel() {
    for i in {1..100}; do
        if [[ -f "$PANEL_TEST_DIR/passed" ]]; then
            rm "$PANEL_TEST_DIR/passed"
            return 0
        fi
        if [[ -f "$PANEL_TEST_DIR/failure" ]]; then
            cat "$PANEL_TEST_DIR/failure" >&2
            return 1
        fi
        sleep 0.1
    done
    return 1
}
wait_for_panel
"$cli" find inbox | python3 -c 'import json,sys; row=json.load(sys.stdin); assert row["target"]=="demo:panel" and sorted(row["tags"])==["inbox","second"]'
echo '{"context":{"text":"Synthetic document without a model"}}' |
    "$cli" summon app demo:offline --review
wait_for_panel
test "$("$cli" find | wc -l)" -eq 3
for i in {1..10}; do touch "$PANEL_TEST_DIR/reopen-$i.txt"; done
"$gui" --test-reopen
test -f "$PANEL_TEST_DIR/passed"
"$cli" find | python3 -c 'import json,os,sys
rows=[json.loads(line) for line in sys.stdin]
assert len(rows)==13
files={r["target"]:r for r in rows if r["kind"]=="file"}
for i in range(1,11):
    row=files[os.path.join(os.environ["PANEL_TEST_DIR"],f"reopen-{i}.txt")]
    assert row["status"]=="present" and row["tags"]==["second"]'
# The notes folder: selection and index stay inside the test folder.
HEDDLY_OKF_CONFIG="$PANEL_TEST_DIR/okf.json" XDG_CACHE_HOME="$PANEL_TEST_DIR/cache" \
    STHOMEDIR="$PANEL_TEST_DIR/no-syncthing" HOME="$PANEL_TEST_DIR" "$gui" --test-notes
test -f "$PANEL_TEST_DIR/passed"
rm "$PANEL_TEST_DIR/passed"
HEDDLY_DB="$PANEL_TEST_DIR/smoke.db" target/release/Heddly.app/Contents/MacOS/Heddly --smoke-test
echo "Mac picker passed"
