import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.Commons
import qs.Commons as Commons
import qs.Ui

Item {
    id: root
    // This overlay is kept loaded by Omarchy. The login check never opens
    // a library and exits immediately unless Always ready is selected.
    Process {
        command: ["heddly", "semantic", "login"]
        running: true
    }
    // Custom libraries require an explicit collection and their own runner.
    Process {
        command: ["heddly", "sync", "run"]
        running: !Quickshell.env("HEDDLY_DB")
    }
    property bool opened: false
    property string mode: ""
    property var itemTags: []
    property var repairPlan: null
    property string oldPath: ""
    readonly property bool repairing: mode === "repair" || mode === "locate"
    property string linkKind: ""
    property string title: ""
    property bool suspended: false
    property bool refreshRequested: false
    property string notice: ""
    property string detail: ""
    readonly property string message: notice ? strings.t(notice) : detail
    readonly property bool rtl: Commons.I18n.rightToLeft
    readonly property string fieldHint: notesMode ? strings.t(mode + "Hint") : strings.t(mode === "locate" ? "link_file" : mode === "repair" ? "reviewPaths" : mode === "link" ? "link_" + linkKind : mode === "idleSeconds" ? "idleHint" : serverInput ? mode : related ? "idea" : renaming ? "newName" : mode === "merge" ? "mergeTarget" : editing ? "input" : mode === "target" ? "paste" : home ? "search" : "filter")
    readonly property bool related: mode === "related"
    property bool lookedUp: false
    readonly property bool managing: mode === "projects" || mode === "manager" || mode === "merge"
    readonly property bool renaming: mode === "rename"
    property bool unused: false
    property int offset: 0
    property int totalTags: 0
    property double catalogueVersion: 0
    property var sourceTag: null
    property string managerQuery: ""
    property string destination: ""
    // The notes folder. Each reply names its folder; a different one resets
    // filters and selection, so collections never mix. Rows are kept by id.
    readonly property bool notesMode: ["notes","notesFolder","notesReview","notesNew"].includes(mode)
    readonly property bool notesListing: mode === "notes" || mode === "notesReview"
    property string notesFolder: ""
    property var notesPins: []
    property var notesTags: []
    property string notesSummary: ""
    // Folder status from Heddly: {level, lines:[{kind, level, text}], review}.
    property var notesStatus: null
    readonly property int notesStatusShown: statusLines.count
    property string notesSource: ""
    property string notesChoice: ""
    property string notesWatch: ""
    property string notesDelivery: ""
    property bool notesMoved: false
    property bool notesDirect: false
    readonly property string currentId: rows[choices.currentIndex]?.id || ""
    readonly property string currentAction: rows[choices.currentIndex]?.action || ""
    readonly property var notesSuggestions: notesTags.filter(t => !notesPins.includes(t) &&
        (!input.text || t.toLowerCase().includes(input.text.toLowerCase()))).slice(0, 8)
    readonly property bool dirty: renaming || mode === "merge" || editing && (staged.length > 0 || input.text.length > 0 || JSON.stringify(tags) !== JSON.stringify(initial))
    function notify(key, error) {
        notice = key
        detail = error || ""
    }

    // Never replace the editor or its selection on theme, language or focus events.
    function revealed() {
        if (!opened) return
        input.forceActiveFocus()
        if (searching || editing || managing || notesListing) invalidate()
    }

    function invalidate() {
        if (!opened || !(home || paged || editing || managing || notesListing || mode === "files" || mode === "folders")) return
        refreshRequested = true
        Qt.callLater(root.drainRefresh)
    }
    function drainRefresh() {
        if (!refreshRequested || pending || !ready) return
        refreshRequested = false
        refresh()
    }
    property var tags: []
    property var nativeTags: []
    property bool reviewing: false
    property bool loadingSuggestions: false
    property bool draftReview: false
    property var offered: []
    property var staged: []
    property int suggestionFocus: -1

    // A private child pipe per focused review. Never forward the target,
    // context, library path, typed prefix or non-suggested tags.
    property var shell: null
    WatchedFile {
        id: helperFile
        path: (Quickshell.env("XDG_CONFIG_HOME") || Quickshell.env("HOME") + "/.config") + "/heddly/review-helper"
    }
    readonly property string reviewHelper: Quickshell.env("HEDDLY_REVIEW_HELPER") || helperFile.text.trim()
    property string activeHelper: ""
    readonly property bool sharingReview: activeHelper !== "" && activeHelper === reviewHelper && ready && editing &&
        reviewing && offered.length > 0 && !shell?.sessionLocked && panel.visible &&
        panel.contentRevealed && input.activeFocus &&
        !input.inputMethodComposing && !discard && !review.opened && !suspended
    readonly property string reviewSlots: sharingReview ? JSON.stringify(offered.map(name => ({
        label: name, checked: tags.includes(name) || staged.includes(name), locked: tags.includes(name)
    }))) : ""
    property int reviewRevision: 0
    onReviewSlotsChanged: {
        ++reviewRevision
        Qt.callLater(root.publishReview)
    }

    function publishReview() {
        const device = reviewDevice.item
        if (device?.connected && sharingReview && device.published !== reviewRevision) {
            device.published = reviewRevision
            device.write(JSON.stringify({version:1, revision:reviewRevision,
                slots:JSON.parse(reviewSlots)}) + "\n")
        }
    }

    function deviceInput(line) {
        if (!sharingReview || !reviewDevice.item?.connected || reviewDevice.item.published !== reviewRevision || line.length > 256) return
        let request
        try { request = JSON.parse(line) } catch (_) { return }
        if (request?.version !== 1 || request.revision !== reviewRevision || Object.keys(request).length !== 3 ||
            !Number.isInteger(request.toggle) || request.toggle < 1 || request.toggle > offered.length) return
        // Accepted toggles change reviewSlots and immediately retire this revision.
        toggleSuggestion(request.toggle - 1)
    }

    // Destroy both pipes on focus loss. Late output from a previous process
    // cannot address a new review, even on a rapid hide and reveal.
    Loader {
        id: reviewDevice
        active: root.sharingReview
        sourceComponent: Process {
            id: device
            property bool connected: false
            property int published: -1
            command: [root.activeHelper]
            stdinEnabled: true
            running: true
            onStarted: {
                connected = true
                Qt.callLater(root.publishReview)
            }
            stdout: SplitParser {
                onRead: data => {
                    if (reviewDevice.item === device) root.deviceInput(data)
                }
            }
            onExited: connected = false
        }
    }

    function toggleSuggestion(i) {
        const name = offered[i]
        if (!ready || !reviewing || !name || tags.includes(name)) return
        staged = staged.includes(name) ? staged.filter(t => t !== name) : staged.concat([name])
    }
    property var rows: []
    property var suggestions: []
    property var counts: []

    // Only markup created here can reach StyledText. Escape every run,
    // including the unmatched parts of filenames, paths and tag names.
    function highlight(runs) {
        return runs.map((part, i) => {
            const safe = part.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
            return i % 2 ? "<b><u>" + safe + "</u></b>" : safe
        }).join("")
    }
    property var pins: []
    property var initial: []
    property string createName: ""
    property var pending: null
    property var first: null
    property bool retiring: false
    property bool browsing: false
    property bool switching: false
    property bool discard: false
    onDiscardChanged: if (discard) confirmation.selectedIndex = 1
    property bool more: false
    property string previous: ""
    property string previousId: ""
    property string queued: ""
    property string database: ""
    property int revision: 0
    property int sentRevision: 0
    // Session-only selections survive picker dismissal. Never mix library paths.
    property var collected: []
    readonly property var basket: collected.filter(entry => entry.db === database)
    readonly property bool batch: mode === "batch"
    readonly property bool editing: mode === "edit" || batch
    function clearBasket() {
        collected = collected.filter(entry => entry.db !== database)
        change("items",previous)
    }
    function collect(item, name) {
        if (basket.some(e => e.item.kind === item.kind && e.item.target === item.target)) {
            notify("alreadyCollected")
            return
        }
        const items = basket.map(e => e.item).concat([item])
        if (items.length > 32 || unescape(encodeURIComponent(JSON.stringify(items))).length > 49152) {
            notify("basketFull")
            return
        }
        collected = collected.concat([{db:database,item:item,name:name || item.target}])
        notify("",strings.t("collected").arg(Commons.I18n.formatNumber(basket.length)))
    }
    readonly property bool home: mode === "items"
    readonly property bool preview: mode === "preview"
    readonly property bool missing: mode === "missing"
    readonly property bool paged: preview || missing
    property var projectTags: []
    property var picked: []
    property var failedItems: []
    property bool focusFailure: false
    property double projectVersion: -1
    property bool reloadProject: false
    readonly property bool searching: paged || home || mode === "files" || mode === "folders" || mode === "drafts"
    readonly property bool saving: pending !== null && ["save","apply_basket","collect","choose","open_project","locate","confirm_repair","link","target","back","change_tag","notes_open","notes_add","notes_folder"].includes(pending.op)
    readonly property bool ready: opened && mode !== "" && worker.running && !saving
    readonly property var colors: Commons.Color.menu
    readonly property int gap: Style.spacing.md
    property alias field: input
    Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

    function open(payloadJson) {
        if (suspended) {
            suspended = false
            opened = true
            notify(worker.running ? "resumed" : "failed")
            Qt.callLater(root.revealed)
            return
        }
        if (opened || retiring || worker.running) {
            notify("busy")
            return
        }
        let p
        try { p = JSON.parse(payloadJson) } catch (_) { return }
        if (!p || typeof p.db !== "string" || !p.db.startsWith("/") || p.db.includes("\u0000")) return
        const kind = p.kind === "review" ? p.reviewKind : p.kind
        if (p.kind === "review" && typeof p.ticket !== "string") return
        if (p.kind !== "browse" && p.kind !== "notes" && !(typeof p.target === "string" &&
            ((kind === "file" && p.target.startsWith("/")) || ["draft","url","app"].includes(kind) || (kind === "item" && p.kind === "review")))) return
        activeHelper = p.kind === "review" && reviewHelper.startsWith("/") ? reviewHelper : ""
        draftReview = kind === "draft"
        database = p.db
        notesDirect = p.kind === "notes"
        browsing = p.kind === "browse" || notesDirect
        mode = notesDirect ? "notes" : browsing ? "items" : ""
        first = browsing ? null : kind === "item" ? {op:"begin_item",id:p.target,ticket:p.ticket} : {op:"begin",kind:kind,target:p.target,ticket:p.ticket}
        opened = true
        watchdog.restart()
        notify("")
        worker.command = ["heddly", "--db", p.db, "overlay"]
        worker.stdinEnabled = true
        worker.running = true
        Qt.callLater(function() { input.forceActiveFocus() })
    }

    function close() {
        if (saving) return
        if (dirty) {
            destination = ""
            queued = ""
            suspended = true
            opened = false
            return
        }
        finish()
    }

    function finish() {
        suspended = false
        refreshRequested = false
        retiring = worker.running
        opened = false
        stopLookup()
        watchdog.stop()
        pending = null
        first = null
        queued = ""
        mode = ""
        itemTags = []
        repairPlan = null
        oldPath = ""
        database = previous = previousId = title = createName = ""
        sourceTag = null
        destination = managerQuery = ""
        unused = false
        activeHelper = ""
        settingsProcess.running = false
        preferences = null
        server = ({})
        loadingSuggestions = reviewing = draftReview = false
        offered = staged = []
        suggestionFocus = -1
        picked = failedItems = projectTags = []
        focusFailure = reloadProject = false
        pins = tags = initial = rows = suggestions = nativeTags = []
        notesPins = notesTags = []
        notesFolder = notesSummary = notesSource = notesWatch = notesDelivery = ""
        notesStatus = null
        notesMoved = notesDirect = false
        discard = false
        input.text = ""
        worker.stdinEnabled = false
        worker.running = false
    }

    function send(req) {
        if (!opened || pending || !worker.running) return
        const line = JSON.stringify(req) + "\n"
        if (unescape(encodeURIComponent(line)).length > 65536) {
            notify("long")
            return
        }
        watchdog.restart()
        sentRevision = revision
        pending = req
        worker.write(line)
    }

    function change(next, text) {
        switching = true
        mode = next
        input.text = text || ""
        switching = false
        notify(worker.running ? "" : "failed")
        discard = false
        input.forceActiveFocus()
        changed()
    }

    function changed() {
        if (switching || !opened) return
        stopLookup()
        offset = 0
        revision++
        queued = ""
        // Typing a new note's title rebuilds the rows; remember note vs proposal.
        notesChoice = mode === "notesNew" ? rows[choices.currentIndex]?.action || "" : ""
        rows = []
        suggestions = []
        counts = []
        more = false
        refresh()
    }

    function refresh() {
        if (!ready || pending) return
        if (editing) send({op:"query",text:input.text})
        else if (managing) send({op:"catalogue",text:input.text,unused:mode === "manager" && unused,
            offset:offset,exclude:mode === "merge" ? sourceTag.name : null})
        else if (paged) {
            send({op:"search",text:input.text,tags:missing ? [] : projectTags,scope:mode,offset:offset,refresh:reloadProject})
            reloadProject = false
        } else if (searching) send({op:"search",text:input.text,tags:mode === "drafts" ? [] : pins,scope:mode})
        else if (mode === "notes") send({op:"notes",folder:notesFolder || null,text:input.text,tags:notesPins,watch:notesWatch || null})
        else if (mode === "notesReview") send({op:"notes_review",folder:notesFolder})
        else if (mode === "notesFolder") {
            rows = input.text.trim() ? [{action:"notesUse", detail:input.text.trim()}] : []
            choices.currentIndex = rows.length ? 0 : -1
        } else if (mode === "notesNew") {
            const notesAction = rows[choices.currentIndex]?.action || notesChoice
            // Build the list before assigning it: an in-place push would not reach the view.
            const next = [{action:"notesSave", detail:notesPins.length ? strings.t("notesWithTags").arg(notesPins.join(", ")) : ""}]
            if (notesSource) next.push({action:"notesPropose", detail:strings.t("notesAbout").arg(notesSource)})
            rows = next
            // Typing rebuilds these rows; keep the chosen action highlighted.
            const chosen = rows.findIndex(r => r.action === notesAction)
            choices.currentIndex = Math.max(chosen, 0)
        }
        else if (inSettings) {
            settingsRows()
        } else if (mode === "basket") {
            rows = basket.map(e => ({name:e.name, detail:e.name === e.item.target ? "" : e.item.target}))
            choices.currentIndex = rows.length ? 0 : -1
        } else if (mode === "actions") {
            const actions = ["target","drafts","files","folders","preview","manager","related","basket","notes","settings"]
            if (previousId.length) actions.unshift("edit")
            const selected = rows[choices.currentIndex]
            const query = input.text.toLowerCase()
            const commands = actions.filter(a => strings.t(a).toLowerCase().includes(query))
                .map(a => ({action:a}))
            const previews = itemTags.map(tag => ({tag:tag, name:strings.t("previewTag").arg(tag)}))
                .filter(row => row.name.toLowerCase().includes(query))
            rows = commands.concat(previews)
            choices.currentIndex = rows.length ? Math.max(0,rows.findIndex(row =>
                row.action === selected?.action && row.tag === selected?.tag)) : -1
        } else if (mode === "locate") {
            rows = [{action:"review", detail:strings.t("oldPath").arg(oldPath)}]
            choices.currentIndex = 0
        } else if (mode === "repair") {
            const p = repairPlan
            const c = p.conflict
            const paths = strings.t("oldPath").arg(p.old) + "\n" + strings.t("newPath").arg(p.path)
            rows = c ? [{action:"cancel",detail:paths + "\n" + strings.t("conflictItem").arg(c.id) +
                "\n" + strings.t("otherTags").arg(c.tags.join(", ")) + "\n" + strings.t("originalTags").arg(c.original_tags.join(", "))}]
                : [{action:"cancel", detail:paths}, {action:"repairFile",detail:strings.t(p.evidence) + "\n" + strings.t("sharePath")}]
            choices.currentIndex = 0
        } else if (mode === "link") {
            rows = input.text ? [{detail:input.text,action:"link"}] : []
            choices.currentIndex = rows.length ? 0 : -1
        } else if (mode === "target") {
            rows = input.text ? [{detail:input.text,action:"paste"}] : []
            choices.currentIndex = rows.length ? 0 : -1
        }
    }

    function receive(data) {
        if (!opened && !suspended) return
        let r
        try { r = JSON.parse(data) } catch (_) { worker.running = false; return }
        if (r.event === "suggestions") {
            if (loadingSuggestions && reviewing) {
                loadingSuggestions = false
                offered = r.names
                if (r.unavailable && !message) notify("reviewUnavailable")
            }
            return
        }
        if (r.event === "titles") {
            if (home || paged) invalidate()
            return
        }
        if (!pending) return
        watchdog.stop()
        Qt.callLater(root.drainRefresh)
        const req = pending
        pending = null
        if (["query","search","catalogue","notes","notes_review"].includes(req.op) && sentRevision !== revision) {
            refresh()
            return
        }
        if (r.error) {
            if (req.op === "confirm_repair") change("locate",repairPlan.path)
            queued = ""
            notify("", r.error)
            // An open or save for a folder that changed: show the new one.
            if (["notes_open","notes_add"].includes(req.op)) {
                notesFolder = ""
                if (mode !== "notes") change("notes")
                else invalidate()
            }
            return
        }
        if (r.notes) { receiveNotes(req, r); return }
        if (req.op === "notes_review") {
            if (r.folder !== notesFolder) { change("notes"); return }
            if (r.status) notesStatus = r.status
            keepRows(r.review)
            return
        }
        if (r.added) {
            notesWatch = r.saved === "local" ? r.path : ""
            notesDelivery = r.delivery || ""
            notesSource = ""
            change("notes")
            if (r.saved === "local") notify("", strings.t("notesSaved").arg(r.path).arg(r.delivery || ""))
            else notify("", strings.t("notesUnknown").arg(r.reason || ""))
            return
        }
        if (req.op === "collect") {
            collect(r.item, editing ? title : rows.find(row => row.id === req.id)?.name)
            return
        }
        if (r.applied) {
            tags = initial = []
            clearBasket()
            notify("basketSaved")
            return
        }
        if (req.op === "open_project") {
            if (!r.failed.length) { finish(); return }
            picked = []
            failedItems = r.failed
            focusFailure = true
            reloadProject = true
            notify("", strings.t("projectFailed").arg(Commons.I18n.formatNumber(r.opened)).arg(Commons.I18n.formatNumber(r.failed.length)))
            refresh()
            return
        }
        if (r.locate) {
            oldPath = r.locate
            change("locate",r.changed ? oldPath : "")
            input.selectAll()
            return
        }
        if (r.repair) {
            repairPlan = r.repair
            change("repair")
            return
        }
        if (r.repaired) {
            if (!browsing) { finish(); return }
            repairPlan = null
            previousId = r.repaired
            change("items",previous)
            notify("repaired")
            return
        }
        if (r.link) {
            previousId = r.link
            linkKind = r.kind
            change("link")
            return
        }
        if (r.linked) {
            change("items",previous === r.linked.slice(0,8) ? "" : previous)
            notify("linked")
            return
        }
        if (r.changed) {
            pins = [...new Set(pins.map(t => t === req.old || t === req.new ? r.changed : t))]
            unused = false
            change("manager", r.changed)
            sourceTag = null
            return
        }
        if (r.deferred) {
            Quickshell.execDetached(["omarchy-launch-tui","--app-id=TUI.float","--title=Heddly",
                "heddly","--db",database,"prompt","--",r.deferred])
            close()
            return
        }
        if (r.done) { finish(); return }
        if (r.back) {
            tags = nativeTags = initial = []
            title = ""
            change("items",previous)
            return
        }
        if (["query","search","catalogue"].includes(req.op)) {
            const selected = rows[choices.currentIndex]
            let keep = editing ? selected : selected?.id || (home ? previousId : "")
            if (home) previousId = ""
            if (paged) {
                if (preview && failedItems.length && focusFailure) {
                    keep = r.rows.find(row => failedItems.includes(row.id))?.id || keep
                    focusFailure = false
                }
                if (projectVersion !== r.version && picked.length) {
                    picked = []
                    notify("projectChanged")
                }
                projectVersion = r.version
                totalTags = r.total
                offset = r.offset
                rows = r.rows
                picked = picked.filter(id => !rows.some(row => row.id === id && !row.selectable))
            } else if (managing) {
                catalogueVersion = r.version
                totalTags = r.total
                offset = r.offset
                rows = r.rows
            } else if (editing) {
                createName = r.create || ""
                rows = createName ? r.rows.concat([createName]) : r.rows
            } else {
                more = r.total > r.rows.length
                counts = home ? r.counts : []
                suggestions = home ? r.suggestions : []
                if (home && /^(\/|https?:\/\/|file:|dashtext:\/\/open\/)/i.test(input.text))
                    r.rows.unshift({detail:input.text,action:"paste"})
                rows = r.rows
                if (r.unavailable) notify("unavailable")
                else if (notice === "unavailable") notify("")
            }
            let i = keep ? rows.findIndex(row => editing ? row === keep : row.id === keep) : -1
            choices.currentIndex = rows.length ? Math.max(i,0) : -1
            const key = queued
            queued = ""
            if (key === "back") leave()
            else if (key) run(key)
            return
        }
        reviewing = !!r.review
        loadingSuggestions = !!r.review?.pending
        offered = r.review?.names || []
        staged = []
        initial = r.tags
        tags = initial.concat(r.review?.prefill || [])
        if (r.review?.unavailable) notify("reviewUnavailable")
        nativeTags = r.native || []
        title = r.title
        if (req.op === "begin" || req.op === "begin_item") {
            mode = "edit"
            input.forceActiveFocus()
            refresh()
        } else change("edit")
    }

    // Replace rows, keeping the highlighted note by id. If it vanished, the
    // next Enter only warns, so an update never opens a different note.
    function keepRows(next) {
        const keep = rows[choices.currentIndex]?.id || ""
        rows = next
        const i = keep ? rows.findIndex(row => row.id === keep) : -1
        if (keep && i < 0) notesMoved = true
        choices.currentIndex = rows.length ? Math.max(i,0) : -1
    }

    function receiveNotes(req, r) {
        const switched = r.changed || (notesFolder !== "" && r.folder !== notesFolder)
        if (switched) {
            notesPins = []
            notesWatch = notesDelivery = notesSource = ""
            rows = []
            notify("", strings.t("notesSwitched").arg(r.folder || ""))
        }
        notesFolder = r.folder || ""
        notesTags = r.tags || []
        // Newer Heddly sends the counts and the status lines apart.
        notesSummary = (r.status ? r.counts : r.summary) || ""
        notesStatus = r.status || null
        if (r.delivery && r.delivery.id === notesWatch) notesDelivery = r.delivery.text
        if (!notesFolder) {
            if (mode !== "notesFolder") change("notesFolder")
            return
        }
        if (req.op === "notes_folder") {
            notify("")
            change("notes")
            return
        }
        if (mode !== "notes") return
        keepRows(r.rows)
        const key = queued
        queued = ""
        if (key === "back") back()
        else if (key) run(key)
    }

    function pinNote(value) {
        if (!value || saving) return
        notesPins = notesPins.includes(value) ? notesPins.filter(t => t !== value) : notesPins.concat([value])
        change("notes")
    }

    function pin(value) {
        if (!home || !value || saving) return
        pins = pins.includes(value) ? pins.filter(t => t !== value) : pins.concat([value])
        change("items")
    }

    function removeTag(value) {
        if (ready && editing) tags = tags.filter(t => t !== value)
    }

    function remember() {
        previous = input.text
        previousId = rows[choices.currentIndex]?.id || ""
    }

    function startPreview(tags) {
        picked = failedItems = []
        projectTags = tags
        projectVersion = -1
        reloadProject = false
        change(tags.length ? "preview" : "projects", tags.length ? "" : previous)
    }

    function toggleUnused() {
        if (mode !== "manager") return
        unused = !unused
        changed()
    }

    function page(step) {
        if (pending || offset + step < 0 || offset + step >= totalTags) return
        offset += step
        rows = []
        refresh()
    }

    function run(key) {
        if (saving || discard) return
        if (pending || !mode) { queued = key; return }
        if (!ready) return
        const i = choices.currentIndex
        const row = rows[i]
        if (key === "collect") {
            if (editing && !batch) send({op:"collect"})
            else if (row?.id) send({op:"collect",id:row.id})
            else notify("collectHelp")
            return
        }
        if (mode === "basket") {
            if (!basket.length) return
            if (key === "remove" && row) {
                const remove = basket[i]
                collected = collected.filter(e => e.db !== database || e.item.kind !== remove.item.kind || e.item.target !== remove.item.target)
                refresh()
                choices.currentIndex = Math.min(i,rows.length-1)
            } else if (key === "clear") clearBasket()
            else {
                tags = initial = []
                change("batch")
            }
            return
        }
        if (notesMode) { runNotes(key, row); return }
        if (key === "basket" && home) { remember(); change("basket"); return }
        if (inSettings) { applySetting(row?.action); return }
        if (mode === "locate") {
            if (input.text) send({op:"locate",text:input.text})
            else notify("link_file")
            return
        }
        if (mode === "repair") {
            if (row?.action === "repairFile") send({op:"confirm_repair"})
            else back()
            return
        }
        if (missing) {
            if (row?.unbound || row?.kind === "file") send({op:"choose",id:row.id,edit:true})
            else if (row) notify("missingHelp")
            return
        }
        if (preview) {
            if (key === "edit") {
                if (picked.length) send({op:"open_project",ids:picked})
            } else if (row?.selectable) {
                picked = picked.includes(row.id) ? picked.filter(id => id !== row.id) : picked.concat([row.id])
            }
            return
        }
        if (mode === "projects") {
            if (row) startPreview([row.name])
            return
        }
        if (key === "preview" || row?.action === "preview") {
            if (home) remember()
            startPreview(pins)
            return
        }
        if (key === "related" && home) {
            remember()
            change("related",previous)
            lookup()
            return
        }
        if (related) {
            if (!row) lookup()
            else {
                pins = pins.concat([row.name])
                change("items")
            }
            return
        }
        if (renaming || mode === "merge") {
            destination = renaming ? input.text.trim() : row?.name || ""
            if (destination && destination !== sourceTag.name) review.selectedIndex = 0
            else {
                destination = ""
                if (renaming) notify("newName")
            }
            return
        }
        if (mode === "manager" && row) {
            if (key === "rename" || key === "merge") {
                sourceTag = {name:row.name, count:row.count, version:catalogueVersion}
                managerQuery = input.text
                change(key, key === "rename" ? row.name : "")
                if (renaming) input.selectAll()
            } else {
                pins = [row.name]
                change("items")
            }
            return
        }
        if (key === "pin") { pin(suggestions[0]); return }
        if (key === "actions" && home) {
            itemTags = row?.tags || []
            remember()
            change("actions")
            return
        }
        if (mode === "actions" && row?.tag) {
            startPreview([row.tag])
            return
        }
        if (editing) {
            if (key === "edit") {
                if (input.text.trim()) { notify("unconfirmed"); return }
                if (batch) {
                    if (tags.length) send({op:"apply_basket",items:basket.map(e => e.item),tags:tags})
                    else notify("chooseTags")
                } else send({op:"save",tags:tags.concat(staged)})
            } else if (row) {
                staged = staged.filter(t => t !== row)
                tags = tags.includes(row) ? tags.filter(t => t !== row) : tags.concat([row])
                change(batch ? "batch" : "edit")
            }
            return
        }
        if (!row) return
        if (home) remember()
        if (mode === "link") {
            send({op:"link",id:previousId,text:input.text})
        } else if (row.action === "paste") {
            if (home) previous = ""
            send({op:"target",text:input.text})
        } else if (row.action === "edit") {
            send({op:"choose",id:previousId,edit:true})
        } else if (row.action === "settings") {
            change("settings")
            requestSettings({op:"show"})
        } else if (row.action === "related") {
            change("related",previous)
            lookup()
        } else if (row.action) change(row.action)
        else {
            send({op:"choose",id:row.id,edit:key==="edit" || mode==="drafts"})
        }
    }

    function runNotes(key, row) {
        if (key === "notesFolder") { change("notesFolder", notesFolder); input.selectAll(); return }
        if (!notesFolder && mode !== "notesFolder") { change("notesFolder"); return }
        if (key === "notesReview") { change("notesReview"); return }
        if (key === "notesNew") {
            notesSource = mode === "notes" ? row?.id || "" : ""
            change("notesNew")
            return
        }
        if (mode === "notes" && key === "pin") { pinNote(notesSuggestions[0]); return }
        if (mode === "notesFolder") {
            if (input.text.trim()) send({op:"notes_folder",path:input.text.trim()})
            else notify("", strings.t("notesFolderHint"))
            return
        }
        if (mode === "notesNew") {
            const title = input.text.trim()
            if (!title) { notify("", strings.t("notesNewHint")); return }
            const propose = row?.action === "notesPropose"
            send({op:"notes_add",folder:notesFolder,title:title,tags:notesPins,
                source:propose ? notesSource : null,draft:propose})
            return
        }
        if (!row?.id) return
        if (notesMoved) {
            notesMoved = false
            notify("", strings.t("notesMoved"))
            return
        }
        send({op:"notes_open",folder:notesFolder,id:row.id})
    }

    function leave() {
        if (saving) return
        if (batch) { tags = initial = []; change("basket"); return }
        if (editing && browsing && worker.running) {
            if (pending) { queued = "back"; return }
            send({op:"back"})
        } else finish()
    }

    function back() {
        if (saving) return
        if (discard) { discard = false; return }
        if (reviewing) { finish(); return }
        if (inSettings) {
            if (settingsProcess.running) {
                settingsProcess.running = false
                settingsProcess.request = null
            }
            if (mode === "idleSeconds") change("memory")
            else if (mode === "serverModel") change("serverEndpoint",server.endpoint)
            else if (mode === "serverAccess") change("serverModel",server.model)
            else change(mode === "settings" ? "actions" : "settings")
            return
        }
        if (mode === "basket") { change("items",previous); return }
        if (mode === "repair") { change("locate",repairPlan.path); return }
        if (mode === "locate") {
            if (browsing) change("items",previous)
            else finish()
            return
        }
        if (missing) { change("settings"); return }
        if (preview || mode === "projects") {
            picked = failedItems = projectTags = []
            reloadProject = false
            change("items",previous)
            return
        }
        if (related || mode === "link") { change("items",previous); return }
        if (renaming || mode === "merge") {
            destination = ""
            change("manager", managerQuery)
            sourceTag = null
            return
        }
        if (mode === "notesNew" || mode === "notesReview" || (mode === "notesFolder" && notesFolder)) { change("notes"); return }
        if (mode === "notesFolder") { notesDirect ? close() : change("actions"); return }
        if (input.text) { input.text = ""; return }
        if (mode === "notes") {
            if (notesPins.length) pinNote(notesPins[notesPins.length-1])
            else if (notesDirect) close()
            else change("actions")
            return
        }
        if (editing) {
            if (dirty) discard = true
            else leave()
        } else if (home && pins.length) pin(pins[pins.length-1])
        else if (!mode || home) close()
        else if (mode === "actions" || mode === "manager" || searching) change("items",previous)
        else change("actions")
    }

    readonly property bool serverInput: mode === "serverEndpoint" || mode === "serverModel"
    readonly property bool inSettings: ["settings","memory","idleSeconds","serverAccess"].includes(mode) || serverInput
    function validSeconds() { return /^[1-9][0-9]{0,3}$/.test(input.text) && Number(input.text) <= 3600 }

    function memorySummary(memory) {
        return memory.mode === "balanced" ? strings.t("balancedTime").arg(Commons.I18n.formatNumber(memory.seconds))
            : strings.t(memory.mode)
    }
    property var preferences: null
    property var server: ({})

    function settingsRows() {
        if (!preferences || settingsProcess.running) { rows = []; return }
        let options
        if (mode === "memory") {
            options = ["on_demand","balanced","always_ready"].filter(a =>
                strings.t(a).toLowerCase().includes(input.text.toLowerCase()))
        } else if (mode === "idleSeconds") {
            options = validSeconds() ? ["save"] : []
        } else if (serverInput) {
            options = input.text.trim() ? ["next"] : []
        } else if (mode === "serverAccess") {
            options = ["testServer",server.roles ? "disableRoles" : "enableRoles",
                server.keyring ? "disableKey" : "enableKey","searchOnly","shareDocuments"]
        } else {
            options = ["off","lightweight","server"]
            if (preferences.profile !== "server") options.push("memory")
            if (typeof preferences.sync_enabled === "boolean") options.push(preferences.sync_enabled ? "disableSync" : "enableSync")
            options.push("missing")
            if (preferences.can_toggle) options.push(preferences.keypad ? "disableKeypad" : "enableKeypad")
            options = options.filter(a => strings.t(a).toLowerCase().includes(input.text.toLowerCase()))
        }
        rows = options.map(a => ({action:a, active:mode === "memory" ? a === preferences.memory.mode : mode === "settings" && a === preferences.profile,
            detail: a.endsWith("Sync") ? strings.t("syncHelp") : a === "memory" ? memorySummary(preferences.memory)
                : a === "balanced" && preferences.memory.mode === a ? memorySummary(preferences.memory)
                : mode === "memory" ? strings.t(a + "Help")
                : a === "lightweight" && !preferences[a] ? strings.t("notInstalled")
                : a === "server" && preferences.server ? preferences.server.endpoint : ""}))
        choices.currentIndex = rows.length ? 0 : -1
    }

    function applySetting(action) {
        if (!action || settingsProcess.running) return
        if (action === "missing") {
            reloadProject = true
            change("missing")
        } else if (action === "memory") {
            change("memory")
        } else if (mode === "memory") {
            if (action === "balanced") {
                change("idleSeconds", String(preferences.memory.seconds || 60))
                input.selectAll()
            } else requestSettings({op:"memory",memory:{mode:action}})
        } else if (mode === "idleSeconds" && validSeconds()) {
            requestSettings({op:"memory",memory:{mode:"balanced",seconds:Number(input.text)}})
        } else if (action === "server") {
            server = Object.assign({endpoint:"",model:"",roles:false,keyring:false}, preferences.server || {})
            change("serverEndpoint",server.endpoint)
        } else if (mode === "serverEndpoint") {
            server.endpoint = input.text.trim()
            change("serverModel",server.model)
        } else if (mode === "serverModel") {
            server.model = input.text.trim()
            change("serverAccess")
        } else if (mode === "serverAccess") {
            if (action.endsWith("Roles") || action.endsWith("Key")) {
                server[action.endsWith("Roles") ? "roles" : "keyring"] = action.startsWith("enable")
                notify("")
                settingsRows()
                return
            }
            const config = Object.assign({},server,{documents:action === "shareDocuments"})
            requestSettings(action === "testServer" ? {op:"test",server:config}
                : {op:"enable",server:config,share_tags_and_queries:true})
        } else if (action.endsWith("Sync")) {
            requestSettings({op:"sync",enabled:action === "enableSync"})
        } else if (action.endsWith("Keypad")) {
            requestSettings({op:"keypad",enabled:!preferences.keypad})
        } else if (action !== "off" && !preferences[action]) notify("notInstalled")
        else requestSettings({op:"local",profile:action})
    }

    function requestSettings(request) {
        settingsProcess.request = request
        settingsProcess.stdinEnabled = true
        settingsProcess.running = true
        rows = []
        notify("loading")
    }

    Process {
        id: settingsProcess
        property var request: null
        command: ["heddly","--db",root.database,"settings"]
        onStarted: {
            write(JSON.stringify(request))
            stdinEnabled = false
        }
        stdout: StdioCollector { id: settingsAnswer }
        onExited: code => {
            if (!root.opened || !root.inSettings || !request) return
            const op = request.op
            request = null
            let result
            try { result = JSON.parse(settingsAnswer.text) } catch (_) {}
            if (code !== 0 || !result?.profile) {
                root.notify("settingsError")
                root.settingsRows()
                return
            }
            root.preferences = result
            if (op === "test") {
                root.settingsRows()
                root.notify("tested")
            } else root.change(op === "memory" ? "memory" : "settings")
        }
    }

    // A separate, cancellable request never delays or replaces fuzzy results.
    function stopLookup() {
        lookedUp = false
        semantic.payload = ""
        if (semantic.running) semantic.running = false
    }

    function lookup() {
        if (!input.text.trim() || semantic.running || semantic.busy) return
        if (unescape(encodeURIComponent(input.text.trim())).length > 512) {
            notify("shorter")
            return
        }
        notify("")
        semantic.payload = JSON.stringify({version:2,op:"recommend",query:input.text.trim()})
        semantic.requestRevision = revision
        semantic.command = ["heddly","--db",database,"api"]
        semantic.stdinEnabled = true
        semantic.busy = true
        semantic.running = true
    }

    Process {
        id: semantic
        property int requestRevision: 0
        property bool busy: false
        property string payload: ""
        onStarted: {
            write(payload)
            payload = ""
            stdinEnabled = false
        }
        stdout: StdioCollector { id: answer }
        onExited: {
            busy = false
            if (!root.opened || !root.related || requestRevision !== root.revision) return
            root.lookedUp = true
            let result
            try { result = JSON.parse(answer.text) } catch (_) {}
            if (!result?.available) {
                root.notify("semanticUnavailable")
                return
            }
            root.rows = result.suggestions.filter(t => !root.pins.includes(t)).map(t => ({name:t}))
            choices.currentIndex = root.rows.length ? 0 : -1
        }
    }

    // Watch metadata changes only. Never read SQLite bytes from the shell.
    FileView {
        path: root.opened && root.database ? root.database + "-wal" : ""
        watchChanges: true
        preload: false
        printErrors: false
        onFileChanged: root.invalidate()
    }
    Connections {
        target: strings
        function onStringsChanged() {
            if (root.opened && (root.mode === "actions" || root.inSettings)) root.refresh()
        }
    }
    function disconnected() {
        pending = null
        queued = ""
        if (!editing && !managing && !renaming) mode = ""
        notify("failed")
    }

    // Follow inbound changes while a notes list is on screen. Polls only when
    // idle; Heddly rereads changed files only.
    Timer {
        interval: 3000
        repeat: true
        running: root.opened && root.notesListing && root.notesFolder !== ""
        onTriggered: root.invalidate()
    }

    // Never trap keyboard focus behind a stalled opener or disconnected worker.
    Timer {
        id: watchdog
        interval: 20000
        onTriggered: {
            worker.running = false
            root.disconnected()
        }
    }

    Process {
        id: worker
        onStarted: if (root.opened) root.first ? root.send(root.first) : root.refresh()
        stdout: SplitParser { onRead: data => root.receive(data) }
        onExited: {
            root.retiring = false
            watchdog.stop()
            if (root.opened || root.suspended) root.disconnected()
        }
    }

    component LabelText: Text {
        textFormat: Text.PlainText
        font.family: Style.font.menuFamily
        font.pixelSize: Style.font.body
        color: root.colors.text
        elide: Text.ElideRight
        verticalAlignment: Text.AlignVCenter
    }

    // Escape clears typed filters before leaving some screens. Home also
    // removes one pin at a time, while the Close button always dismisses.
    readonly property bool escapeClears: !!input.text && !reviewing && !inSettings && !paged && (!notesMode || mode === "notes")
        && !repairing && !related && !renaming && !["link","merge","projects"].includes(mode)
    readonly property bool escapeUnpins: home && !input.text && pins.length > 0
    readonly property string primaryKey: editing && input.text.trim() ? ""
        : preview || (editing && !reviewing) ? "Ctrl+Enter" : "Enter"
    readonly property string keyGuide: strings.t(notesMode ? mode + "Keys" :
        home ? (escapeClears ? "searchKeys" : escapeUnpins ? "pinnedKeys" : "choose")
        : mode === "repair" ? "dialogKeys" : preview ? "projectKeys" : missing ? "missingKeys" : mode === "basket" ? "basketHelp"
        : mode === "drafts" ? "draftKeys" : batch ? "batchKeys"
        : reviewing ? (suggestionFocus >= 0 ? "focusKeys" : offered.length ? "reviewKeys" : "completeKeys")
        : editing ? (input.text ? "typingKeys" : "hint") : renaming ? "renameKeys" : mode === "actions" ? "actionKeys"
        : managing ? "moveKeys" : "select")

    function actionKey(action) {
        return action === "edit" ? "Ctrl+Enter" : action === "preview" ? "Ctrl+P" : action === "related" ? "Ctrl+J" : ""
    }

    component KeyCap: Rectangle {
        id: cap
        required property string shortcut
        property color ink: root.colors.text
        visible: shortcut.length > 0
        implicitWidth: keyText.implicitWidth + Style.space(10)
        implicitHeight: keyText.implicitHeight + Style.space(4)
        radius: Math.min(Style.cornerRadius, Style.space(4))
        color: Qt.rgba(ink.r, ink.g, ink.b, 0.11)
        LabelText {
            id: keyText
            anchors.centerIn: parent
            text: cap.shortcut
            font.pixelSize: Style.font.caption
            color: cap.ink
        }
    }

    component Pill: Rectangle {
        id: pill
        property string caption
        property string shortcut: ""
        Accessible.role: Accessible.Button
        Accessible.onPressAction: if (enabled) clicked()
        readonly property color ink: primary || mouse.containsMouse ? root.colors.selectedText : root.colors.text
        Accessible.name: caption
        Accessible.description: shortcut
        property bool primary: false
        signal clicked()
        implicitHeight: Style.space(32)
        implicitWidth: label.implicitWidth + root.gap * 2 + (shortcut ? badge.implicitWidth + Style.spacing.sm : 0)
        radius: Style.cornerRadius
        color: primary || mouse.containsMouse ? root.colors.selectedBackground : "transparent"
        border.width: 1
        border.color: root.colors.border
        opacity: enabled ? 1 : 0.55
        Row {
            anchors.centerIn: parent
            spacing: Style.spacing.sm
            LabelText {
                id: label
                anchors.verticalCenter: parent.verticalCenter
                width: Math.max(0, Math.min(implicitWidth, pill.width - root.gap - (pill.shortcut ? badge.implicitWidth + parent.spacing : 0)))
                text: pill.caption
                color: pill.ink
            }
            KeyCap {
                id: badge
                anchors.verticalCenter: parent.verticalCenter
                shortcut: pill.shortcut
                ink: pill.ink
            }
        }
        MouseArea {
            id: mouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: pill.clicked()
        }
    }

    OverlayWindow {
        id: panel
        shown: root.opened
        onContentRevealedChanged: if (contentRevealed) Qt.callLater(root.revealed)
        WlrLayershell.namespace: "omarchy-heddly"
        Rectangle { anchors.fill: parent; color: root.colors.scrim }
        BorderSurface {
            anchors.centerIn: parent
            width: Math.min(Style.space(650), panel.width - 2 * Style.gapsOut)
            height: Math.min(Style.space(root.reviewing || root.preview ? 550 : root.home ? 510 : root.editing ? 418 : 440), panel.height - 2 * Style.gapsOut)
            color: root.colors.background
            radius: Style.cornerRadius
            borderSpec: Border.surfaceSpec("menu", "border", root.colors.border, Math.max(1, Style.space(2)))
            ColumnLayout {
                anchors.fill: parent
                anchors.margins: Style.spacing.panelPadding
                spacing: root.gap
                LabelText {
                    Layout.fillWidth: true
                    visible: root.editing || (!root.home && root.mode !== "")
                    wrapMode: root.renaming || root.mode === "merge" ? Text.WrapAnywhere : Text.NoWrap
                    font.pixelSize: Style.font.title
                    font.bold: true
                    elide: root.renaming || root.mode === "merge" ? Text.ElideNone : Text.ElideMiddle
                    text: root.batch || root.mode === "basket" ? strings.t(root.batch ? "batchTitle" : "basketTitle").arg(Commons.I18n.formatNumber(root.basket.length))
                        : root.preview ? strings.t("projectTitle").arg(root.projectTags.join(" · ")) : root.renaming || root.mode === "merge" ? strings.t(root.mode).arg(root.sourceTag?.name || "")
                        : root.editing ? root.title : root.mode ? strings.t(root.mode) : ""
                }
                LabelText {
                    Layout.fillWidth: true
                    visible: root.mode === "idleSeconds"
                    text: strings.t("idleHint")
                    wrapMode: Text.Wrap
                }
                LabelText {
                    Layout.fillWidth: true
                    visible: root.mode === "serverAccess"
                    wrapMode: Text.WrapAnywhere
                    elide: Text.ElideNone
                    text: strings.t("disclosure").arg(root.server.endpoint || "").arg(root.server.model || "")
                }
                LabelText {
                    Layout.fillWidth: true
                    visible: root.nativeTags.length > 0
                    text: strings.t("native").arg(root.nativeTags.join(", "))
                    opacity: 0.7
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: root.gap
                    LabelText { text: root.editing ? "#" : ""; color: root.colors.selectedText }
                    Item {
                        Layout.fillWidth: true
                        Layout.preferredHeight: Style.space(34)
                        LabelText {
                            anchors.fill: parent
                            visible: input.text.length === 0
                            opacity: 0.72
                            text: root.mode === "basket" ? strings.t("basketKeys") : root.fieldHint
                        }
                        TextInput {
                            id: input
                            anchors.fill: parent
                            verticalAlignment: TextInput.AlignVCenter
                            color: root.colors.text
                            selectionColor: root.colors.selectedBackground
                            selectedTextColor: root.colors.selectedText
                            font.family: Style.font.menuFamily
                            font.pixelSize: Style.font.title
                            clip: true
                            maximumLength: 4096
                            focus: true
                            onActiveFocusChanged: if (activeFocus && root.opened) root.invalidate()
                            readOnly: root.mode === "repair" || root.mode === "basket" || root.saving || root.mode === "serverAccess" || settingsProcess.running || root.discard || review.opened
                            onTextChanged: root.changed()
                            Keys.priority: Keys.BeforeItem
                            Keys.onPressed: event => root.handleKey(event)
                        }
                    }
                    Pill {
                        visible: root.mode === "manager"
                        primary: root.unused
                        caption: strings.t("unused")
                        shortcut: "Ctrl+U"
                        onClicked: root.toggleUnused()
                    }
                    Pill {
                        visible: root.home && root.basket.length > 0
                        caption: strings.t("basketTitle").arg(Commons.I18n.formatNumber(root.basket.length))
                        onClicked: root.run("basket")
                    }
                    Pill {
                        visible: root.home && root.pins.length > 0
                        caption: strings.t("previewKey")
                        shortcut: "Ctrl+P"
                        onClicked: root.run("preview")
                    }
                    Pill {
                        visible: root.home
                        caption: strings.t("actions")
                        shortcut: "Ctrl+K"
                        onClicked: root.run("actions")
                    }
                }
                Rectangle { Layout.fillWidth: true; height: 1; color: root.colors.border; opacity: 0.35 }
                LabelText {
                    Layout.fillWidth: true
                    visible: root.loadingSuggestions || root.offered.length > 0
                    text: strings.t(root.loadingSuggestions ? "thinking" : root.first?.op === "begin_item" ? "proposedTags" : root.draftReview ? "fromDraft" : "fromContent")
                    font.pixelSize: Style.font.caption
                }
                Flow {
                    Layout.fillWidth: true
                    Layout.preferredHeight: implicitHeight
                    spacing: Style.spacing.sm
                    visible: root.offered.length > 0
                    Repeater {
                        model: root.offered
                        delegate: Pill {
                            required property string modelData
                            required property int index
                            readonly property bool assigned: root.tags.includes(modelData)
                            primary: assigned || root.staged.includes(modelData)
                            width: Math.min(implicitWidth, parent.width)
                            border.color: root.suggestionFocus === index ? root.colors.selectedText : root.colors.border
                            border.width: root.suggestionFocus === index ? 2 : 1
                            caption: strings.t(primary ? "suggestedChecked" : "suggested")
                                .arg(Commons.I18n.formatNumber(index + 1)).arg(modelData)
                            enabled: !assigned && !root.saving
                            Accessible.role: Accessible.CheckBox
                            Accessible.name: caption
                            Accessible.checkable: true
                            Accessible.checked: primary
                            Accessible.pressed: primary
                            onClicked: root.toggleSuggestion(index)
                        }
                    }
                }
                ListView {
                    id: chips
                    Layout.fillWidth: true
                    Layout.preferredHeight: Style.space(34)
                    visible: count > 0
                    orientation: ListView.Horizontal
                    spacing: root.gap
                    clip: true
                    model: root.editing ? root.tags : root.home ? root.pins.concat(root.suggestions)
                        : root.mode === "notes" || root.mode === "notesNew" ? root.notesPins.concat(root.mode === "notes" ? root.notesSuggestions : []) : []
                    onCountChanged: Qt.callLater(function() {
                        if (root.editing) chips.positionViewAtEnd()
                        else if (root.pins.length < chips.count) chips.positionViewAtIndex(root.pins.length,ListView.Contain)
                    })
                    delegate: Pill {
                        required property string modelData
                        required property int index
                        width: Math.min(implicitWidth, chips.width)
                        primary: root.editing || index < (root.notesMode ? root.notesPins.length : root.pins.length)
                        readonly property int usage: root.counts[index - root.pins.length] || 0
                        caption: primary ? strings.t("removeTag").arg(modelData)
                            : root.notesMode ? strings.t("tagChip").arg(modelData)
                            : strings.t("tagCount").arg(Commons.I18n.formatNumber(usage)).arg(modelData)
                        enabled: !root.discard && !root.saving
                        onClicked: root.editing ? root.removeTag(modelData) : root.notesMode ? root.pinNote(modelData) : root.pin(modelData)
                    }
                }
                RowLayout {
                    visible: root.home
                    Layout.fillWidth: true
                    LabelText {
                        Layout.fillWidth: true
                        font.pixelSize: Style.font.caption
                        opacity: 0.8
                        text: strings.t(root.more ? "more" : root.rows[0]?.recent ? "recentFirst" : "items")
                    }
                    LabelText {
                        Layout.maximumWidth: parent.width * 0.6
                        font.pixelSize: Style.font.caption
                        color: root.colors.selectedText
                        text: root.suggestions.length ? strings.t("pin").arg(root.suggestions[0]) : ""
                    }
                }
                LabelText {
                    Layout.fillWidth: true
                    visible: root.notesMode && (root.notesSummary !== "" || root.notesDelivery !== "")
                    font.pixelSize: Style.font.caption
                    opacity: 0.8
                    wrapMode: Text.WrapAnywhere
                    elide: Text.ElideNone
                    maximumLineCount: 3
                    text: root.notesSummary + (root.notesDelivery ? "\n" + strings.t("notesLast").arg(root.notesWatch).arg(root.notesDelivery) : "")
                }
                // This device, other devices, and what waits for review.
                // Problems are bold in the accent colour; fine lines are dim.
                Repeater {
                    id: statusLines
                    model: root.notesMode && root.notesStatus ? root.notesStatus.lines : []
                    LabelText {
                        required property var modelData
                        objectName: "notesStatus_" + modelData.kind
                        Layout.fillWidth: true
                        font.pixelSize: Style.font.caption
                        font.bold: modelData.level === "problem"
                        color: modelData.level === "ok" ? root.colors.text : root.colors.selectedText
                        opacity: modelData.level === "ok" ? 0.7 : 1
                        wrapMode: Text.Wrap
                        elide: Text.ElideNone
                        maximumLineCount: 2
                        text: modelData.text
                    }
                }
                RowLayout {
                    visible: (root.managing || root.paged) && root.totalTags > 50
                    Layout.fillWidth: true
                    Pill { caption: strings.t("previous"); shortcut: "PgUp"; enabled: root.offset > 0; onClicked: root.page(-50) }
                    LabelText {
                        Layout.fillWidth: true
                        text: strings.t("range").arg(Commons.I18n.formatNumber(root.offset + 1))
                            .arg(Commons.I18n.formatNumber(root.offset + root.rows.length)).arg(Commons.I18n.formatNumber(root.totalTags))
                    }
                    Pill { caption: strings.t("next"); shortcut: "PgDn"; enabled: root.offset + 50 < root.totalTags; onClicked: root.page(50) }
                }
                ListView {
                    id: choices
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    model: root.rows
                    enabled: !root.discard && !root.saving
                    keyNavigationEnabled: false
                    highlightMoveDuration: 0
                    delegate: CursorSurface {
                        id: row
                        required property int index
                        required property var modelData
                        readonly property bool selected: ListView.isCurrentItem
                        readonly property bool marked: root.preview && root.picked.includes(modelData.id)
                        Accessible.role: root.preview ? Accessible.CheckBox : Accessible.ListItem
                        Accessible.checkable: root.preview && !!modelData.selectable
                        Accessible.checked: marked
                        Accessible.name: root.preview ? strings.t("projectRow").arg(modelData.name).arg(strings.t("state_" + modelData.availability)) : (labelRow ? modelData : modelData.name || modelData.action || "")
                        Accessible.description: root.mode === "actions" ? root.actionKey(modelData.action) : ""
                        Accessible.onPressAction: { choices.currentIndex = row.index; root.run("enter") }
                        readonly property bool labelRow: typeof modelData === "string"
                        readonly property bool tagMatch: !!modelData.matchedTags?.length
                        readonly property bool nameMatch: !!modelData.nameRuns?.length
                        readonly property bool pathMatch: !!modelData.detailRuns?.length && modelData.kind === "file"
                        width: choices.width
                        height: Math.max(Style.space(38), info.implicitHeight + Style.space(12))
                        radius: Style.cornerRadius
                        hasCursor: selected
                        foreground: root.colors.text
                        accent: root.colors.selectedText
                        fill: root.colors.selectedBackground
                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: root.gap
                            anchors.rightMargin: root.gap
                            spacing: root.gap
                            LabelText {
                                Layout.preferredWidth: Style.space(20)
                                text: root.preview ? (row.marked ? "✓" : row.modelData.selectable ? "□" : "–") : row.modelData.active ? "✓" : root.managing || root.related ? "#" : row.labelRow ? (root.tags.includes(row.modelData) ? "✓" : "#")
                                    : row.modelData.tag ? "#" : row.modelData.action ? (root.rtl ? "‹" : "›") : root.mode==="folders" ? ""
                                    : row.modelData.kind === "draft" ? "" : row.modelData.kind === "url" ? "" : ""
                                color: root.colors.selectedText
                            }
                            ColumnLayout {
                                id: info
                                Layout.fillWidth: true
                                Layout.minimumWidth: 0
                                spacing: 1
                                LabelText {
                                    Layout.fillWidth: true
                                    color: row.selected ? root.colors.selectedText : root.colors.text
                                    wrapMode: root.managing || root.related || !!row.modelData.tag ? Text.WrapAnywhere : Text.NoWrap
                                    elide: root.managing || root.related || !!row.modelData.tag ? Text.ElideNone : Text.ElideRight
                                    textFormat: !row.modelData.unbound && row.nameMatch ? Text.StyledText : Text.PlainText
                                    text: !root.paged && row.modelData.unbound ? strings.t("remote_" + row.modelData.kind).arg(row.modelData.name) : row.nameMatch ? root.highlight(row.modelData.nameRuns)
                                        : row.modelData.action ? strings.t(row.modelData.action === "paste" ? "target" : row.modelData.action)
                                        : !row.labelRow ? row.modelData.name :
                                        root.createName && row.index === root.rows.length - 1 ? strings.t("create").arg(row.modelData) : row.modelData
                                }
                                LabelText {
                                    Layout.fillWidth: true
                                    visible: !row.labelRow && !row.modelData.unbound && !!row.modelData.detail
                                    font.pixelSize: Style.font.caption
                                    opacity: 0.7
                                    textFormat: row.pathMatch ? Text.StyledText : Text.PlainText
                                    elide: root.repairing || row.pathMatch ? Text.ElideNone : Text.ElideMiddle
                                    wrapMode: root.repairing || row.pathMatch ? Text.WrapAnywhere : Text.NoWrap
                                    text: row.pathMatch ? strings.t("folderMatch").arg(root.highlight(row.modelData.detailRuns))
                                        : row.modelData.kind === "url" ? strings.t("web") : row.modelData.detail || ""
                                }
                                LabelText {
                                    Layout.fillWidth: true
                                    visible: !!row.modelData.aliases?.length
                                    textFormat: Text.PlainText
                                    font.pixelSize: Style.font.caption
                                    wrapMode: Text.WrapAnywhere
                                    elide: Text.ElideNone
                                    text: strings.t("aliasMatch").arg(row.modelData.aliases?.join(", ") || "")
                                }
                                LabelText {
                                    Layout.fillWidth: true
                                    visible: !!row.modelData.tags?.length
                                    font.pixelSize: Style.font.caption
                                    color: row.tagMatch ? root.colors.selectedText : root.colors.text
                                    opacity: row.tagMatch ? 1 : 0.8
                                    textFormat: row.tagMatch ? Text.StyledText : Text.PlainText
                                    elide: Text.ElideNone
                                    wrapMode: Text.WrapAnywhere
                                    text: row.tagMatch ? strings.t("tagMatch").arg(row.modelData.matchedTags.map(
                                        runs => strings.t("tagChip").arg(root.highlight(runs))).join("  "))
                                        : row.modelData.tags?.map(tag => strings.t("tagChip").arg(tag)).join("  ") || ""
                                }
                            }
                            KeyCap {
                                shortcut: root.mode === "actions" ? root.actionKey(row.modelData.action) : ""
                                ink: row.selected ? root.colors.selectedText : root.colors.text
                            }
                            LabelText {
                                visible: root.paged || root.managing || !!row.modelData.recent
                                font.pixelSize: Style.font.caption
                                color: root.colors.selectedText
                                text: root.paged ? strings.t(root.failedItems.includes(row.modelData.id) ? "openFailed" : "state_" + row.modelData.availability) : root.managing ? strings.t("uses").arg(Commons.I18n.formatNumber(row.modelData.count || 0)) : strings.t("recent")
                            }
                        }
                        MouseArea {
                            id: mouse
                            anchors.fill: parent
                            hoverEnabled: true
                            onPositionChanged: if (!root.pending && root.mode !== "repair") choices.currentIndex = row.index
                            onClicked: {
                                choices.currentIndex = row.index
                                root.notesMoved = false
                                root.run("enter")
                            }
                        }
                    }
                    LabelText {
                        anchors.centerIn: parent
                        visible: choices.count === 0 && !root.inSettings
                        width: parent.width
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.Wrap
                        text: strings.t(root.mode === "basket" ? "emptyBasket" : root.related ? (semantic.busy ? "thinking" : root.lookedUp ? "empty" : "ideaHelp")
                            : root.renaming ? "renameHelp" : root.pending || !root.mode ? "loading" : root.mode==="target" ? "paste" : "empty")
                        opacity: 0.65
                    }
                }
                LabelText {
                    Layout.fillWidth: true
                    visible: root.message !== "" && !root.discard
                    text: root.message
                    maximumLineCount: 2
                    wrapMode: Text.Wrap
                }
                Rectangle { Layout.fillWidth: true; height: 1; color: root.colors.border; opacity: 0.35 }
                LabelText {
                    Layout.fillWidth: true
                    text: root.keyGuide
                    horizontalAlignment: Text.AlignLeft
                    wrapMode: Text.Wrap
                    elide: Text.ElideNone
                    font.pixelSize: Style.font.body
                    opacity: 0.9
                }
                Flow {
                    Layout.fillWidth: true
                    Layout.preferredHeight: implicitHeight
                    spacing: root.gap
                    Pill {
                        caption: strings.t(root.reviewing ? "cancel" : root.home ? "close" : root.escapeClears ? "clearSearch" : "back")
                        shortcut: root.home && (root.escapeClears || root.escapeUnpins) ? "" : "Esc"
                        enabled: !root.saving
                        onClicked: root.home ? root.close() : root.back()
                    }
                    Pill {
                        visible: root.mode === "basket" && root.basket.length > 0
                        caption: strings.t("clearBasket")
                        onClicked: root.run("clear")
                    }
                    Pill {
                        visible: root.home && !root.rows[choices.currentIndex]?.action && !root.rows[choices.currentIndex]?.unbound
                        caption: strings.t("edit")
                        shortcut: "Ctrl+Enter"
                        enabled: root.ready && choices.currentIndex >= 0
                        onClicked: root.run("edit")
                    }
                    Pill {
                        visible: root.mode === "manager"
                        enabled: root.ready && choices.currentIndex >= 0
                        caption: strings.t("renameButton")
                        shortcut: "Ctrl+R"
                        onClicked: root.run("rename")
                    }
                    Pill {
                        visible: root.mode === "manager"
                        enabled: root.ready && choices.currentIndex >= 0
                        caption: strings.t("mergeButton")
                        shortcut: "Ctrl+M"
                        onClicked: root.run("merge")
                    }
                    Pill {
                        visible: root.mode === "notes"
                        enabled: root.ready
                        caption: strings.t("notesNew")
                        shortcut: "Ctrl+N"
                        onClicked: root.run("notesNew")
                    }
                    Pill {
                        visible: root.mode === "notes"
                        enabled: root.ready
                        caption: strings.t("notesReview") + (root.notesStatus?.review ? " (" + root.notesStatus.review + ")" : "")
                        shortcut: "Ctrl+R"
                        onClicked: root.run("notesReview")
                    }
                    Pill {
                        visible: root.mode === "notes"
                        enabled: root.ready
                        caption: strings.t("notesFolder")
                        shortcut: "Ctrl+O"
                        onClicked: root.run("notesFolder")
                    }
                    Pill {
                        primary: true
                        enabled: root.ready && (root.preview ? !root.pending && root.picked.length > 0 : root.related ? !semantic.busy && !!input.text.trim() : root.renaming || root.editing || choices.currentIndex >= 0)
                        shortcut: root.primaryKey
                        caption: root.repairing ? strings.t(root.rows[choices.currentIndex]?.action || "review")
                            : root.missing && root.rows[choices.currentIndex]?.kind === "file" && !root.rows[choices.currentIndex]?.unbound ? strings.t("locate")
                            : root.notesMode ? strings.t(root.mode === "notesNew" ? "save" : root.mode === "notesFolder" ? "selectButton" : "open")
                            : root.home && root.rows[choices.currentIndex]?.unbound ? strings.t("link") : root.mode === "basket" ? strings.t("tagBasket") : root.preview ? strings.t("openPicked").arg(Commons.I18n.formatNumber(root.picked.length)) : strings.t(root.related ? (root.rows.length ? "applyFilter" : "findRelated") : root.renaming || root.mode === "merge" ? "review" : root.mode === "manager" ? "view" : root.home ? (root.rows[choices.currentIndex]?.action ? "tag" : "open")
                            : root.editing ? (root.saving ? "saving" : "save") : root.mode==="files" || root.mode==="folders" ? "copy" : "selectButton")
                        onClicked: root.run(root.editing || root.preview ? "edit" : "enter")
                    }
                }
            }
            ConfirmDialog {
                id: review
                anchors.fill: parent
                opened: !!root.destination
                message: strings.t(root.renaming ? "renameConfirm" : "mergeConfirm")
                    .arg(Commons.I18n.formatNumber(root.sourceTag?.count || 0))
                    .replace(/%[23]/g, token => token === "%2" ? root.sourceTag?.name || "" : root.destination) + "\n\n" + strings.t("dialogKeys")
                confirmText: strings.t(root.renaming ? "renameButton" : "mergeButton")
                cancelText: strings.t("cancel")
                onCanceled: root.destination = ""
                onConfirmed: {
                    root.send({op:"change_tag",old:root.sourceTag.name,new:root.destination,
                        merge:root.mode === "merge",version:root.sourceTag.version})
                    root.destination = ""
                }
            }
            ConfirmDialog {
                id: confirmation
                anchors.fill: parent
                opened: root.discard
                message: strings.t("confirm") + "\n\n" + strings.t("dialogKeys")
                confirmText: strings.t("discard")
                cancelText: strings.t("keep")
                onCanceled: root.discard = false
                onConfirmed: { root.discard = false; root.leave() }
            }
        }
    }

    function handleKey(event) {
        const ctrl = event.modifiers & Qt.ControlModifier
        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
        if ((preview || mode === "projects") && input.inputMethodComposing) return
        if (preview && enter && (event.isAutoRepeat || pending || (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.ControlModifier))) {
            event.accepted = true
            return
        }
        if (reviewing) {
            if (input.inputMethodComposing) return
            const slot = event.key - Qt.Key_1
            if (slot >= 0 && slot < 5 && (event.modifiers & Qt.AltModifier)) {
                if (!event.isAutoRepeat && event.modifiers === Qt.AltModifier) toggleSuggestion(slot)
                event.accepted = true
                return
            }
            if (event.isAutoRepeat && (enter || [Qt.Key_Space, Qt.Key_F6, Qt.Key_Tab, Qt.Key_Escape].includes(event.key))) {
                if (event.key !== Qt.Key_Space || suggestionFocus >= 0) event.accepted = true
                return
            }
            if (event.modifiers === Qt.NoModifier) {
                if (event.key === Qt.Key_F6 && offered.length)
                    suggestionFocus = suggestionFocus < 0 ? 0 : -1
                else if (suggestionFocus >= 0 && event.key === Qt.Key_Space)
                    toggleSuggestion(suggestionFocus)
                else if (suggestionFocus >= 0 && [Qt.Key_Left,Qt.Key_Right].includes(event.key))
                    suggestionFocus = (suggestionFocus + (event.key === Qt.Key_Right !== rtl ? 1 : -1) + offered.length) % offered.length
                else if (enter || event.key === Qt.Key_Tab) {
                    suggestionFocus = -1
                    run(enter && !input.text.length ? "edit" : "enter")
                } else {
                    suggestionFocus = -1
                    event.accepted = false
                }
                if (event.key === Qt.Key_F6 || enter || event.key === Qt.Key_Tab ||
                    (suggestionFocus >= 0 && [Qt.Key_Space,Qt.Key_Left,Qt.Key_Right].includes(event.key))) {
                    event.accepted = true
                    return
                }
            } else if (enter || event.key === Qt.Key_Escape || event.key === Qt.Key_Tab) {
                if (enter && event.modifiers === Qt.ControlModifier) run("edit")
                event.accepted = true
                return
            }
        }
        if (review.opened) {
            if (!event.isAutoRepeat) review.handleKey(event)
            event.accepted = true
            return
        }
        if ((repairing || inSettings || mode === "link") && enter && (event.isAutoRepeat || input.inputMethodComposing || event.modifiers !== Qt.NoModifier)) {
            event.accepted = true
            return
        }
        if (mode === "repair" && event.key === Qt.Key_Tab) {
            if (!event.isAutoRepeat && rows.length === 2) choices.currentIndex = choices.currentIndex === 0 ? 1 : 0
            event.accepted = true
            return
        }
        if (discard) { event.accepted = confirmation.handleKey(event); return }
        if (event.key === Qt.Key_Escape) back()
        else if (saving) return
        else if (event.key === Qt.Key_B && event.modifiers === Qt.ControlModifier && (home || preview || mode === "drafts" || mode === "edit")) {
            if (!event.isAutoRepeat && !input.inputMethodComposing) run("collect")
        }
        else if (mode === "basket" && event.key === Qt.Key_Delete && event.modifiers === Qt.NoModifier) {
            if (!event.isAutoRepeat) run("remove")
        }
        else if (ctrl && event.key === Qt.Key_N && notesListing && !event.isAutoRepeat) run("notesNew")
        else if (ctrl && event.key === Qt.Key_R && mode === "notes" && !event.isAutoRepeat) run("notesReview")
        else if (ctrl && event.key === Qt.Key_O && notesListing && !event.isAutoRepeat) run("notesFolder")
        else if (event.key === Qt.Key_Tab && mode === "notes") run("pin")
        else if (event.key === Qt.Key_Backspace && !input.text && notesPins.length && mode === "notes") pinNote(notesPins[notesPins.length-1])
        else if (ctrl && event.key === Qt.Key_R && mode === "manager") run("rename")
        else if (ctrl && event.key === Qt.Key_M && mode === "manager") run("merge")
        else if (ctrl && event.key === Qt.Key_U && mode === "manager") toggleUnused()
        else if ((managing || paged) && event.key === Qt.Key_PageUp) page(-50)
        else if ((managing || paged) && event.key === Qt.Key_PageDown) page(50)
        else if (paged && event.key === Qt.Key_F5 && !pending) {
            picked = failedItems = []
            notify("")
            reloadProject = true
            refresh()
        }
        else if (event.modifiers === Qt.ControlModifier && event.key === Qt.Key_P && home && !event.isAutoRepeat) run("preview")
        else if (ctrl && event.key === Qt.Key_J && home) run("related")
        else if (ctrl && event.key === Qt.Key_K && home) run("actions")
        else if (event.key === Qt.Key_Tab && home) run("pin")
        else if (event.key === Qt.Key_Up) { notesMoved = false; choices.decrementCurrentIndex() }
        else if (event.key === Qt.Key_Down) { notesMoved = false; choices.incrementCurrentIndex() }
        else if (event.key === Qt.Key_PageUp) choices.currentIndex = Math.max(0,choices.currentIndex-5)
        else if (event.key === Qt.Key_PageDown) choices.currentIndex = Math.min(choices.count-1,choices.currentIndex+5)
        else if (enter) run(ctrl ? "edit" : "enter")
        else if (event.key === Qt.Key_S && ctrl && editing) run("edit")
        else if (event.key === Qt.Key_Backspace && !input.text && tags.length && editing) removeTag(tags[tags.length-1])
        else if (event.key === Qt.Key_Backspace && !input.text && pins.length && home) pin(pins[pins.length-1])
        else return
        event.accepted = true
    }
}
