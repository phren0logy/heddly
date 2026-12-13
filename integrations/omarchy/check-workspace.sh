# Sourced only by check.sh, inside its private headless Sway session.
set -euo pipefail
[[ "${BASH_SOURCE[0]}" != "$0" ]] || exit 2
[[ -n ${D:-} && $D == "$HOME" && $XDG_DATA_HOME == "$D/data" && $XDG_CONFIG_HOME == "$D/config" ]]
[[ $WAYLAND_DISPLAY == "$D"/wayland-* && -S $WAYLAND_DISPLAY && $XDG_RUNTIME_DIR == "$D" ]]
socket="$D/sway-ipc.$UID.$swaypid.sock"
[[ -S $socket ]]
compositor() { swaymsg -s "$socket" -r "$@"; }
shortcut() { wtype -M logo -s 60 -k y -s 60 -m logo; }
wait_file() {
    for _ in {1..100}; do
        if [[ -s $1 ]]; then return; fi
        sleep .03
    done
    echo "Timed out waiting for $1" >&2
    return 1
}

# Exercise the installed desktop entry, not an equivalent command line.
package() { python3 integrations/desktop/package.py --overlay "$@"; }
action="$XDG_DATA_HOME/applications/heddly-tag.desktop"
export PATH="$D/.local/bin:$PATH"
document="$D/Café & 100% 範例.txt"
touch "$document"
verify_install() {
    cmp "$1/target/release/heddly" "$D/.local/bin/heddly"
    cmp "$1/assets/heddly.png" "$XDG_DATA_HOME/icons/hicolor/256x256/apps/heddly.png"
    cmp "$1/integrations/omarchy/local.heddly/Picker.qml" "$XDG_CONFIG_HOME/omarchy/plugins/local.heddly/Picker.qml"
    gio launch "$action" "$document"
    expect '.opened and .mode=="edit" and .focus and .pending==null'
    wtype -s 100 -k Escape
    expect '.opened==false'
    shortcut
    expect '.opened and .mode=="items" and .focus and .pending==null'
    wtype -s 100 -k Escape
    expect '.opened==false'
}
if [[ -n ${HEDDLY_PREVIOUS:-} ]]; then
    package --next "$HEDDLY_PREVIOUS"
    verify_install "$HEDDLY_PREVIOUS"
    package --previous "$HEDDLY_PREVIOUS" --next "$PWD"
else
    package --next "$PWD"
fi
verify_install "$PWD"

# Give another command the shortcut. The desktop file must still work and
# must not replace that binding. Releasing it restores the launch path.
compositor 'bindsym --no-warn Mod4+y exec echo occupied > "$HOME/owner"'
shortcut
wait_file "$D/owner"
expect '.opened==false'
gio launch "$action" "$document"
expect '.opened and .mode=="edit" and .focus and .tags==[] and .pending==null'
wtype -s 80 workspacecheck -s 200 -k Return
expect '.tags==["workspacecheck"] and .pending==null'
wtype -s 100 -k Escape
expect '.discard'
wtype -s 100 -k Return
expect '.opened==false'
test -z "$(heddly find workspacecheck)"
rm "$D/owner"
shortcut
wait_file "$D/owner"
expect '.opened==false'
compositor 'bindsym --no-warn Mod4+y exec env WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" heddly-desktop'

# Keep input confined to a second virtual output and a terminal running a
# single read, so a misplaced keystroke cannot execute a shell command.
compositor create_output
compositor -t get_outputs | jq -e 'map(select(.active)) | length == 2'
compositor 'focus output HEADLESS-2; workspace 9'
compositor -t get_workspaces | jq -e 'any(.[]; .num == 9 and .focused and .output == "HEADLESS-2")'
foot --app-id=heddly-invoker sh -c 'read -r input && echo "$input" > "$HOME/returned"' >"$D/foot.log" 2>&1 &
invoker=$!
for _ in {1..100}; do
    if compositor -t get_tree | jq -e '..|objects|select(.app_id=="heddly-invoker" and .focused)' >/dev/null; then break; fi
    sleep .03
done
compositor -t get_tree | jq -e '..|objects|select(.app_id=="heddly-invoker" and .focused)' >/dev/null
gio launch "$action" "$document"
expect '.opened and .mode=="edit" and .focus and .tags==[] and .pending==null'
wtype -s 80 workspacecheck -s 200 -k Return -s 100 part
expect '.tags==["workspacecheck"] and .query=="part"'
ipc dismiss
expect '.suspended and (.opened|not)'
compositor 'workspace 10'
compositor -t get_workspaces | jq -e 'any(.[]; .num == 10 and .focused and .output == "HEADLESS-2")'
shortcut
expect '.opened and .focus and .tags==["workspacecheck"] and .query=="part"'
wtype -s 100 ial
expect '.query=="partial" and .pending==null'
ipc dismiss
expect '.suspended'
compositor 'workspace 9'
compositor -t get_workspaces | jq -e 'any(.[]; .num == 9 and .focused and .output == "HEADLESS-2")'
shortcut
expect '.opened and .focus and .tags==["workspacecheck"] and .query=="partial"'
wtype -s 80 -k Escape -s 150 -M ctrl -k Return -m ctrl
expect '.opened==false'
heddly find workspacecheck | jq -se --arg path "$document" 'length==1 and .[0].target==$path and .[0].tags==["workspacecheck"]'
wtype -s 120 returned -k Return
wait_file "$D/returned"
test "$(cat "$D/returned")" = returned
wait "$invoker"
if [[ -n ${HEDDLY_PREVIOUS:-} ]]; then
    package --previous "$PWD" --next "$HEDDLY_PREVIOUS"
    verify_install "$HEDDLY_PREVIOUS"
    "$D/.local/bin/heddly" find workspacecheck | jq -se --arg path "$document" 'length==1 and .[0].target==$path and .[0].tags==["workspacecheck"]'
    package --previous "$HEDDLY_PREVIOUS"
else
    package --previous "$PWD"
fi
[[ ! -e $action && ! -e $D/.local/bin/heddly && ! -e $XDG_CONFIG_HOME/omarchy/plugins/local.heddly/Picker.qml ]]
echo "Shortcut conflict, file action, workspace change and focus return passed"
