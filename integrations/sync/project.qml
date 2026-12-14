import QtQuick
import Quickshell
import Quickshell.Io
import "plugin"

ShellRoot {
    Picker {
        id: picker
        shell: QtObject { property bool sessionLocked: false }
    }
    IpcHandler {
        target: "shell"
        function summon(id: string, payload: string): string {
            const request = JSON.parse(payload)
            if (id !== "local.heddly" || request.db !== Quickshell.env("HEDDLY_DB")
                || request.target !== Quickshell.env("PROJECT_DRAFT")
                || request.kind !== "review" || request.reviewKind !== "draft"
                || "context" in request || "text" in request) return "blocked"
            picker.open(payload)
            return "ok"
        }
        function state(): string {
            return JSON.stringify({opened: picker.opened, focus: picker.field.activeFocus,
                review: picker.reviewing, loading: picker.loadingSuggestions,
                offered: picker.offered, staged: picker.staged, tags: picker.tags,
                rows: picker.rows, pending: !!picker.pending})
        }
    }
}
