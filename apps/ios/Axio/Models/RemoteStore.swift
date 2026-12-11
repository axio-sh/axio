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
    @ObservationIgnored private var openSessions: Set<String> = []

    init(make: (RemoteListener) -> any AxioRemote) {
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
        views[session] = remote.openThread(computer: c, session: session)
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
