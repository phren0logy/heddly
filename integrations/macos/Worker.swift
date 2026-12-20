import Foundation

typealias Message = [String: Any]

struct PilotError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

// Each panel owns one Rust session. Never put tag text in a shell command.
final class Worker {
    static let cli = Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/heddly")
    static let environment = ProcessInfo.processInfo.environment
    static let database: URL = {
        if let path = environment["HEDDLY_DB"] { return URL(fileURLWithPath: path) }
        if let root = environment["XDG_DATA_HOME"], root.hasPrefix("/") {
            return URL(fileURLWithPath: root).appendingPathComponent("heddly/library.db")
        }
        let home = environment["HOME"].map { URL(fileURLWithPath: $0) }
        return (home ?? FileManager.default.homeDirectoryForCurrentUser)
            .appendingPathComponent("Library/Application Support/Heddly/library.db")
    }()

    static func process(_ arguments: [String]) -> Process {
        let child = Process()
        child.executableURL = cli
        child.arguments = arguments
        child.standardInput = FileHandle.nullDevice
        child.standardOutput = FileHandle.nullDevice
        return child
    }

    static func initialize() throws {
        if FileManager.default.fileExists(atPath: database.path) { return }
        let child = process(["init"])
        try child.run()
        child.waitUntilExit()
        guard child.terminationStatus == 0 else { throw PilotError("Could not create the Heddly library.") }
    }

    private let child: Process
    private let input = Pipe()
    private let output = Pipe()
    private var buffer = Data()
    private let queue = DispatchQueue(label: "local.heddly.picker")

    init() throws {
        child = Self.process(["--db", Self.database.path, "overlay"])
        child.standardInput = input
        child.standardOutput = output
        try child.run()
    }

    #if PANEL_TEST
    var isRunning: Bool { child.isRunning }
    #endif

    func close() {
        try? input.fileHandleForWriting.close()
        if child.isRunning { child.terminate() }
    }

    private func write(_ request: Message) throws {
        var data = try JSONSerialization.data(withJSONObject: request)
        data.append(10)
        guard data.count <= 65536 else { throw PilotError("Request too large.") }
        try input.fileHandleForWriting.write(contentsOf: data)
    }

    private func read() throws -> Message {
        while true {
            if let end = buffer.firstIndex(of: 10) {
                let line = buffer.prefix(upTo: end)
                buffer.removeSubrange(...end)
                guard let reply = try JSONSerialization.jsonObject(with: line) as? Message else {
                    throw PilotError("Invalid response from Heddly.")
                }
                return reply
            }
            let chunk = output.fileHandleForReading.availableData
            guard !chunk.isEmpty else { throw PilotError("The picker stopped. Reopen Heddly.") }
            buffer.append(chunk)
        }
    }

    // Synchronous exchanges are only used in the isolated smoke test.
    func exchange(_ request: Message) throws -> Message {
        try write(request)
        let reply = try read()
        if let error = reply["error"] as? String { throw PilotError(error) }
        return reply
    }

    private typealias Completion = (Result<Message, Error>) -> Void
    private var pending: [Completion] = []
    private var failure: Error?

    // A recommendation may arrive while the user is idle. Keep reading
    // independently of writes. All callbacks and request ordering live on main.
    func listen(events: @escaping (Message) -> Void) {
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                while true {
                    let reply = try self.read()
                    DispatchQueue.main.async {
                        if reply["event"] != nil { events(reply); return }
                        guard !self.pending.isEmpty else { return }
                        let complete = self.pending.removeFirst()
                        if let error = reply["error"] as? String { complete(.failure(PilotError(error))) }
                        else { complete(.success(reply)) }
                    }
                }
            } catch { DispatchQueue.main.async { self.fail(error) } }
        }
    }

    private func fail(_ error: Error) {
        failure = error
        let callbacks = pending
        pending.removeAll()
        for callback in callbacks { callback(.failure(error)) }
    }

    func send(_ request: Message, completion: @escaping (Result<Message, Error>) -> Void) {
        if let failure { completion(.failure(failure)); return }
        pending.append(completion)
        queue.async {
            do { try self.write(request) }
            catch { DispatchQueue.main.async { self.fail(error); self.close() } }
        }
    }
}

// Only the bundled CLI sends this private, one-shot launch request.
func launchRequest(_ data: Data) throws -> Message {
    guard data.count <= 65536,
          let payload = try JSONSerialization.jsonObject(with: data) as? Message,
          let db = payload["db"] as? String, db == Worker.environment["HEDDLY_DB"],
          db.hasPrefix("/"), let kind = payload["kind"] as? String
    else { throw PilotError("Invalid picker request.") }
    if kind == "browse" { return [:] }
    if kind == "notes" { return ["notes": true] }
    guard let target = payload["target"] as? String else { throw PilotError("Missing target.") }
    var request: Message = ["op":"begin", "kind":kind, "target":target]
    if kind == "review" {
        guard let ticket = payload["ticket"] as? String, let type = payload["reviewKind"] as? String
        else { throw PilotError("Missing review ticket.") }
        if type == "item" { return ["op":"begin_item", "id":target, "ticket":ticket] }
        request["kind"] = type
        request["ticket"] = ticket
    }
    return request
}

// Run only against a fresh, private library. No windows or network access.
func smokeTest() throws {
    guard let path = Worker.environment["HEDDLY_DB"], path.hasPrefix("/"),
          !FileManager.default.fileExists(atPath: path) else {
        throw PilotError("Choose an unused absolute HEDDLY_DB for this test.")
    }
    try Worker.initialize()
    let worker = try Worker()
    defer { worker.close() }
    let url = "https://example.org/kitchen"
    _ = try worker.exchange(["op":"begin", "kind":"url", "target":url])
    _ = try worker.exchange(["op":"save", "tags":["home/kitchen", "review"]])
    let browse = try Worker()
    defer { browse.close() }
    let q: Message = ["op":"search", "text":"ktch", "tags":["home"]]
    let response = try browse.exchange(q)
    guard let rows = response["rows"] as? [Message], rows.count == 1,
          let id = rows[0]["id"] as? String else { throw PilotError("Search failed.") }
    let edit = try browse.exchange(["op":"choose", "id":id, "edit":true])
    guard edit["title"] as? String == url else { throw PilotError("Wrong selection.") }
    _ = try browse.exchange(["op":"back"])
    _ = try browse.exchange(q)
    _ = try browse.exchange(["op":"choose", "id":id, "edit":true])
    _ = try browse.exchange(["op":"save", "tags":["home/kitchen"]])
    let saved = try browse.exchange(q)
    guard let hits = saved["rows"] as? [Message], hits.first?["tags"] as? [String] == ["home/kitchen"]
    else { throw PilotError("Edit failed.") }
    print("Heddly Mac worker passed")
}
