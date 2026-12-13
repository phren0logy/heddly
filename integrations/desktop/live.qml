import QtQuick
import Quickshell
import Quickshell.Io
import "plugin"

ShellRoot {
    readonly property string token: Quickshell.env("HEDDLY_PROBE")
    property bool started: false
    property bool lost: false
    Picker {
        id: picker
        shell: QtObject { property bool sessionLocked: false }
        Component.onCompleted: Qt.callLater(() => open(JSON.stringify({
            kind: "browse", db: Quickshell.env("HEDDLY_DB")
        })))
        Connections {
            target: picker.field
            function onActiveFocusChanged() {
                if (started && !picker.field.activeFocus) lost = true
            }
        }
    }
    IpcHandler {
        target: "probe"
        function ready(): string {
            return picker.ready && picker.field.activeFocus && picker.rows.length === 1 &&
                picker.rows[0].name === token + ".txt" ? token : ""
        }
        function exercise(): string {
            if (!token || ready() !== token) return "blocked"
            started = true
            picker.field.text = token
            return "ok"
        }
        function result(): string {
            if (lost || !started || picker.pending || ready() !== token) return ""
            started = false
            picker.close()
            return picker.opened ? "" : "ok"
        }
    }
}
