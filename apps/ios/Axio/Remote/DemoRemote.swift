#if DEMO
import Foundation

/// Replays the JSON-lines fixtures in `Fixtures/` behind `AxioRemote`, so
/// the screens can be seen and tested with no Rust and no network. It
/// opens no sockets and reads nothing but its own bundle. It is built only
/// in the Debug configuration (the `DEMO` condition); a Release build has
/// neither this class nor the fixtures.
///
/// Fixture lines are protocol v1 frames in the shapes `axio-protocol`
/// writes, read by the decoders in `Wire.swift`, and so are the frames this
/// class makes up for what the phone does. Lines with a `_demo` key are not
/// protocol: they script the replay. `wait` pauses a thread until its
/// question is answered, and the `allow`, `reject` and `timeout` sections up
/// to `end` say what follows each outcome (`timeout` is the question
/// answered on another screen).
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
    private var cwds: [String: String] = [:]
    private var projectList: [Project] = []
    private var threads: [String: ThreadReducer] = [:]
    private var players: [String: Player] = [:]
    private var resolved: [String: String] = [:]
    private var drafts: [String: String] = [:]
    private var cursors: [String: (epoch: String, seq: UInt64)] = [:]
    private var issued: [String: UInt64] = [:]
    private var outbox: [RemoteEvent] = []
    private var paused = false
    private var taskCount = 0

    /// What the phone answered, in order, for tests to check that a
    /// dismissed sheet sent nothing.
    private(set) var answers: [(question: String, option: String)] = []
    /// Frames that did not decode, with why: a fixture bug, or a test's
    /// deliberately bad frame. Either way nothing changed.
    private(set) var rejected: [String] = []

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
                queueAfter(session, [user] + demoReply(session,
                    text: "Demo data: this message went nowhere. When the phone talks to a real `axio serve`, the reply streams here."))
            }
        }
        return id
    }

    func answer(computer: String, session: String, question: String, option: String) throws {
        try lock.withLock {
            guard computer == host, var reducer = threads[session] else { throw RemoteError.notFound }
            if let by = resolved[question] { throw RemoteError.alreadyAnswered(by: by) }
            guard let q = reducer.view.pending, q.id == question else { throw RemoteError.unknownQuestion }
            guard let opt = q.options.first(where: { $0.id == option }) else { throw RemoteError.unknownQuestion }
            guard q.canSelect(option) else { throw RemoteError.notSelectable }
            // The answer takes the question here, under the lock, before
            // anything replays: a second answer finds it gone.
            reducer.view.pending = nil
            threads[session] = reducer
            resolved[question] = Self.device
            answers.append((question, option))
            let allow = opt.kind == .allowOnce || opt.kind == .allowAlways
            let resolution = update(session, ["sessionUpdate": "_axio/permission_resolved", "questionId": .string(question),
                                              "outcome": ["outcome": "selected", "optionId": .string(option)],
                                              "by": ["kind": "device", "name": .string(Self.device)]])
            if var p = players[session], !p.done, case .wait(let qid, _, let a, let r, _) = p.steps[p.pos], qid == question {
                p.steps.replaceSubrange(p.pos...p.pos, with: ([resolution] + (allow ? a : r)).map(Step.frame))
                players[session] = p
            } else {
                insertNow(session, [resolution])
            }
        }
    }

    func stop(computer: String, session: String) {
        lock.withLock {
            guard var reducer = threads[session], reducer.view.running, reducer.view.elsewhere == nil else { return }
            var frames: [JSON] = []
            if let q = reducer.view.pending {
                reducer.view.pending = nil
                threads[session] = reducer
                resolved[q.id] = Self.device
                frames.append(update(session, ["sessionUpdate": "_axio/permission_resolved", "questionId": .string(q.id),
                                               "outcome": ["outcome": "cancelled"],
                                               "by": ["kind": "device", "name": .string(Self.device)],
                                               "_meta": ["axio": ["cause": "withdrawn"]]]))
            }
            frames.append(turnEnd(session, stop: "cancelled"))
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
            let cwd = (p?.path ?? "~").replacingOccurrences(of: "~", with: "/Users/dev")
            cwds[session] = cwd
            rows[session] = ThreadRow(session: session, title: title, project: p?.name ?? "", state: .running,
                                      pending: 0, preview: "Starting", updatedAt: Date())
            var view = Self.emptyView(session)
            view.title = title
            view.project = p?.name ?? ""
            view.cwd = cwd
            view.running = true
            threads[session] = ThreadReducer(view: view)
            cursors[session] = (epoch: "0000000000000000", seq: 0)
            let user = update(session, ["sessionUpdate": "user_message_chunk", "content": ["type": "text", "text": .string(text)],
                                        "_meta": ["axio": ["from": ["kind": "device", "name": .string(Self.device)]]]])
            players[session] = Player(steps: ([user] + demoReply(session,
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

    /// Applies one frame now, as if the server had just sent it: how tests
    /// feed the Rust golden frames through the same path as the replay.
    func deliver(_ line: String) throws {
        let frame = try JSON.parse(line)
        let events = lock.withLock { apply(frame) }
        for e in events { listener.onEvent(event: e) }
    }

    /// Where the session's event stream stands: its epoch and the highest
    /// `seq` applied in it.
    func cursor(_ session: String) -> (epoch: String, seq: UInt64)? {
        lock.withLock { cursors[session] }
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
        if let text = fixture("computers", "json"), let list = try? JSON.parse(text) {
            for c in list.array {
                let id = c["id"].string ?? ""
                computerList.append(Computer(id: id, name: c["name"].string ?? "", address: c["address"].string ?? "",
                                             fingerprint: c["pin"].string ?? "", state: .connecting))
                seenKeys[id] = c["seen"].string
            }
        }
        guard let text = fixture("hello", "jsonl"), let lines = try? jsonLines(text) else { return }
        for line in lines {
            do {
                let r = try Frame(line).result
                if let id = r["_meta"]["axio"]["host"]["id"].string { host = id }
                for s in try r.optList("sessions") ?? [] { try row(from: s) }
                for p in try r.optList("projects") ?? [] {
                    projectList.append(Project(id: try p.str("projectId"), name: try p.str("name"),
                                               path: try p.str("path"), lastUsedAt: date(try p.field("lastUsedAt"))))
                }
            } catch {
                rejected.append("hello: \(error)")
            }
        }
    }

    /// A list row, or a change to one. A live change happens now, whatever
    /// time the fixture wrote.
    private func row(from s: JSON, live: Bool = false) throws {
        let r = try ThreadRow(wire: s, updatedAt: live ? Date() : date(s.field("updatedAt")))
        if s["removed"].bool == true {
            rows[r.session] = nil
            return
        }
        cwds[r.session] = try s.str("cwd")
        var merged = r
        if let old = rows[r.session] {
            if merged.project.isEmpty { merged.project = old.project }
            if merged.preview.isEmpty { merged.preview = old.preview }
        }
        rows[r.session] = merged
    }

    /// Builds the view from the fixture's attach result and queues the live
    /// part.
    private func attach(_ session: String) {
        guard let text = fixture("thread-\(session)", "jsonl"), let lines = try? jsonLines(text), let first = lines.first else {
            threads[session] = ThreadReducer(view: Self.emptyView(session))
            return
        }
        do {
            let a = try Attach(Frame(first).result)
            var view = a.view
            view.pending = nil
            var reducer = ThreadReducer(view: view)
            for u in a.updates { reducer.apply(u) }
            for e in a.events { reducer.apply(e.update) }
            // The snapshot's own state wins over what its updates implied.
            reducer.view.running = a.view.running
            if var q = a.view.pending {
                q.askedAt = q.askedAt.addingTimeInterval(shift)
                reducer.view.pending = q
            }
            threads[session] = reducer
            cursors[session] = (a.epoch, a.events.last?.seq ?? a.seq)
        } catch {
            rejected.append("attach \(session): \(error)")
            threads[session] = ThreadReducer(view: Self.emptyView(session))
        }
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

    /// Decodes and applies one frame. A frame that does not decode changes
    /// nothing and is noted in `rejected`.
    private func apply(_ json: JSON) -> [RemoteEvent] {
        do {
            let frame = try Frame(json)
            switch frame.method {
            case "_axio/sessions/changed":
                try row(from: frame.params, live: true)
                return [.threadsChanged(computer: host)]
            case "session/update":
                return try apply(SessionUpdate(frame))
            default:
                return []
            }
        } catch {
            rejected.append("\(error)")
            return []
        }
    }

    private func apply(_ su: SessionUpdate) -> [RemoteEvent] {
        let session = su.session
        let old = cursors[session]
        cursors[session] = (su.epoch, old?.epoch == su.epoch ? max(su.seq, old?.seq ?? 0) : su.seq)
        guard var reducer = threads[session] else { return [] }
        let u = su.update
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
            if resolved[qid] == nil { resolved[qid] = by }
            events.append(.questionResolved(computer: host, session: session, question: qid, by: by))
        case .turnEnd(let stop, _, let unsent):
            events.append(.turnEnded(computer: host, session: session, stop: stop, unsent: unsent))
        default: break
        }
        // What happened to the question first, then "re-read": the order a
        // screen needs to say who answered before it closes.
        events.append(.threadChanged(computer: host, session: session, fromItem: UInt32(changedAt)))
        return events
    }

    // MARK: Frames the phone's actions cause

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

    private func nextSeq(_ session: String) -> UInt64 {
        let n = max(issued[session] ?? 0, cursors[session]?.seq ?? 0) + 1
        issued[session] = n
        return n
    }

    private func update(_ session: String, _ u: [String: JSON]) -> JSON {
        ["jsonrpc": "2.0", "protocolVersion": 1, "method": "session/update",
         "params": ["sessionId": .string(session), "update": .object(u)],
         "epoch": .string(cursors[session]?.epoch ?? "0000000000000000"), "seq": .number(String(nextSeq(session)))]
    }

    private func turnEnd(_ session: String, stop: String) -> JSON {
        update(session, ["sessionUpdate": "_axio/turn_end", "turnId": "demo", "stopReason": .string(stop), "unsteered": [],
                         "usage": ["totalTokens": 0, "inputTokens": 0, "outputTokens": 0,
                                   "cachedReadTokens": 0, "cachedWriteTokens": 0]])
    }

    private func changed(_ session: String, state: String, preview: String) -> JSON {
        let row = rows[session]
        return ["jsonrpc": "2.0", "protocolVersion": 1, "method": "_axio/sessions/changed",
                "params": ["sessionId": .string(session), "title": .string(row?.title ?? ""),
                           "cwd": .string(cwds[session] ?? ""),
                           "updatedAt": .string(Date().addingTimeInterval(-shift).formatted(.iso8601)),
                           "_meta": ["axio": ["state": .string(state), "pending": 0,
                                              "project": .string(row?.project ?? ""), "preview": .string(preview)]]]]
    }

    private func demoReply(_ session: String, text: String) -> [JSON] {
        var frames = [changed(session, state: "running", preview: "Working")]
        frames.append(update(session, ["sessionUpdate": "_axio/turn_start", "turnId": "demo",
                                       "from": ["kind": "device", "name": .string(Self.device)]]))
        for word in text.split(separator: " ", omittingEmptySubsequences: false) {
            frames.append(update(session, ["sessionUpdate": "agent_message_chunk",
                                           "content": ["type": "text", "text": .string(word + " ")]]))
        }
        frames.append(turnEnd(session, stop: "end_turn"))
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
#endif
