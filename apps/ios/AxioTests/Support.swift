import XCTest
@testable import Axio

/// A store over a demo that moves only when the test steps it. Events from
/// `step()` arrive on the main thread, so the store sees them at once.
@MainActor
func makeStore() -> (RemoteStore, DemoRemote) {
    var demo: DemoRemote!
    let store = RemoteStore { listener in
        demo = DemoRemote(listener: listener, pacing: .manual)
        return demo
    }
    demo.drain()
    return (store, demo)
}

let loginThread = "1765497600000-4242"
let parserThread = "1765497700000-1717"
let terminalThread = "1765490000000-0404"

extension ThreadView {
    var assistantText: String {
        items.compactMap { if case .assistant(let t) = $0 { t } else { nil } }.joined(separator: "\n")
    }

    var lastAssistant: String? {
        items.last { if case .assistant = $0 { true } else { false } }.flatMap {
            if case .assistant(let t) = $0 { t } else { nil }
        }
    }
}
