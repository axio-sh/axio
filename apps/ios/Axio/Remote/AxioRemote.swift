import Foundation

// The Swift side of the UniFFI boundary in the mobile design, §1.6. The
// generated `Remote` from `crates/axio-remote-ffi` will conform to this
// protocol; until it lands, `DemoRemote` does in Debug builds. Names follow
// what UniFFI generates from the Rust (snake_case methods become camelCase,
// records become structs, enums keep their variants). The swap is more than
// a constructor: see "What comes next" in the README.

/// Called on a core thread, never the main thread's guarantee. The store
/// hops to the main actor itself.
protocol RemoteListener: AnyObject, Sendable {
    func onEvent(event: RemoteEvent)
}

protocol AxioRemote: AnyObject, Sendable {
    func computers() -> [Computer]
    /// `deviceKey` is the PKCS#8 device key from the Keychain.
    func connect(computer: String, deviceKey: Data)
    /// The app went to the background: close sockets.
    func pause()
    /// The app came to the foreground: reconnect and resume from cursors.
    func resume()
    func pair(offer: PairOffer, deviceName: String, deviceKey: Data) throws -> Computer
    func forget(computer: String)
    func threads(computer: String) -> [ThreadRow]
    /// Attaches if needed and returns the current view. Calling it again
    /// for an open thread returns the view without attaching twice; the
    /// store does that after `threadChanged`.
    func openThread(computer: String, session: String) -> ThreadView
    func closeThread(computer: String, session: String)
    func older(computer: String, session: String)
    /// Returns the clientMessageId.
    func send(computer: String, session: String, text: String, input: InputKind) -> String
    func answer(computer: String, session: String, question: String, option: String) throws
    func stop(computer: String, session: String)
    func projects(computer: String) -> [Project]
    /// Returns the new session id.
    func newTask(computer: String, project: String, text: String, input: InputKind) -> String
    func setDraft(computer: String, session: String, text: String)
}

enum RemoteEvent: Sendable, Equatable {
    case connection(computer: String, state: ConnState)
    case threadsChanged(computer: String)
    /// Re-read items from `fromItem` on.
    case threadChanged(computer: String, session: String, fromItem: UInt32)
    case question(computer: String, session: String, question: Question)
    case questionResolved(computer: String, session: String, question: String, by: String)
    case turnEnded(computer: String, session: String, stop: String, unsent: [String])
    case error(computer: String, message: String)
}

enum ConnState: Sendable, Equatable {
    case connecting
    case online
    case offline(retryInMs: UInt64)
    /// The computer presented a key other than the pinned one. The phone
    /// never re-pins by itself; the person pairs again.
    case identityChanged(saved: String, now: String)
}

enum PairOffer: Sendable, Equatable {
    case qr(uri: String)
    case typed(address: String, code: String)
}

enum InputKind: Sendable, Equatable {
    case keyboard
    case dictation
}

enum RemoteError: Error, Sendable, Equatable {
    case pairingFailed
    case alreadyAnswered(by: String)
    case unknownQuestion
    case notFound
    case notAvailable(reason: String)
    /// The option is not one the phone may pick for this question: a cut
    /// request allows only "No", and a kind or scope the phone does not
    /// know is never picked from here.
    case notSelectable
}

struct Computer: Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    var address: String
    /// The pinned key's fingerprint, grouped for reading.
    var fingerprint: String
    var state: ConnState
}

enum ThreadState: Sendable, Equatable {
    case idle
    case running
    /// A permission question is open.
    case waiting
    /// Another process holds the session; read only here.
    case elsewhere(by: String)
}

struct ThreadRow: Sendable, Equatable, Identifiable {
    var id: String { session }
    var session: String
    var title: String
    var project: String
    var state: ThreadState
    var pending: UInt32
    /// What the thread is doing or asking, one line.
    var preview: String
    var updatedAt: Date
}

struct Usage: Sendable, Equatable {
    var used: UInt64
    var size: UInt64
}

struct ThreadView: Sendable, Equatable {
    var session: String
    var title: String
    var project: String
    var cwd: String
    var mode: String
    var model: String
    var running: Bool
    var status: String?
    var usage: Usage?
    var items: [Item]
    var pending: Question?
    var hasOlder: Bool
    var elsewhere: String?
    var draft: String
}

enum Item: Sendable, Equatable {
    case user(text: String, from: String)
    case assistant(text: String)
    case thinking(text: String)
    case tool(ToolItem)
    case plan(entries: [PlanEntry])
    case notice(text: String)
    case compacted
}

enum ToolStatus: Sendable, Equatable {
    case pending
    case running
    case done
    case failed
}

struct ToolItem: Sendable, Equatable {
    var id: String
    /// ACP's tool kind: read, edit, execute, search, fetch, think, other.
    var kind: String
    var title: String
    var status: ToolStatus
    var commandLine: String?
    var output: String
    var diff: Diff?
}

struct Diff: Sendable, Equatable {
    var path: String
    var oldText: String
    var newText: String
}

struct PlanEntry: Sendable, Equatable {
    var content: String
    var status: String
}

enum OptionKind: Sendable, Equatable {
    case allowOnce
    case allowAlways
    case rejectOnce
    case rejectAlways
    /// A kind this build does not know: shown, never selectable.
    case unknown(String)
}

/// How far an option reaches, from the core's own list (§2.6).
enum OptionScope: Sendable, Equatable {
    case once
    case project
    case session
    case mode
    /// A scope this build does not know: shown, never selectable.
    case unknown(String)
}

struct QOption: Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    var kind: OptionKind
    var scope: OptionScope
}

struct Question: Sendable, Equatable, Identifiable {
    var id: String
    var toolCallId: String
    var title: String
    /// The tool's name as the core shows it: Bash, Edit, Write…
    var tool: String
    var command: String?
    var diff: Diff?
    var cwd: String
    var options: [QOption]
    var inputTruncated: Bool
    var askedAt: Date

    /// The Rust `Question::can_select` rule, plus one of the phone's own:
    /// a cut request allows only `reject_once`, and an option of a kind or
    /// scope this build does not know is never picked.
    func canSelect(_ optionId: String) -> Bool {
        guard let o = options.first(where: { $0.id == optionId }) else { return false }
        if case .unknown = o.kind { return false }
        if case .unknown = o.scope { return false }
        return !inputTruncated || o.kind == .rejectOnce
    }
}

struct Project: Sendable, Equatable, Identifiable {
    var id: String
    var name: String
    var path: String
    var lastUsedAt: Date
}
