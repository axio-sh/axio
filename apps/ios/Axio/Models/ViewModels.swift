import Foundation
import Observation

// One small model per screen, over the store. They hold what a screen
// decides (sections, labels, what a tap does) so the views stay layout and
// the tests can drive the screens without SwiftUI.

// MARK: Threads

@MainActor @Observable
final class ThreadListModel {
    struct Section: Equatable {
        var title: String
        var rows: [ThreadRow]
    }

    let store: RemoteStore
    init(store: RemoteStore) { self.store = store }

    var computerName: String { store.computer?.name ?? "No computer" }

    var connection: String {
        switch store.computer?.state {
        case .online: "online"
        case .connecting: "connecting"
        case .offline(let ms): "offline, retrying in \(max(1, ms / 1000)) s"
        case .identityChanged: "identity changed"
        case nil: "not paired"
        }
    }

    var identityChanged: Bool {
        if case .identityChanged = store.computer?.state { return true }
        return false
    }

    /// Needs you, then running, then the rest by age (§5 "Threads").
    var sections: [Section] {
        let rows = store.rows
        let waiting = rows.filter { $0.state == .waiting }
        let running = rows.filter { $0.state == .running }
        let rest = rows.filter { $0.state != .waiting && $0.state != .running }
        return [Section(title: "Needs you", rows: waiting),
                Section(title: "Running", rows: running),
                Section(title: "Recent", rows: rest)].filter { !$0.rows.isEmpty }
    }

    static func stateWord(_ s: ThreadState) -> String? {
        switch s {
        case .waiting: "Needs you"
        case .running: "Running"
        case .elsewhere(let by): "In the \(by), read only"
        case .idle: nil
        }
    }

    /// Everything a sighted person reads, the state before the age (GUI
    /// design §5.3).
    static func spokenLabel(_ r: ThreadRow, now: Date = Date()) -> String {
        [r.title, stateWord(r.state)?.lowercased(), r.project, r.preview, Age.spoken(r.updatedAt, now: now)]
            .compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

enum Age {
    static func short(_ d: Date, now: Date = Date()) -> String {
        let s = max(0, Int(now.timeIntervalSince(d)))
        if s < 60 { return "now" }
        if s < 3600 { return "\(s / 60)m" }
        if s < 86400 { return "\(s / 3600)h" }
        return "\(s / 86400)d"
    }

    static func spoken(_ d: Date, now: Date = Date()) -> String {
        let s = max(0, Int(now.timeIntervalSince(d)))
        func n(_ v: Int, _ unit: String) -> String { "\(v) \(unit)\(v == 1 ? "" : "s") ago" }
        if s < 60 { return "just now" }
        if s < 3600 { return n(s / 60, "minute") }
        if s < 86400 { return n(s / 3600, "hour") }
        return n(s / 86400, "day")
    }
}

// MARK: Thread

@MainActor @Observable
final class ThreadModel {
    let store: RemoteStore
    let session: String
    var composer = ""
    /// The question the permission sheet shows; nil when it is closed.
    var reviewing: Question?
    var dictationNotice = false

    init(store: RemoteStore, session: String) {
        self.store = store
        self.session = session
    }

    var view: ThreadView? { store.views[session] }
    var question: Question? { view?.pending }
    var running: Bool { view?.running ?? false }
    var readOnly: Bool { view?.elsewhere != nil }
    var unsent: [String] { store.unsent[session] ?? [] }

    var readOnlyNote: String? {
        view?.elsewhere.map { "This thread runs in the \($0). You can read it here; answer it there." }
    }

    var placeholder: String { running ? "Add to this turn…" : "Reply…" }
    var canSend: Bool { !readOnly && !composer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    var canStop: Bool { running && !readOnly }

    /// "app · default · sonnet · 41% context"
    var subtitle: String {
        guard let v = view else { return "" }
        var parts = [v.project, v.mode, Self.shortModel(v.model)].filter { !$0.isEmpty }
        if let u = v.usage, u.size > 0 { parts.append("\(Int((Double(u.used) / Double(u.size) * 100).rounded()))% context") }
        return parts.joined(separator: " · ")
    }

    var status: String? {
        guard let v = view, v.running else { return nil }
        if v.pending != nil { return nil }
        return v.status ?? "Working"
    }

    func appear() {
        store.open(session)
        composer = view?.draft ?? ""
    }

    func disappear() { store.close(session, draft: composer) }

    func send() {
        guard canSend else { return }
        store.send(session, text: composer.trimmingCharacters(in: .whitespacesAndNewlines))
        composer = ""
    }

    func sendUnsent() {
        let text = unsent.joined(separator: "\n\n")
        guard !text.isEmpty else { return }
        store.send(session, text: text)
    }

    func stop() { store.stop(session) }
    func review() { reviewing = question }
    /// The sheet closed, answered or not. Closing it is never an answer.
    func reviewClosed() { reviewing = nil }
    func loadOlder() { store.older(session) }

    /// "anthropic/claude-sonnet-5-5" → "sonnet".
    static func shortModel(_ id: String) -> String {
        let name = id.split(separator: "/").last.map(String.init) ?? id
        let parts = name.split(separator: "-")
        if parts.first == "claude", parts.count > 1 { return String(parts[1]) }
        return name
    }
}

// MARK: Permission

@MainActor @Observable
final class PermissionModel {
    let store: RemoteStore
    let session: String
    let question: Question
    /// What this sheet reviewed, fixed when it opened. A tap answers only
    /// while the thread still asks exactly this.
    let key: ReviewKey
    /// An "always" or "session" option tapped once, waiting for its
    /// second tap (mobile design §3.5), and the attachment it was armed in.
    private(set) var armed: String?
    private var armedIn = -1
    private(set) var answered = false
    var error: String?

    init(store: RemoteStore, session: String, question: Question) {
        self.store = store
        self.session = session
        self.question = question
        key = ReviewKey(computer: store.selected ?? "", session: session, question: question.id,
                        toolCall: question.toolCallId)
    }

    var heading: String {
        let project = store.views[session]?.project ?? ""
        return project.isEmpty ? "Allow \(question.tool)?" : "Allow \(question.tool) in \(project)?"
    }

    /// The core's options in its order. A cut request shows only what may
    /// be picked for it (`reject_once`) and "Answer on the computer"; an
    /// option of a kind or scope this build does not know is shown, and
    /// cannot be picked.
    var options: [QOption] {
        question.inputTruncated ? question.options.filter { question.canSelect($0.id) } : question.options
    }

    func selectable(_ o: QOption) -> Bool { question.canSelect(o.id) }

    var truncatedNote: String? {
        question.inputTruncated ? "This request is too large to show here. Answer it on the computer, or say no." : nil
    }

    var command: String? { question.command.map(VisibleText.make) }

    /// Who answered, when it was not this phone.
    var resolvedElsewhere: String? {
        guard let r = store.resolutions[session], r.question == question.id, !answered else { return nil }
        return "Answered on \(r.by)"
    }

    /// The question is gone: answered here, elsewhere, or the turn ended.
    var closed: Bool { answered || store.views[session]?.pending?.id != question.id }

    static func needsConfirm(_ o: QOption) -> Bool {
        o.kind == .allowAlways || o.scope == .project || o.scope == .session || o.scope == .mode
    }

    /// Armed, and nothing reconnected or re-attached since.
    func isArmed(_ o: QOption) -> Bool { armed == o.id && armedIn == store.attachment }

    func title(_ o: QOption) -> String { isArmed(o) ? "Tap again: \(o.name)" : o.name }

    func asked(now: Date = Date()) -> String { "Asked \(Age.spoken(question.askedAt, now: now))" }

    /// Returns true once the answer was sent. Sends at most one answer.
    @discardableResult
    func tap(_ o: QOption) -> Bool {
        guard !answered else { return false }
        if let r = store.resolutions[session], r.question == key.question {
            error = "Already answered on \(r.by)."
            armed = nil
            return false
        }
        guard store.stillAsks(key) else {
            error = "This question changed. Close this and review it again."
            armed = nil
            return false
        }
        guard selectable(o) else {
            error = "Answer this one on the computer."
            return false
        }
        if Self.needsConfirm(o), !isArmed(o) {
            armed = o.id
            armedIn = store.attachment
            return false
        }
        answered = true
        do {
            try store.answer(session, question: key.question, option: o.id)
            return true
        } catch RemoteError.alreadyAnswered(let by) {
            error = "Already answered on \(by)."
        } catch RemoteError.notSelectable {
            error = "Answer this one on the computer."
        } catch {
            self.error = "This question is no longer open."
        }
        answered = false
        armed = nil
        return false
    }

    /// Swiping the sheet away is no answer: the question stays open.
    func dismissed() { armed = nil }
}

/// Control characters, bidi marks and zero-width characters made visible,
/// so a command reads as what will run (mobile design §3.5).
enum VisibleText {
    static func make(_ s: String) -> String {
        var out = ""
        for u in s.unicodeScalars {
            if hidden(u) { out += "⟨U+" + String(format: "%04X", u.value) + "⟩" } else { out.unicodeScalars.append(u) }
        }
        return out
    }

    static func hidden(_ u: Unicode.Scalar) -> Bool {
        switch u.value {
        case 0x0A: false
        case 0x00...0x1F, 0x7F...0x9F: true
        case 0x200B...0x200F, 0x202A...0x202E, 0x2060...0x2064, 0x2066...0x2069, 0x061C, 0xFEFF, 0x00AD: true
        default: false
        }
    }
}

// MARK: Pair

@MainActor @Observable
final class PairModel {
    let store: RemoteStore
    var address = ""
    var code = ""
    var name = "iPhone"
    var error: String?

    init(store: RemoteStore) { self.store = store }

    static let unavailable = "Pairing arrives after the security review."
    /// Pairing listens on the network and accepts a phone's commands, so it
    /// stays off until the review closes (mobile design §4).
    let canPair = false

    var codeValid: Bool { Self.parseCode(code) != nil }

    var codeHint: String {
        if code.isEmpty { return "16 characters, as the computer shows them" }
        let n = Self.clean(code).count
        return codeValid ? "Code looks right" : "\(n) of 16 characters"
    }

    func pair() {
        do {
            _ = try store.pair(.typed(address: address, code: code), name: name)
        } catch RemoteError.notAvailable(let reason) {
            error = reason
        } catch {
            self.error = "Pairing failed. Check the code and try again."
        }
    }

    /// Crockford base32: case and dashes ignored, O read as 0, I and L as 1.
    static func clean(_ s: String) -> String {
        String(s.uppercased().compactMap { c -> Character? in
            switch c {
            case "-", " ": nil
            case "O": "0"
            case "I", "L": "1"
            default: c
            }
        })
    }

    static func parseCode(_ s: String) -> String? {
        let c = clean(s)
        let alphabet = Set("0123456789ABCDEFGHJKMNPQRSTVWXYZ")
        guard c.count == 16, c.allSatisfy(alphabet.contains) else { return nil }
        return stride(from: 0, to: 16, by: 4).map { i in
            String(c[c.index(c.startIndex, offsetBy: i)..<c.index(c.startIndex, offsetBy: i + 4)])
        }.joined(separator: "-")
    }
}

// MARK: New task

@MainActor @Observable
final class NewTaskModel {
    let store: RemoteStore
    private(set) var projects: [Project] = []
    var project: Project?
    var text = ""
    var dictationNotice = false

    init(store: RemoteStore) {
        self.store = store
        projects = store.projects()
        project = projects.first
    }

    var computerName: String { store.computer?.name ?? "" }
    var canStart: Bool { project != nil && !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    /// Returns the new thread's session.
    func start() -> String? {
        guard canStart, let p = project else { return nil }
        return store.newTask(project: p.id, text: text.trimmingCharacters(in: .whitespacesAndNewlines))
    }
}

enum Dictation {
    static let title = "Dictation isn't available yet"
    static let message = "When it comes, it listens on this phone only and puts the text here for you to check. Nothing is sent by itself."
}
