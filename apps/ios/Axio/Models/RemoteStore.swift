import Foundation
import Observation
import SwiftUI

/// The app's one source of truth: wraps an `AxioRemote` (the demo now, the
/// UniFFI `Remote` later) and turns its "what changed" events into state
/// the screens read (mobile design §1.7).
@MainActor @Observable
final class RemoteStore {
    @ObservationIgnored let remote: any AxioRemote
    private(set) var computers: [Computer] = []
    var selected: String?
    private(set) var rows: [ThreadRow] = []
    private(set) var views: [String: ThreadView] = [:]
    /// The last question resolved per session, and by whom.
    private(set) var resolutions: [String: (question: String, by: String)] = [:]
    /// Messages that came too late for their turn, per session.
    private(set) var unsent: [String: [String]] = [:]
    var lastError: String?
    /// Bumped on every connection change and every attach: a confirmation
    /// armed before one of them no longer counts.
    private(set) var attachment = 0
    /// The remote replays demo data; every screen that names a computer
    /// says so.
    let isDemo: Bool
    @ObservationIgnored private var openSessions: Set<String> = []

    init(demo: Bool = false, make: (RemoteListener) -> any AxioRemote) {
        isDemo = demo
        let listener = StoreListener()
        remote = make(listener)
        listener.store = self
        computers = remote.computers()
        selected = computers.first?.id
        for c in computers { remote.connect(computer: c.id, deviceKey: Data()) }
        refreshRows()
    }

    var computer: Computer? { computers.first { $0.id == selected } }

    func handle(_ event: RemoteEvent) {
        switch event {
        case .connection(let id, let state):
            attachment += 1
            if let i = computers.firstIndex(where: { $0.id == id }) { computers[i].state = state }
            if state == .online, id == selected { refreshRows() }
        case .threadsChanged(let id):
            if id == selected { refreshRows() }
        case .threadChanged(let id, let session, _):
            refresh(id, session)
        case .question(let id, let session, let q):
            refresh(id, session)
            if openSessions.contains(session) {
                announce("Axio asks: \(q.title). Review to answer.")
            }
        case .questionResolved(let id, let session, let q, let by):
            resolutions[session] = (q, by)
            refresh(id, session)
        case .turnEnded(let id, let session, let stop, let late):
            refresh(id, session)
            if !late.isEmpty { unsent[session] = late }
            if openSessions.contains(session) {
                announce(stop == "cancelled" ? "Stopped" : "Reply finished")
            }
        case .error(_, let message):
            lastError = message
        }
    }

    private func refresh(_ computer: String, _ session: String) {
        guard views[session] != nil else { return }
        views[session] = remote.openThread(computer: computer, session: session)
    }

    func refreshRows() {
        guard let c = selected else { rows = []; return }
        rows = remote.threads(computer: c)
    }

    // MARK: Actions

    func open(_ session: String) {
        guard let c = selected else { return }
        openSessions.insert(session)
        attachment += 1
        views[session] = remote.openThread(computer: c, session: session)
    }

    /// Whether the question a sheet reviewed is still the one open on the
    /// thread this phone shows: same computer, session, question and tool
    /// call.
    func stillAsks(_ key: ReviewKey) -> Bool {
        guard selected == key.computer, let q = views[key.session]?.pending else { return false }
        return q.id == key.question && q.toolCallId == key.toolCall
    }

    func close(_ session: String, draft: String) {
        guard let c = selected else { return }
        openSessions.remove(session)
        remote.setDraft(computer: c, session: session, text: draft)
        remote.closeThread(computer: c, session: session)
    }

    func send(_ session: String, text: String, input: InputKind = .keyboard) {
        guard let c = selected else { return }
        unsent[session] = nil
        _ = remote.send(computer: c, session: session, text: text, input: input)
    }

    func answer(_ session: String, question: String, option: String) throws {
        guard let c = selected else { return }
        try remote.answer(computer: c, session: session, question: question, option: option)
    }

    func stop(_ session: String) {
        guard let c = selected else { return }
        remote.stop(computer: c, session: session)
    }

    func older(_ session: String) {
        guard let c = selected else { return }
        remote.older(computer: c, session: session)
        refresh(c, session)
    }

    func projects() -> [Project] {
        guard let c = selected else { return [] }
        return remote.projects(computer: c)
    }

    func newTask(project: String, text: String) -> String? {
        guard let c = selected else { return nil }
        let session = remote.newTask(computer: c, project: project, text: text, input: .keyboard)
        refreshRows()
        return session
    }

    func pair(_ offer: PairOffer, name: String) throws -> Computer {
        let c = try remote.pair(offer: offer, deviceName: name, deviceKey: Data())
        computers = remote.computers()
        return c
    }

    func forget(_ id: String) {
        remote.forget(computer: id)
        computers = remote.computers()
        if selected == id { selected = computers.first?.id; refreshRows() }
    }

    func dismissUnsent(_ session: String) { unsent[session] = nil }

    func scene(active: Bool) {
        if active { remote.resume() } else { remote.pause() }
    }

    private func announce(_ text: String) {
        AccessibilityNotification.Announcement(text).post()
    }
}

/// The core calls back on its own thread; this hops to the main actor in
/// order. On the main thread already (a test stepping the demo), it
/// delivers at once, so tests stay synchronous.
final class StoreListener: RemoteListener, @unchecked Sendable {
    weak var store: RemoteStore?

    func onEvent(event: RemoteEvent) {
        if Thread.isMainThread {
            MainActor.assumeIsolated { store?.handle(event) }
        } else {
            DispatchQueue.main.async { [weak self] in
                MainActor.assumeIsolated { self?.store?.handle(event) }
            }
        }
    }
}

/// What a permission sheet reviewed, so an answer goes only to that.
struct ReviewKey: Equatable, Sendable {
    var computer: String
    var session: String
    var question: String
    var toolCall: String
}

/// What a Release build runs until the UniFFI core lands: no computers, so
/// the app opens on its empty, add-a-computer screen.
final class NoRemote: AxioRemote, Sendable {
    func computers() -> [Computer] { [] }
    func connect(computer: String, deviceKey: Data) {}
    func pause() {}
    func resume() {}
    func pair(offer: PairOffer, deviceName: String, deviceKey: Data) throws -> Computer {
        throw RemoteError.notAvailable(reason: "Pairing arrives after the security review.")
    }
    func forget(computer: String) {}
    func threads(computer: String) -> [ThreadRow] { [] }
    func openThread(computer: String, session: String) -> ThreadView {
        ThreadView(session: session, title: "", project: "", cwd: "", mode: "", model: "", running: false, status: nil,
                   usage: nil, items: [], pending: nil, hasOlder: false, elsewhere: nil, draft: "")
    }
    func closeThread(computer: String, session: String) {}
    func older(computer: String, session: String) {}
    func send(computer: String, session: String, text: String, input: InputKind) -> String { "" }
    func answer(computer: String, session: String, question: String, option: String) throws { throw RemoteError.notFound }
    func stop(computer: String, session: String) {}
    func projects(computer: String) -> [Project] { [] }
    func newTask(computer: String, project: String, text: String, input: InputKind) -> String { "" }
    func setDraft(computer: String, session: String, text: String) {}
}
