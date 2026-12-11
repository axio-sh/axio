import Foundation

/// Replays the JSON-lines fixtures in `Fixtures/` behind `AxioRemote`, so
/// the screens can be seen and tested with no Rust and no network. It
/// opens no sockets and reads nothing but its own bundle.
///
/// Fixture lines are protocol v1 frames (mobile design §2) as a server
/// would send them. Lines with a `_demo` key are not protocol: they script
/// the replay. `wait` pauses a thread until its question is answered, and
/// the `allow`, `reject` and `timeout` sections up to `end` say what
/// follows each outcome (`timeout` is the question answered on another
/// screen).
final class DemoRemote: AxioRemote, @unchecked Sendable {
    enum Pacing: Sendable {
        /// Nothing moves until a test calls `step()` or `drain()`.
        case manual
        /// One event per interval, on a background queue like a core thread.
        case every(TimeInterval)
    }

    static let device = "iPhone"
    static let fixtureNow = wireDate("2026-12-12T21:06:00Z")!

    private enum Step {
        case frame(JSON)
        case wait(question: String, steps: Int?, allow: [JSON], reject: [JSON], timeout: [JSON])
    }

    private struct Player {
        var steps: [Step]
        var pos = 0
        var waitedSteps = 0
        var done: Bool { pos >= steps.count }
    }

    private let lock = NSLock()
    private let listener: RemoteListener
    private let bundle: Bundle
    private let shift: TimeInterval
    private let queue = DispatchQueue(label: "sh.axio.demo.core")
    private var timer: DispatchSourceTimer?

    private var computerList: [Computer] = []
    private var seenKeys: [String: String] = [:]
    private var host = ""
    private var rows: [String: ThreadRow] = [:]
    private var projectList: [Project] = []
    private var threads: [String: ThreadReducer] = [:]
    private var players: [String: Player] = [:]
    private var resolved: [String: String] = [:]
    private var drafts: [String: String] = [:]
    private var outbox: [RemoteEvent] = []
    private var paused = false
    private var taskCount = 0

    /// What the phone answered, in order, for tests to check that a
    /// dismissed sheet sent nothing.
    private(set) var answers: [(question: String, option: String)] = []

    init(storeDir: String = "", listener: RemoteListener, pacing: Pacing = .every(0.1),
         bundle: Bundle = Bundle(for: DemoRemote.self), now: Date = Date()) {
        self.listener = listener
        self.bundle = bundle
        self.shift = now.timeIntervalSince(Self.fixtureNow)
        loadHello()
        if case .every(let interval) = pacing {
            let t = DispatchSource.makeTimerSource(queue: queue)
            t.schedule(deadline: .now() + interval, repeating: interval)
            t.setEventHandler { [weak self] in
                guard let self else { return }
                if !self.isPaused { self.step() }
            }
            t.resume()
            timer = t
        }
    }

    deinit { timer?.cancel() }

    private var isPaused: Bool { lock.withLock { paused } }

    // MARK: AxioRemote

    func computers() -> [Computer] { lock.withLock { computerList } }

    func connect(computer: String, deviceKey: Data) {
        lock.withLock {
            guard let i = computerList.firstIndex(where: { $0.id == computer }) else { return }
            let c = computerList[i]
            let seen = seenKeys[c.id] ?? c.fingerprint
            let state: ConnState = seen == c.fingerprint ? .online : .identityChanged(saved: c.fingerprint, now: seen)
            computerList[i].state = state
            outbox.append(.connection(computer: computer, state: state))
        }
    }

    func pause() { lock.withLock { paused = true } }
    func resume() { lock.withLock { paused = false } }

    func pair(offer: PairOffer, deviceName: String, deviceKey: Data) throws -> Computer {
        throw RemoteError.notAvailable(reason: "Pairing arrives after the security review.")
    }

    func forget(computer: String) {
        lock.withLock { computerList.removeAll { $0.id == computer } }
    }

    func threads(computer: String) -> [ThreadRow] {
        lock.withLock {
            guard computer == host else { return [] }
            return rows.values.sorted { $0.updatedAt > $1.updatedAt }
        }
    }

    func openThread(computer: String, session: String) -> ThreadView {
        lock.withLock {
            if threads[session] == nil { attach(session) }
            var view = threads[session]?.view ?? Self.emptyView(session)
            view.draft = drafts[session] ?? ""
            return view
        }
    }

    func closeThread(computer: String, session: String) {}

    func older(computer: String, session: String) {
        lock.withLock { threads[session]?.view.hasOlder = false }
    }

    func send(computer: String, session: String, text: String, input: InputKind) -> String {
        let id = UUID().uuidString.lowercased()
        lock.withLock {
            guard var reducer = threads[session] else { return }
            if let by = reducer.view.elsewhere {
                outbox.append(.error(computer: computer, message: "This thread runs in the \(by). It is read only here."))
                return
            }
            drafts[session] = nil
            let user = update(session, ["sessionUpdate": "user_message_chunk",
                                        "content": ["type": "text", "text": .string(text)],
                                        "_meta": ["axio": ["clientMessageId": .string(id), "from": ["kind": "device", "name": .string(Self.device)]]]])
            if reducer.view.running {
                // A steer joins the running turn, ahead of anything the
                // script still holds back for a question.
                insertNow(session, [user])
            } else {
                reducer.view.running = true
                threads[session] = reducer
                queueAfter(session, [user] + demoReply(session, title: rows[session]?.title ?? "",
                                                        text: "Demo data: this message went nowhere. When the phone talks to a real `axio serve`, the reply streams here."))
            }
        }
        return id
    }

    func answer(computer: String, session: String, question: String, option: String) throws {
        try lock.withLock {
            guard let reducer = threads[session] else { throw RemoteError.notFound }
            guard let q = reducer.view.pending, q.id == question else {
                if let by = resolved[question] { throw RemoteError.alreadyAnswered(by: by) }
                throw RemoteError.unknownQuestion
            }
            guard let opt = q.options.first(where: { $0.id == option }) else { throw RemoteError.unknownQuestion }
            answers.append((question, option))
            resolved[question] = Self.device
            let allow = opt.kind == .allowOnce || opt.kind == .allowAlways
            let resolution = update(session, ["sessionUpdate": "permission_resolved", "questionId": .string(question),
                                              "outcome": ["outcome": "selected", "optionId": .string(option)],
                                              "by": ["kind": "device", "name": .string(Self.device)]])
            var branch: [JSON] = []
            if var p = players[session], !p.done, case .wait(let qid, _, let a, let r, _) = p.steps[p.pos], qid == question {
                branch = allow ? a : r
                p.steps.replaceSubrange(p.pos...p.pos, with: ([resolution] + branch).map(Step.frame))
                players[session] = p
            } else {
                insertNow(session, [resolution])
            }
        }
    }

    func stop(computer: String, session: String) {
        lock.withLock {
            guard let reducer = threads[session], reducer.view.running, reducer.view.elsewhere == nil else { return }
            var frames: [JSON] = []
            if let q = reducer.view.pending {
                resolved[q.id] = Self.device
                frames.append(update(session, ["sessionUpdate": "permission_resolved", "questionId": .string(q.id),
                                               "outcome": ["outcome": "cancelled"],
                                               "by": ["kind": "device", "name": .string(Self.device)]]))
            }
            frames.append(update(session, ["sessionUpdate": "turn_end", "turnId": "", "stopReason": "cancelled", "unsteered": []]))
            frames.append(changed(session, state: "idle", preview: "Stopped"))
            players[session] = Player(steps: frames.map(Step.frame))
        }
    }

    func projects(computer: String) -> [Project] {
        lock.withLock { computer == host ? projectList.sorted { $0.lastUsedAt > $1.lastUsedAt } : [] }
    }

    func newTask(computer: String, project: String, text: String, input: InputKind) -> String {
        lock.withLock {
            taskCount += 1
            let session = "demo-\(taskCount)"
            let p = projectList.first { $0.id == project }
            let title = Self.titleFrom(text)
            let cwd = (p?.path ?? "~").replacingOccurrences(of: "~", with: "/Users/me")
            rows[session] = ThreadRow(session: session, title: title, project: p?.name ?? "", state: .running,
                                      pending: 0, preview: "Starting", updatedAt: Date())
            var view = Self.emptyView(session)
            view.title = title
            view.project = p?.name ?? ""
            view.cwd = cwd
            view.running = true
            threads[session] = ThreadReducer(view: view)
            let user = update(session, ["sessionUpdate": "user_message_chunk", "content": ["type": "text", "text": .string(text)],
                                        "_meta": ["axio": ["from": ["kind": "device", "name": .string(Self.device)]]]])
            players[session] = Player(steps: ([user] + demoReply(session, title: title,
                text: "Demo data: nothing ran. When the phone talks to a real `axio serve`, this task starts on the computer with the project's own settings.")).map(Step.frame))
            outbox.append(.threadsChanged(computer: computer))
            return session
        }
    }

    func setDraft(computer: String, session: String, text: String) {
        lock.withLock { drafts[session] = text.isEmpty ? nil : text }
    }

    // MARK: Replay

    /// Delivers the next queued event and advances each thread one frame.
    /// Returns whether anything happened.
    @discardableResult
    func step() -> Bool {
        let (events, moved) = lock.withLock { () -> ([RemoteEvent], Bool) in
            var events = outbox
            outbox = []
            var moved = !events.isEmpty
            for session in players.keys.sorted() {
                guard var p = players[session], !p.done else { continue }
                switch p.steps[p.pos] {
                case .frame(let f):
                    p.pos += 1
                    players[session] = p
                    events += apply(f)
                    moved = true
                case .wait(_, let limit, _, _, let timeout):
                    guard let limit else { continue }
                    p.waitedSteps += 1
                    if p.waitedSteps >= limit {
                        p.steps.replaceSubrange(p.pos...p.pos, with: timeout.map(Step.frame))
                        p.waitedSteps = 0
                        moved = true
                    }
                    players[session] = p
                }
            }
            return (events, moved)
        }
        for e in events { listener.onEvent(event: e) }
        return moved
    }

    /// Steps until every thread is finished or waiting for an answer.
    /// Waits with a time limit do not count down here; see `expireWaits`.
    func drain() {
        while lock.withLock({ hasWork }) { step() }
    }

    /// Ends every timed wait now, as if another screen had answered.
    func expireWaits() {
        lock.withLock {
            for (session, var p) in players where !p.done {
                if case .wait(_, .some, _, _, let timeout) = p.steps[p.pos] {
                    p.steps.replaceSubrange(p.pos...p.pos, with: timeout.map(Step.frame))
                    players[session] = p
                }
            }
        }
    }

    private var hasWork: Bool {
        !outbox.isEmpty || players.values.contains { p in
            if p.done { return false }
            if case .frame = p.steps[p.pos] { return true }
            return false
        }
    }

    // MARK: Loading

    private func fixture(_ name: String, _ ext: String) -> String? {
        guard let url = bundle.url(forResource: name, withExtension: ext) else { return nil }
        return try? String(contentsOf: url, encoding: .utf8)
    }

    private func date(_ j: JSON) -> Date { (wireDate(j) ?? Self.fixtureNow).addingTimeInterval(shift) }

    private func loadHello() {
        if let text = fixture("computers", "json"),
           let list = try? JSONDecoder().decode(JSON.self, from: Data(text.utf8)) {
            for c in list.array {
                let id = c["id"].string ?? ""
                computerList.append(Computer(id: id, name: c["name"].string ?? "", address: c["address"].string ?? "",
                                             fingerprint: c["pin"].string ?? "", state: .connecting))
                seenKeys[id] = c["seen"].string
            }
        }
        guard let text = fixture("hello", "jsonl"), let lines = try? jsonLines(text) else { return }
        for line in lines {
            let r = line["result"]
            if let id = r["host"]["id"].string { host = id }
            for s in r["sessions"].array { row(from: s) }
            for p in r["projects"].array {
                projectList.append(Project(id: p["projectId"].string ?? "", name: p["name"].string ?? "",
                                           path: p["path"].string ?? "", lastUsedAt: date(p["lastUsedAt"])))
            }
        }
    }

    private func row(from s: JSON, at time: Date? = nil) {
        let session = s["sessionId"].string ?? ""
        let axio = s["_meta"]["axio"]
        let old = rows[session]
        let state: ThreadState = switch s["state"].string ?? axio["state"].string ?? "" {
        case "running": .running
        case "waiting": .waiting
        case "elsewhere": .elsewhere(by: axio["elsewhere"].string ?? "terminal")
        default: .idle
        }
        rows[session] = ThreadRow(
            session: session,
            title: s["title"].string ?? old?.title ?? "",
            project: axio["project"].string ?? old?.project ?? "",
            state: state,
            pending: UInt32(s["pending"].int ?? axio["pending"].int ?? 0),
            preview: axio["preview"].string ?? old?.preview ?? "",
            updatedAt: time ?? date(s["updatedAt"]))
    }

    /// Builds the view from the fixture's reset snapshot and queues the
    /// live part.
    private func attach(_ session: String) {
        guard let text = fixture("thread-\(session)", "jsonl"), let lines = try? jsonLines(text), let first = lines.first else {
            threads[session] = ThreadReducer(view: Self.emptyView(session))
            return
        }
        let r = first["result"], st = r["state"]
        let usage = st["usage"]
        var reducer = ThreadReducer(view: ThreadView(
            session: session, title: st["title"].string ?? "", project: st["project"].string ?? "",
            cwd: st["cwd"].string ?? "", mode: st["mode"].string ?? "default", model: st["model"].string ?? "",
            running: st["running"].bool ?? false, status: nil,
            usage: usage.isNull ? nil : Usage(used: usage["used"].uint64 ?? 0, size: usage["size"].uint64 ?? 0),
            items: [], pending: nil, hasOlder: r["olderCursor"].string != nil,
            elsewhere: st["elsewhere"].string, draft: ""))
        for u in r["updates"].array { reducer.apply(Update(u)) }
        let running = st["running"].bool ?? false
        reducer.view.running = running
        if !st["pending"].isNull { reducer.apply(Update(st["pending"])) }
        if var q = reducer.view.pending { q.askedAt = date(st["pending"]["askedAt"]); reducer.view.pending = q }
        threads[session] = reducer
        players[session] = Player(steps: Self.steps(Array(lines.dropFirst())))
    }

    private static func steps(_ lines: [JSON]) -> [Step] {
        var out: [Step] = []
        var i = 0
        while i < lines.count {
            let l = lines[i]
            guard l["_demo"].string == "wait" else { out.append(.frame(l)); i += 1; continue }
            var sections: [String: [JSON]] = [:]
            var current = ""
            i += 1
            while i < lines.count, lines[i]["_demo"].string != "end" {
                if let name = lines[i]["_demo"].string { current = name } else { sections[current, default: []].append(lines[i]) }
                i += 1
            }
            i += 1
            out.append(.wait(question: l["questionId"].string ?? "", steps: l["steps"].int,
                             allow: sections["allow"] ?? [], reject: sections["reject"] ?? [], timeout: sections["timeout"] ?? []))
        }
        return out
    }

    // MARK: Applying frames

    private func apply(_ frame: JSON) -> [RemoteEvent] {
        let params = frame["params"]
        switch frame["method"].string {
        case "sessions/changed":
            // A live change happens now, whatever time the fixture wrote.
            row(from: params, at: Date())
            return [.threadsChanged(computer: host)]
        case "session/update":
            let session = params["sessionId"].string ?? ""
            guard var reducer = threads[session] else { return [] }
            let u = Update(params["update"])
            if case .toolCall(let j) = u, j["status"].string == "pending", var row = rows[session] {
                row.preview = j["title"].string ?? row.preview
                rows[session] = row
            }
            let changedAt = reducer.apply(u) ?? reducer.view.items.count
            threads[session] = reducer
            var events: [RemoteEvent] = []
            switch u {
            case .permissionRequest:
                if var q = reducer.view.pending {
                    q.askedAt = Date()
                    threads[session]?.view.pending = q
                    events.append(.question(computer: host, session: session, question: q))
                }
            case .permissionResolved(let qid, _, let by):
                resolved[qid] = by
                events.append(.questionResolved(computer: host, session: session, question: qid, by: by))
            case .turnEnd(let stop, _, let unsent):
                events.append(.turnEnded(computer: host, session: session, stop: stop, unsent: unsent))
            default: break
            }
            // What happened to the question first, then "re-read": the
            // order a screen needs to say who answered before it closes.
            events.append(.threadChanged(computer: host, session: session, fromItem: UInt32(changedAt)))
            return events
        default:
            return []
        }
    }

    // MARK: Helpers

    private func insertNow(_ session: String, _ frames: [JSON]) {
        var p = players[session] ?? Player(steps: [])
        p.steps.insert(contentsOf: frames.map(Step.frame), at: p.pos)
        players[session] = p
    }

    private func queueAfter(_ session: String, _ frames: [JSON]) {
        var p = players[session] ?? Player(steps: [])
        p.steps.append(contentsOf: frames.map(Step.frame))
        players[session] = p
    }

    private func update(_ session: String, _ u: [String: JSON]) -> JSON {
        ["jsonrpc": "2.0", "method": "session/update",
         "params": ["sessionId": .string(session), "seq": 0, "update": .object(u)]]
    }

    private func changed(_ session: String, state: String, preview: String) -> JSON {
        ["jsonrpc": "2.0", "method": "sessions/changed",
         "params": ["sessionId": .string(session), "state": .string(state), "pending": 0,
                    "updatedAt": .string(Date().addingTimeInterval(-shift).formatted(.iso8601)),
                    "_meta": ["axio": ["preview": .string(preview)]]]]
    }

    private func demoReply(_ session: String, title: String, text: String) -> [JSON] {
        var frames = [changed(session, state: "running", preview: "Working")]
        frames.append(update(session, ["sessionUpdate": "turn_start", "turnId": "demo"]))
        for word in text.split(separator: " ", omittingEmptySubsequences: false) {
            frames.append(update(session, ["sessionUpdate": "agent_message_chunk",
                                           "content": ["type": "text", "text": .string(word + " ")]]))
        }
        frames.append(update(session, ["sessionUpdate": "turn_end", "turnId": "demo", "stopReason": "end_turn", "unsteered": []]))
        frames.append(changed(session, state: "idle", preview: String(text.prefix(60))))
        return frames
    }

    static func titleFrom(_ text: String) -> String {
        let line = text.split(whereSeparator: \.isNewline).first.map(String.init) ?? text
        let t = line.trimmingCharacters(in: .whitespaces)
        let clipped = t.count > 48 ? String(t.prefix(47)) + "…" : t
        return clipped.prefix(1).uppercased() + clipped.dropFirst()
    }

    static func emptyView(_ session: String) -> ThreadView {
        ThreadView(session: session, title: "", project: "", cwd: "", mode: "default", model: "", running: false,
                   status: nil, usage: nil, items: [], pending: nil, hasOlder: false, elsewhere: nil, draft: "")
    }
}

// Literals for building frames in code.
extension JSON: ExpressibleByStringLiteral, ExpressibleByIntegerLiteral, ExpressibleByDictionaryLiteral,
                ExpressibleByArrayLiteral {
    init(stringLiteral value: String) { self = .string(value) }
    init(integerLiteral value: Int) { self = .number(Double(value)) }
    init(dictionaryLiteral elements: (String, JSON)...) { self = .object(Dictionary(uniqueKeysWithValues: elements)) }
    init(arrayLiteral elements: JSON...) { self = .array(elements) }
}
