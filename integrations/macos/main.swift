import AppKit
import Carbon.HIToolbox

@MainActor
final class Picker: NSObject, NSApplicationDelegate, NSSearchFieldDelegate,
                    NSTableViewDataSource, NSTableViewDelegate, NSWindowDelegate {
    private let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 640, height: 460),
                                styleMask: [.titled, .closable, .fullSizeContentView],
                                backing: .buffered, defer: false)
    private let field = NSSearchField()
    private let table = NSTableView()
    private let heading = NSTextField(labelWithString: "Heddly")
    private let context = NSTextField(labelWithString: "")
    private let help = NSTextField(labelWithString: "")
    private lazy var status = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    private var hotKey: EventHotKeyRef?
    private var worker: Worker?
    private var sync: Process?
    private var rows: [Message] = []
    private var tags: [String] = []
    private var pins: [String] = []
    private var suggestions: [String] = []
    private var editing = false
    private var busy = false
    private var revision = 0
    private var searchTask: DispatchWorkItem?

    var launch: Message?
    private var testing = false
    private let reviewBar = NSStackView()
    private var offered: [String] = []
    private var staged: [String] = []

    // The notes folder (OKF). Every reply names its folder; a different one
    // drops filters and selection, so collections never mix. Rows are kept by
    // path, and an update that removes the highlighted note makes the next
    // Return only warn.
    private var notesMode = false
    private var notesReviewing = false
    /// Folder status from Heddly: level, lines and how many items to review.
    private var notesStatus: Message?
    private var notesFolder: String?
    private var notesPins: [String] = []
    private var notesTags: [String] = []
    private var notesWatch: String?
    private var notesDelivery = ""
    private var notesMoved = false
    private var notesPoll: Timer?

    func applicationDidFinishLaunching(_ notification: Notification) {
        configurePanel()
        if let launch {
            show()
            if launch["notes"] as? Bool == true { enterNotes() }
            else if !launch.isEmpty { action(launch) }
            return
        }
        NSApp.servicesProvider = self
        let menu = NSMenu()
        let mark = NSImage(named: "HeddlyTemplate") ?? NSImage(systemSymbolName: "tag", accessibilityDescription: "Heddly")
        mark?.size = NSSize(width: 18, height: 18)
        mark?.isTemplate = true
        mark?.accessibilityDescription = "Heddly"
        status.button?.image = mark
        func add(_ title: String, _ action: Selector) {
            let item = menu.addItem(withTitle: title, action: action, keyEquivalent: "")
            item.target = self
        }
        add("Search Heddly", #selector(show))
        add("Tag a File…", #selector(chooseFile))
        add("Notes Folder…", #selector(showNotes))
        menu.addItem(.separator())
        add("Quit Heddly", #selector(quit))
        status.menu = menu
        do {
            try Worker.initialize()
            if Worker.environment["HEDDLY_DB"] == nil {
                let runner = Worker.process(["sync", "run"])
                try runner.run()
                sync = runner
            }
        } catch {
            NSAlert(error: error).runModal()
        }
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard),
                                 eventKind: UInt32(kEventHotKeyPressed))
        let handler = InstallEventHandler(GetApplicationEventTarget(), { _, _, _ in
            DispatchQueue.main.async { (NSApp.delegate as? Picker)?.show() }
            return noErr
        }, 1, &spec, nil, nil)
        let id = EventHotKeyID(signature: 0x48444459, id: 1)
        if handler == noErr && RegisterEventHotKey(UInt32(kVK_ANSI_Y), UInt32(optionKey), id,
                                                  GetApplicationEventTarget(), 0, &hotKey) == noErr {
            menu.items[0].title = "Search Heddly    ⌥Y"
        }
        show()
    }

    private func configurePanel() {
        panel.delegate = self
        panel.isReleasedWhenClosed = false
        panel.titleVisibility = .hidden
        panel.titlebarAppearsTransparent = true
        panel.isFloatingPanel = true
        panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        panel.isMovableByWindowBackground = true
        panel.center()
        guard let view = panel.contentView else { return }
        field.delegate = self
        field.font = .systemFont(ofSize: 19)
        field.focusRingType = .none
        heading.font = .boldSystemFont(ofSize: 15)
        heading.lineBreakMode = .byTruncatingMiddle
        context.textColor = .secondaryLabelColor
        help.font = .systemFont(ofSize: 12)
        help.textColor = .secondaryLabelColor
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("results"))
        column.resizingMask = [.autoresizingMask]
        table.addTableColumn(column)
        table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        table.headerView = nil
        table.rowHeight = 46
        table.backgroundColor = .clear
        table.style = .inset
        table.delegate = self
        table.dataSource = self
        table.target = self
        table.doubleAction = #selector(activateRow)
        scroll.documentView = table
        reviewBar.isHidden = true
        reviewBar.spacing = 4
        reviewBar.distribution = .fillEqually
        let stack = NSStackView(views: [heading, field, context, reviewBar, scroll, help])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        for control in stack.arrangedSubviews {
            control.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        }
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: view.topAnchor, constant: 32),
            stack.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 18),
            stack.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -18),
            stack.bottomAnchor.constraint(equalTo: view.bottomAnchor, constant: -14)
        ])
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, self.panel.isKeyWindow, self.panel.attachedSheet == nil,
                  (self.field.currentEditor() as? NSTextView)?.hasMarkedText() != true else { return event }
            return self.handle(event) ? nil : event
        }
    }

    @objc private func show() {
        if !testing {
            NSApp.activate(ignoringOtherApps: true)
            panel.makeKeyAndOrderFront(nil)
        }
        panel.makeFirstResponder(field)
        guard worker == nil else {
            // Resuming: show what arrived while the panel was hidden.
            if notesMode && !busy { notesRefresh() }
            return
        }
        do {
            let session = try Worker()
            worker = session
            session.listen { [weak self, weak session] event in
                guard let self, let session, self.worker === session, self.editing else { return }
                self.review(event)
            }
            editing = false
            leaveNotes()
            pins = []
            heading.stringValue = "Heddly"
            field.stringValue = ""
            field.placeholderString = "Search or paste a file path or web address"
            refresh()
        } catch { help.stringValue = error.localizedDescription }
    }

    // Finder passes file URLs on a service-specific pasteboard.
    @objc func tagFile(_ board: NSPasteboard, userData: String?,
                       error: AutoreleasingUnsafeMutablePointer<NSString?>) {
        guard !busy, !editing, field.stringValue.isEmpty, pins.isEmpty, panel.attachedSheet == nil else {
            error.pointee = "Finish the current Heddly session first."
            return
        }
        guard board.pasteboardItems?.count == 1,
              let urls = board.readObjects(forClasses: [NSURL.self],
                options: [.urlReadingFileURLsOnly: true]) as? [URL],
              urls.count == 1, let url = urls.first, url.isFileURL,
              (try? url.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true else {
            error.pointee = "Select one local file."
            return
        }
        show()
        action(["op":"begin", "kind":"file", "target":url.path])
    }

    private func review(_ reply: Message) {
        for view in reviewBar.arrangedSubviews { view.removeFromSuperview() }
        offered = reply["names"] as? [String] ?? []
        if reply["pending"] as? Bool == true || reply["unavailable"] as? Bool == true {
            let text = reply["pending"] as? Bool == true ? "Finding suggestions…" : "Suggestions unavailable. Add tags manually."
            reviewBar.addArrangedSubview(NSTextField(labelWithString: text))
        }
        for (index, name) in offered.enumerated() {
            let button = NSButton(checkboxWithTitle: "⌥\(index + 1) " + name,
                                  target: self, action: #selector(toggleButton(_:)))
            button.tag = index
            button.toolTip = name
            button.cell?.lineBreakMode = .byTruncatingMiddle
            reviewBar.addArrangedSubview(button)
        }
        reviewBar.isHidden = reviewBar.arrangedSubviews.isEmpty
        updateChecks()
    }

    private func updateChecks() {
        for case let button as NSButton in reviewBar.arrangedSubviews {
            let name = offered[button.tag]
            button.state = tags.contains(name) || staged.contains(name) ? .on : .off
            button.isEnabled = !busy && !tags.contains(name)
        }
    }

    @objc private func toggleButton(_ sender: NSButton) { toggle(sender.tag) }

    private func toggle(_ index: Int) {
        guard !busy, offered.indices.contains(index) else { return }
        let name = offered[index]
        guard !tags.contains(name) else { return }
        if let i = staged.firstIndex(of: name) { staged.remove(at: i) }
        else { staged.append(name) }
        updateChecks()
        if let i = rows.firstIndex(where: { $0["tag"] as? String == name }) {
            rows[i]["detail"] = staged.contains(name) ? "✓ Assigned" : "Add tag"
            table.reloadData(forRowIndexes: IndexSet(integer: i), columnIndexes: IndexSet(integer: 0))
        }
    }

    @objc private func chooseFile() {
        show()
        guard !busy, !editing else { return }
        let picker = NSOpenPanel()
        picker.canChooseDirectories = false
        picker.beginSheetModal(for: panel) { [weak self] result in
            if result == .OK, let url = picker.url {
                self?.action(["op":"begin","kind":"file","target":url.path])
            }
        }
    }

    @objc private func quit() { NSApp.terminate(nil) }

    func applicationWillTerminate(_ notification: Notification) {
        worker?.close()
        if let sync, sync.isRunning { sync.terminate() }
        if let hotKey { UnregisterEventHotKey(hotKey) }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool { !busy }

    func windowWillClose(_ notification: Notification) {
        searchTask?.cancel()
        worker?.close()
        worker = nil
        rows = []
        table.reloadData()
        tags = []
        pins = []
        field.stringValue = ""
        editing = false
        staged = []
        review([:])
        busy = false
        leaveNotes()
        if launch != nil && !testing { NSApp.terminate(nil) }
        field.isEnabled = true
    }

    private func handle(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.command,.shift,.option,.control])
        if editing, flags == .option,
           let index = [kVK_ANSI_1,kVK_ANSI_2,kVK_ANSI_3,kVK_ANSI_4,kVK_ANSI_5].firstIndex(of: Int(event.keyCode)),
           offered.indices.contains(index) {
            if !event.isARepeat { toggle(index) }
            return true
        }
        if flags == .command {
            switch event.charactersIgnoringModifiers {
            case "a": return NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: self)
            case "v": return NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: self)
            case "c": return NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: self)
            case "x": return NSApp.sendAction(#selector(NSText.cut(_:)), to: nil, from: self)
            default: break
            }
        }
        if notesMode { return handleNotes(event, flags) }
        guard flags.isEmpty || (flags == .command && event.keyCode == 36) else { return false }
        if busy { return true }
        let index = table.selectedRow
        switch Int(event.keyCode) {
        case kVK_Escape: panel.close()
        case kVK_UpArrow, kVK_DownArrow:
            guard !rows.isEmpty else { return true }
            select(min(rows.count-1, max(0, index + (event.keyCode == kVK_UpArrow ? -1 : 1))))
        case kVK_Tab:
            if !editing, let pin = suggestions.first {
                pins.append(pin)
                field.stringValue = ""
                refresh()
            } else if editing { activateRow() }
        case kVK_Delete where !editing && field.stringValue.isEmpty && !pins.isEmpty:
            pins.removeLast()
            refresh()
        case kVK_Return, kVK_ANSI_KeypadEnter:
            guard !event.isARepeat else { return true }
            if flags == .command {
                if editing {
                    guard field.stringValue.isEmpty else {
                        help.stringValue = "Press Return to select a tag or clear the search before saving."
                        return true
                    }
                    action(["op":"save","tags":tags + staged])
                } else if rows.indices.contains(index), let id = rows[index]["id"] {
                    action(["op":"choose","id":id,"edit":true])
                }
            } else { activateRow() }
        default: return false
        }
        return true
    }

    @objc private func activateRow() {
        guard !busy else { return }
        if notesMode {
            notesMoved = false
            openNote()
            return
        }
        let text = field.stringValue
        if !editing && ["/","https://","http://","file://"].contains(where: text.hasPrefix) {
            action(["op":"target","text":text])
            return
        }
        guard rows.indices.contains(table.selectedRow) else { return }
        let row = rows[table.selectedRow]
        if editing, let tag = row["tag"] as? String {
            if let i = staged.firstIndex(of: tag) { staged.remove(at: i) }
            else if let index = tags.firstIndex(of: tag) { tags.remove(at: index) }
            else { tags.append(tag) }
            updateChecks()
            field.stringValue = ""
            panel.makeFirstResponder(field)
            refresh()
        } else if let id = row["id"] {
            action(["op":"choose","id":id,"edit":false])
        }
    }

    func controlTextDidChange(_ notification: Notification) { refresh() }

    private func refresh() {
        if notesMode { notesRefresh(); return }
        revision += 1
        let current = revision
        searchTask?.cancel()
        rows = []
        suggestions = []
        table.reloadData()
        context.stringValue = editing ? tags.joined(separator: "   ·   ") : pins.joined(separator: "   ·   ")
        let task = DispatchWorkItem { [weak self] in
            guard let self, let worker = self.worker, current == self.revision else { return }
            var request: Message = ["op": self.editing ? "query" : "search", "text": self.field.stringValue]
            if !self.editing { request["tags"] = self.pins }
            worker.send(request) { [weak self] result in
                guard let self, self.worker === worker, current == self.revision else { return }
                do {
                    let reply = try result.get()
                    if self.editing {
                        var names = reply["rows"] as? [String] ?? []
                        if let new = reply["create"] as? String { names.append(new) }
                        self.rows = names.map { ["name": $0, "tag": $0, "detail":
                            (self.tags.contains($0) || self.staged.contains($0)) ? "✓ Assigned" : ($0 == reply["create"] as? String ? "Create tag" : "Add tag")] }
                        self.help.stringValue = "↑↓ Choose     ↩ Toggle tag     ⌘↩ Save     Esc Discard"
                    } else {
                        self.rows = reply["rows"] as? [Message] ?? []
                        self.suggestions = reply["suggestions"] as? [String] ?? []
                        let pin = self.suggestions.first.map { "     ⇥ Pin " + $0 } ?? ""
                        self.help.stringValue = "↩ Open     ⌘↩ Edit     Esc Close" + pin
                        if self.rows.isEmpty { self.context.stringValue = "No matches. Paste a URL or choose Tag a File… from the menu." }
                    }
                    self.table.reloadData()
                    if !self.rows.isEmpty { self.select(0) }
                } catch { self.help.stringValue = error.localizedDescription }
            }
        }
        searchTask = task
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(25), execute: task)
    }

    private func action(_ request: Message) {
        guard let worker, !busy else { return }
        revision += 1
        busy = true
        updateChecks()
        field.isEnabled = false
        worker.send(request) { [weak self] result in
            guard let self, self.worker === worker else { return }
            self.busy = false
            self.updateChecks()
            self.field.isEnabled = true
            self.panel.makeFirstResponder(self.field)
            do {
                let reply = try result.get()
                if reply["done"] as? Bool == true || reply["back"] as? Bool == true {
                    self.panel.close()
                } else if let title = reply["title"] as? String, let tags = reply["tags"] as? [String] {
                    self.editing = true
                    self.heading.stringValue = title
                    let review = reply["review"] as? Message ?? [:]
                    self.tags = tags + (review["prefill"] as? [String] ?? [])
                    self.review(review)
                    self.field.stringValue = ""
                    self.field.placeholderString = "Find or create a tag"
                    self.refresh()
                } else {
                    self.help.stringValue = "Check the local file or use the Heddly CLI to link or repair it."
                }
            } catch { self.help.stringValue = error.localizedDescription }
        }
    }

    // MARK: Notes folder

    @objc private func showNotes() {
        show()
        guard !busy, !editing else { return }
        enterNotes()
    }

    private func enterNotes() {
        notesMode = true
        notesReviewing = false
        heading.stringValue = "Notes"
        field.stringValue = ""
        field.placeholderString = "Filter notes by title or path"
        notesPoll?.invalidate()
        // Follow inbound changes while the panel is open. Heddly rereads
        // changed files only, and every folder access is time-limited.
        notesPoll = Timer.scheduledTimer(withTimeInterval: 3, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.notesMode, !self.busy, self.panel.isVisible || self.testing else { return }
                self.notesRefresh()
            }
        }
        notesRefresh()
    }

    private func leaveNotes() {
        notesPoll?.invalidate()
        notesPoll = nil
        notesMode = false
        notesReviewing = false
        notesFolder = nil
        notesPins = []
        notesTags = []
        notesWatch = nil
        notesDelivery = ""
        notesMoved = false
    }

    private func notesRefresh() {
        guard let worker else { return }
        revision += 1
        let current = revision
        searchTask?.cancel()
        var request: Message
        if notesReviewing, let folder = notesFolder {
            request = ["op": "notes_review", "folder": folder]
        } else {
            request = ["op": "notes", "text": field.stringValue, "tags": notesPins,
                       "folder": notesFolder ?? NSNull()]
            if let watch = notesWatch { request["watch"] = watch }
        }
        worker.send(request) { [weak self] result in
            guard let self, self.worker === worker, current == self.revision, self.notesMode else { return }
            do { self.receiveNotes(request, try result.get()) }
            catch { self.help.stringValue = error.localizedDescription }
        }
    }

    private func receiveNotes(_ request: Message, _ reply: Message) {
        let folder = reply["folder"] as? String
        if notesFolder != nil && folder != notesFolder {
            notesPins = []
            notesWatch = nil
            notesDelivery = ""
            notesReviewing = false
            field.stringValue = ""
            rows = []
            context.stringValue = "Now showing " + (folder ?? "no folder")
        }
        notesFolder = folder
        if let delivery = reply["delivery"] as? Message, delivery["id"] as? String == notesWatch {
            notesDelivery = delivery["text"] as? String ?? ""
        }
        guard folder != nil else {
            heading.stringValue = "Notes"
            context.stringValue = "No notes folder chosen yet."
            help.stringValue = "⌘O Choose a notes folder     Esc Close"
            rows = []
            table.reloadData()
            return
        }
        if request["op"] as? String == "notes_review" {
            if let status = reply["status"] as? Message { notesStatus = status }
            keepRows(reply["review"] as? [Message] ?? [])
            heading.stringValue = "Review notes"
            help.stringValue = "↩ Open note     ⌘N New     Esc Back"
            return
        }
        notesTags = reply["tags"] as? [String] ?? []
        heading.stringValue = "Notes" + (notesPins.isEmpty ? "" : " · " + notesPins.map { "#" + $0 }.joined(separator: " "))
        notesStatus = reply["status"] as? Message
        context.attributedStringValue = notesContext(reply)
        let typed = field.stringValue.lowercased()
        let pin = notesTags.first { !notesPins.contains($0) && (typed.isEmpty || $0.lowercased().contains(typed)) }
        let waiting = notesStatus?["review"] as? Int ?? 0
        help.stringValue = "↩ Open     ⌘N New     ⌘R Review" + (waiting > 0 ? " (\(waiting))" : "") + "     ⌘O Folder     Esc Back" + (pin.map { "     ⇥ #" + $0 } ?? "")
        keepRows(reply["rows"] as? [Message] ?? [])
    }

    /// The counts, then this device, other devices and what waits for
    /// review, one line each. Problems are bold red, things to look at are
    /// orange, the rest is grey. Older Heddly sends only `summary`.
    private func notesContext(_ reply: Message) -> NSAttributedString {
        let out = NSMutableAttributedString()
        let font = context.font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        func add(_ text: String, _ level: String) {
            if text.isEmpty { return }
            if out.length > 0 { out.append(NSAttributedString(string: "\n")) }
            let color: NSColor = level == "problem" ? .systemRed : level == "attention" ? .systemOrange : .secondaryLabelColor
            let face = level == "problem" ? NSFont.boldSystemFont(ofSize: font.pointSize) : font
            out.append(NSAttributedString(string: text, attributes: [.foregroundColor: color, .font: face]))
        }
        let status = reply["status"] as? Message
        add((status == nil ? reply["summary"] : reply["counts"]) as? String ?? "", "ok")
        for line in status?["lines"] as? [Message] ?? [] {
            add(line["text"] as? String ?? "", line["level"] as? String ?? "ok")
        }
        if let watch = notesWatch, !notesDelivery.isEmpty { add("Last saved \(watch): \(notesDelivery)", "ok") }
        return out
    }

    private func keepRows(_ next: [Message]) {
        let keep = rows.indices.contains(table.selectedRow) ? rows[table.selectedRow]["id"] as? String : nil
        rows = next
        table.reloadData()
        let index = keep.flatMap { id in rows.firstIndex { $0["id"] as? String == id } }
        if keep != nil && index == nil { notesMoved = true }
        if !rows.isEmpty { select(index ?? 0) }
    }

    private func handleNotes(_ event: NSEvent, _ flags: NSEvent.ModifierFlags) -> Bool {
        if flags == .command {
            guard !busy, !event.isARepeat else { return true }
            switch Int(event.keyCode) {
            case kVK_ANSI_N: newNote()
            case kVK_ANSI_R where notesFolder != nil:
                notesReviewing = true
                field.stringValue = ""
                notesRefresh()
            case kVK_ANSI_O: chooseNotesFolder()
            default: return false
            }
            return true
        }
        guard flags.isEmpty else { return false }
        if busy { return true }
        switch Int(event.keyCode) {
        case kVK_Escape:
            if notesReviewing { notesReviewing = false; field.stringValue = ""; notesRefresh() }
            else if !field.stringValue.isEmpty { field.stringValue = ""; notesRefresh() }
            else if !notesPins.isEmpty { notesPins.removeLast(); notesRefresh() }
            else { panel.close() }
        case kVK_UpArrow, kVK_DownArrow:
            guard !rows.isEmpty else { return true }
            notesMoved = false
            select(min(rows.count - 1, max(0, table.selectedRow + (event.keyCode == kVK_UpArrow ? -1 : 1))))
        case kVK_Tab:
            let typed = field.stringValue.lowercased()
            if !notesReviewing, let tag = notesTags.first(where: {
                !notesPins.contains($0) && (typed.isEmpty || $0.lowercased().contains(typed)) }) {
                notesPins.append(tag)
                field.stringValue = ""
                notesRefresh()
            }
        case kVK_Delete where field.stringValue.isEmpty && !notesPins.isEmpty && !notesReviewing:
            notesPins.removeLast()
            notesRefresh()
        case kVK_Return, kVK_ANSI_KeypadEnter:
            guard !event.isARepeat else { return true }
            openNote()
        default: return false
        }
        return true
    }

    private func openNote() {
        guard let folder = notesFolder else { chooseNotesFolder(); return }
        guard rows.indices.contains(table.selectedRow), let id = rows[table.selectedRow]["id"] as? String else { return }
        if notesMoved {
            notesMoved = false
            help.stringValue = "The list changed. Check the highlighted note, then press Return again."
            return
        }
        notesAction(["op": "notes_open", "folder": folder, "id": id])
    }

    private func chooseNotesFolder() {
        guard !busy else { return }
        let chooser = NSOpenPanel()
        chooser.canChooseDirectories = true
        chooser.canChooseFiles = false
        chooser.allowsMultipleSelection = false
        chooser.prompt = "Use Folder"
        chooser.message = "Choose the folder of notes to browse. Heddly never changes existing notes."
        chooser.beginSheetModal(for: panel) { [weak self] result in
            MainActor.assumeIsolated {
                if result == .OK, let url = chooser.url { self?.useNotesFolder(url.path) }
            }
        }
    }

    func useNotesFolder(_ path: String) {
        notesAction(["op": "notes_folder", "path": path])
    }

    private func newNote() {
        guard let folder = notesFolder else { chooseNotesFolder(); return }
        let source = !notesReviewing && rows.indices.contains(table.selectedRow) ? rows[table.selectedRow]["id"] as? String : nil
        let alert = NSAlert()
        alert.messageText = "New note"
        alert.informativeText = notesPins.isEmpty ? "Saved as a new file. Existing notes are never changed."
            : "Tags: " + notesPins.joined(separator: ", ") + ". Saved as a new file; existing notes are never changed."
        let title = NSTextField(frame: NSRect(x: 0, y: 28, width: 320, height: 24))
        title.placeholderString = "Title"
        let propose = NSButton(checkboxWithTitle: source.map { "Draft proposal about " + $0 } ?? "Save as a draft proposal",
                               target: nil, action: nil)
        propose.frame = NSRect(x: 0, y: 0, width: 320, height: 22)
        let box = NSView(frame: NSRect(x: 0, y: 0, width: 320, height: 54))
        box.addSubview(title)
        box.addSubview(propose)
        alert.accessoryView = box
        alert.addButton(withTitle: "Save")
        alert.addButton(withTitle: "Cancel")
        alert.window.initialFirstResponder = title
        alert.beginSheetModal(for: panel) { [weak self] response in
            MainActor.assumeIsolated {
                guard let self, response == .alertFirstButtonReturn else { return }
                let name = title.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !name.isEmpty else { self.help.stringValue = "A new note needs a title."; return }
                let draft = propose.state == .on
                self.saveNote(folder: folder, title: name, source: draft ? source : nil, draft: draft)
            }
        }
    }

    func saveNote(folder: String, title: String, source: String?, draft: Bool) {
        var request: Message = ["op": "notes_add", "folder": folder, "title": title,
                                "tags": notesPins, "draft": draft]
        if let source { request["source"] = source }
        notesAction(request)
    }

    private func notesAction(_ request: Message) {
        guard let worker, !busy else { return }
        revision += 1
        busy = true
        field.isEnabled = false
        worker.send(request) { [weak self] result in
            guard let self, self.worker === worker else { return }
            self.busy = false
            self.field.isEnabled = true
            self.panel.makeFirstResponder(self.field)
            do {
                let reply = try result.get()
                if reply["done"] as? Bool == true { self.panel.close(); return }
                if reply["added"] as? Bool == true {
                    if reply["saved"] as? String == "local" {
                        self.notesWatch = reply["path"] as? String
                        self.notesDelivery = reply["delivery"] as? String ?? ""
                        self.help.stringValue = "Saved " + (self.notesWatch ?? "")
                    } else {
                        self.notesWatch = nil
                        self.help.stringValue = "Not confirmed: " + (reply["reason"] as? String ?? "") +
                            ". Save the same note again to finish it without a copy."
                    }
                    self.notesReviewing = false
                    self.notesRefresh()
                    return
                }
                if reply["notes"] as? Bool == true {
                    self.notesReviewing = false
                    self.field.stringValue = ""
                    self.receiveNotes(request, reply)
                }
            } catch {
                self.help.stringValue = error.localizedDescription
                // A changed folder: show the current one.
                self.notesRefresh()
            }
        }
    }

    private func select(_ index: Int) {
        table.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
        table.scrollRowToVisible(index)
    }
    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }
    func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row index: Int) -> NSView? {
        guard rows.indices.contains(index) else { return nil }
        let row = rows[index]
        let name = NSTextField(labelWithString: row["name"] as? String ?? "")
        name.font = .systemFont(ofSize: 14, weight: .medium)
        name.lineBreakMode = .byTruncatingMiddle
        let labels = (row["tags"] as? [String] ?? []).map { "#" + $0 }
        let subtitle = ([row["detail"] as? String ?? ""] + labels).filter { !$0.isEmpty }.joined(separator: "   ")
        let detail = NSTextField(labelWithString: subtitle)
        detail.font = .systemFont(ofSize: 12)
        detail.textColor = .secondaryLabelColor
        detail.lineBreakMode = .byTruncatingMiddle
        let stack = NSStackView(views: [name, detail])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 2
        stack.toolTip = name.stringValue + "\n" + subtitle
        return stack
    }
}

@main
struct Heddly {
    @MainActor
    static func main() throws {
        if CommandLine.arguments.contains("--smoke-test") {
            try smokeTest()
            return
        }
        let app = NSApplication.shared
        let delegate = Picker()
        if CommandLine.arguments.contains("--summon") {
            delegate.launch = try launchRequest(FileHandle.standardInput.readDataToEndOfFile())
        }
        #if PANEL_TEST
        let visible = Worker.environment["HEDDLY_WINDOW"] == "visible" && Worker.environment["HEDDLY_PROBE"] != nil
        if visible && NSUserName() != "heddly-test" { exit(2) }
        app.setActivationPolicy(visible ? .accessory : .prohibited)
        if visible { app.finishLaunching() }
        do { try delegate.testPanel() }
        catch {
            if let folder = Worker.environment["PANEL_TEST_DIR"] {
                try Data(error.localizedDescription.utf8).write(to: URL(fileURLWithPath: folder + "/failure"))
            }
            FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
            exit(1)
        }
        return
        #else
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
        #endif
    }
}

#if PANEL_TEST
extension Picker {
    func testPanel() throws {
        testing = true
        configurePanel()
        func waitFor(line: Int = #line, seconds: Double = 5, _ state: () -> Bool) throws {
            let end = Date().addingTimeInterval(seconds)
            while !state() {
                guard Date() < end else { throw PilotError("Panel timeout at line \(line): " + help.stringValue) }
                RunLoop.main.run(until: Date().addingTimeInterval(0.01))
            }
        }
        func key(_ code: Int, _ flags: NSEvent.ModifierFlags = [], repeated: Bool = false) {
            let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags,
                timestamp: 0, windowNumber: panel.windowNumber, context: nil,
                characters: "", charactersIgnoringModifiers: "", isARepeat: repeated, keyCode: UInt16(code))!
            precondition(handle(event))
        }
        guard let folder = Worker.environment["PANEL_TEST_DIR"],
              Worker.environment["HEDDLY_DB"] == folder + "/test.db" else { throw PilotError("Missing test library") }
        if let token = Worker.environment["HEDDLY_PROBE"] {
            let visible = Worker.environment["HEDDLY_WINDOW"] == "visible"
            if visible { testing = false }
            show()
            guard let session = worker else { throw PilotError("Missing worker") }
            func matches() -> Bool {
                rows.count == 1 && rows.first?["name"] as? String == token + ".txt"
            }
            func focused() -> Bool {
                !visible || (NSApp.isActive && panel.isKeyWindow && field.currentEditor() != nil &&
                    panel.firstResponder === field.currentEditor())
            }
            try waitFor { matches() && focused() }
            try Data(token.utf8).write(to: URL(fileURLWithPath: folder + "/ready"), options: .atomic)
            try waitFor { FileManager.default.fileExists(atPath: folder + "/go") || !focused() }
            guard focused() else { throw PilotError("Lost picker focus") }
            field.stringValue = token
            refresh()
            try waitFor { matches() || !focused() }
            guard focused() else { throw PilotError("Lost picker focus") }
            let decision = try String(contentsOfFile: folder + "/go", encoding: .utf8)
            guard CommandLine.arguments.count == 3, CommandLine.arguments[1] == "--file",
                  ["cancel", "save"].contains(decision) else { throw PilotError("Invalid probe") }
            let board = NSPasteboard.withUniqueName()
            defer { board.releaseGlobally() }
            let url = URL(fileURLWithPath: CommandLine.arguments[2])
            guard url.deletingLastPathComponent().path == folder,
                  board.writeObjects([url as NSURL]) else { throw PilotError("Invalid file") }
            field.stringValue = ""
            var error: NSString?
            tagFile(board, userData: nil, error: &error)
            if let error { throw PilotError(error as String) }
            try waitFor { editing && !rows.isEmpty }
            guard focused(), tags.isEmpty, rows.first?["tag"] as? String == "desktop"
                else { throw PilotError("Unexpected file editor") }
            key(kVK_Return)
            field.stringValue = "part"
            refresh()
            show()
            guard focused(), worker === session, field.stringValue == "part", tags == ["desktop"]
                else { throw PilotError("Lost pending edit") }
            field.stringValue = "partial"
            refresh()
            try waitFor { !rows.isEmpty }
            guard focused(), tags == ["desktop"] else { throw PilotError("Lost focus after resume") }
            if decision == "save" {
                field.stringValue = ""
                key(kVK_Return, .command)
            } else { key(kVK_Escape) }
            try waitFor { worker == nil && !session.isRunning }
        } else if let launch {
            show()
            action(launch)
            if launch["target"] as? String == "demo:offline" {
                try waitFor { editing && (reviewBar.arrangedSubviews.first as? NSTextField)?.stringValue.hasPrefix("Suggestions unavailable") == true }
                try waitFor { !rows.isEmpty }
                key(kVK_Return)
                precondition(tags.count == 1)
                key(kVK_Escape)
            } else {
                try waitFor { editing && offered.count == 2 }
                field.stringValue = "partial"
                key(kVK_ANSI_1, .option)
                key(kVK_ANSI_1, .option, repeated: true)
                precondition(staged == ["first"])
                key(kVK_ANSI_2, .option)
                key(kVK_ANSI_1, .option)
                let original = worker
                show() // Option+Y while a review is open must preserve pending work.
                key(kVK_Return, .command)
                precondition(!busy && worker === original && editing)
                precondition(field.stringValue == "partial" && staged == ["second"])
                field.stringValue = ""
                key(kVK_Return, .command)
            }
        } else if CommandLine.arguments.contains("--test-notes") {
            // Synthetic Pilot 01 notes: choose, filter, follow changes, review,
            // propose, go offline and switch. Never opens a note on the test desktop.
            let notes = folder + "/Personal", starter = folder + "/Starter"
            let fm = FileManager.default
            try fm.createDirectory(atPath: notes + "/Proposals", withIntermediateDirectories: true)
            try fm.createDirectory(atPath: starter, withIntermediateDirectories: true)
            func put(_ path: String, _ text: String) throws { try Data(text.utf8).write(to: URL(fileURLWithPath: path)) }
            try put(notes + "/index.md", "---\nokf_version: \"0.3\"\n---\n")
            try put(starter + "/index.md", "---\nokf_version: \"0.3\"\n---\n")
            try put(notes + "/orchard.md", "---\ntype: Project\ntitle: Orchard\ntags: [sync]\n---\nSync requires explicit Send after reconnect.\n")
            try put(notes + "/old.md", "---\ntype: Project\ntitle: Orchard (old)\nstatus: deprecated\nsuperseded_by: orchard.md\ntags: [sync]\n---\nSync was automatic.\n")
            try put(notes + "/trial.md", "---\ntype: Note\ntitle: Trial\nstatus: draft\nstale_after: 2026-12-18T00:00:00Z\n---\nTrying.\n")
            let kit = "---\nstandard: PortableAI\ndocument_type: persona\nspec_version: \"0.3\"\ndocument_name: Kit\ntype: Persona\ntitle: Kit\ntags: [persona]\n---\n## Private\n\nReminder: take the umbrella on Thursday.\n"
            try put(notes + "/kit.md", kit)
            func ids() -> [String] { rows.compactMap { $0["id"] as? String } }
            func shown() -> String { ([context.stringValue, help.stringValue] + rows.map { "\($0)" }).joined(separator: "\n") }
            show()
            enterNotes()
            try waitFor { notesFolder == nil && context.stringValue.contains("No notes folder") }
            useNotesFolder(notes)
            try waitFor { ids() == ["kit.md", "orchard.md", "trial.md", "old.md"] }
            guard !shown().contains("umbrella"), context.stringValue.contains("This device: folder read"),
                  context.stringValue.contains("Other devices: none seen, Syncthing isn't set up here"),
                  (rows[3]["detail"] as? String)?.contains("replaced by orchard.md") == true
            else { throw PilotError("Wrong notes list: " + shown()) }
            field.stringValue = "syn"
            refresh()
            key(kVK_Tab)
            try waitFor { notesPins == ["sync"] && ids() == ["orchard.md", "old.md"] }
            key(kVK_DownArrow)
            guard ids()[table.selectedRow] == "old.md" else { throw PilotError("Selection") }
            try put(notes + "/arrived.md", "---\ntype: Note\ntitle: Arrived\ntags: [sync]\n---\nNew.\n")
            try put(notes + "/orchard.sync-conflict-20261219-101010-ABCDEFG.md", "---\ntype: Project\ntitle: Orchard\ntags: [sync]\n---\nOther.\n")
            // The poll picks inbound notes up; the highlight stays on old.md.
            try waitFor(seconds: 10) { ids().contains("arrived.md") && ids()[table.selectedRow] == "old.md" }
            // A copy whose original is gone and names differing only in case
            // are counted on the review line; nothing is changed.
            try put(notes + "/gone.sync-conflict-20261219-101010-ABCDEFG.md", "---\ntype: Note\ntitle: Gone\n---\nKept.\n")
            try put(notes + "/Clash.md", "---\ntype: Note\ntitle: Clash\n---\nA.\n")
            try put(notes + "/clash.md", "---\ntype: Note\ntitle: clash\n---\nB.\n")
            let both = (try? fm.contentsOfDirectory(atPath: notes))?.filter { $0.lowercased() == "clash.md" }.count ?? 0
            try waitFor(seconds: 10) {
                context.stringValue.contains("2 conflicting copies (1 with the original missing)")
                    && (both < 2 || context.stringValue.contains("1 name differing only in case"))
                    && context.stringValue.contains("open Review") && help.stringValue.contains("⌘R Review (")
            }
            for name in ["gone.sync-conflict-20261219-101010-ABCDEFG.md", "Clash.md", "clash.md"] {
                try? fm.removeItem(atPath: notes + "/" + name)
            }
            try waitFor(seconds: 10) { context.stringValue.contains("1 conflicting copy") && !context.stringValue.contains("original missing") }
            try fm.removeItem(atPath: notes + "/old.md")
            try waitFor(seconds: 10) { !ids().contains("old.md") }
            key(kVK_Return)
            guard help.stringValue.contains("list changed"), worker != nil else { throw PilotError("Moved guard") }
            key(kVK_ANSI_R, .command)
            try waitFor { notesReviewing && ids().contains("orchard.sync-conflict-20261219-101010-ABCDEFG.md") && ids().contains("trial.md") }
            key(kVK_Escape)
            field.stringValue = "orchard.md"
            refresh()
            try waitFor { !notesReviewing && ids() == ["orchard.md"] }
            saveNote(folder: notesFolder!, title: "Send reminder", source: "orchard.md", draft: true)
            try waitFor { !busy && help.stringValue.hasPrefix("Saved Proposals/send-reminder-") }
            let saved = try fm.contentsOfDirectory(atPath: notes + "/Proposals")
            guard saved.count == 1, let text = try? String(contentsOfFile: notes + "/Proposals/" + saved[0], encoding: .utf8),
                  text.contains("status: draft"), text.contains("  - resource: \"../orchard.md\"")
            else { throw PilotError("Proposal not written as expected") }
            try waitFor { context.stringValue.contains("no sync peers") }
            try fm.moveItem(atPath: notes, toPath: folder + "/away")
            try waitFor(seconds: 10) { context.stringValue.contains("folder offline, showing the last reading") && !rows.isEmpty }
            try fm.moveItem(atPath: folder + "/away", toPath: notes)
            try waitFor(seconds: 10) { !context.stringValue.contains("offline") }
            // Another folder chosen elsewhere: the panel follows, nothing stale stays.
            let cli = Process()
            cli.executableURL = Worker.cli
            cli.arguments = ["okf", "use", starter]
            cli.standardOutput = FileHandle.nullDevice
            try cli.run()
            cli.waitUntilExit()
            try waitFor(seconds: 10) { notesFolder?.hasSuffix("/Starter") == true && rows.isEmpty && notesPins.isEmpty }
            guard try String(contentsOfFile: notes + "/kit.md", encoding: .utf8) == kit else { throw PilotError("kit.md changed") }
            key(kVK_Escape)
            print("Notes panel passed")
        } else if CommandLine.arguments.contains("--test-reopen") {
            for cycle in 1...10 {
                let url = URL(fileURLWithPath: folder + "/reopen-\(cycle).txt")
                for save in [false, true] {
                    // AppKit needs a real order-in between closes to send windowWillClose again.
                    // Never activate the app or accept mouse input on the test desktop.
                    panel.alphaValue = 0
                    panel.ignoresMouseEvents = true
                    panel.orderBack(nil)
                    show()
                    action(["op":"begin", "kind":"file", "target":url.path])
                    guard let session = worker else { throw PilotError("Missing picker worker") }
                    try waitFor { editing && rows.count >= 2 }
                    guard tags.isEmpty, staged.isEmpty, field.stringValue.isEmpty else {
                        throw PilotError("Reopened with stale edits")
                    }
                    let name = save ? "second" : "first"
                    guard let index = rows.firstIndex(where: { $0["tag"] as? String == name }) else {
                        throw PilotError("Missing seed tag")
                    }
                    select(index)
                    key(kVK_Return)
                    precondition(tags == [name])
                    if save { key(kVK_Return, .command) } else { key(kVK_Escape) }
                    try waitFor { worker == nil }
                    try waitFor { !session.isRunning }
                    print("Cycle \(cycle) \(save ? "save" : "cancel"): query ready, panel closed, worker exited")
                }
            }
        } else {
            let board = NSPasteboard.withUniqueName()
            defer { board.releaseGlobally() }
            let url = URL(fileURLWithPath: folder + "/Café & 100% 範例.txt")
            board.writeObjects([url as NSURL])
            var error: NSString?
            show()
            field.stringValue = "unfinished search"
            tagFile(board, userData: nil, error: &error)
            precondition(error != nil && field.stringValue == "unfinished search")
            field.stringValue = ""
            error = nil
            tagFile(board, userData: nil, error: &error)
            if let error { throw PilotError(error as String) }
            try waitFor { editing && !rows.isEmpty }
            precondition(field.currentEditor() != nil || panel.firstResponder === field)
            key(kVK_DownArrow)
            precondition(table.selectedRow == 1)
            key(kVK_Return)
            precondition(tags.count == 1)
            tagFile(board, userData: nil, error: &error)
            precondition(error != nil && tags.count == 1)
            if CommandLine.arguments.contains("--test-save") {
                key(kVK_Return, .command)
            } else {
                key(kVK_Escape)
            }
        }
        try waitFor { worker == nil }
        try Data("ok".utf8).write(to: URL(fileURLWithPath: folder + "/passed"))
    }
}
#endif
