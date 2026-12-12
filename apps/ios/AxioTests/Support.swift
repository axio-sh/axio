import XCTest
@testable import Axio

/// A store over a demo that moves only when the test steps it. Events from
/// `step()` arrive on the main thread, so the store sees them at once.
@MainActor
func makeStore() -> (RemoteStore, DemoRemote) {
    var demo: DemoRemote!
    let store = RemoteStore(demo: true) { listener in
        demo = DemoRemote(listener: listener, pacing: .manual)
        return demo
    }
    demo.drain()
    return (store, demo)
}

let studioMac = "h_3f9a1c0e7b2d4a6f"
let buildBox = "h_91d277b00c4ee815"
let loginThread = "1765497600000-4242"
let parserThread = "1765497700000-1717"
let terminalThread = "1765490000000-0404"
/// The login thread's open question: the one in the Rust golden fixture.
let loginQuestion = "6a289cc5baf7b7a5"
let parserQuestion = "b3d81f0c29e4a657"

/// The Rust golden session fixture, line by line (1-based, as an editor
/// shows them). The checked-in copy; `GoldenWireTests` holds it to the
/// crate's file.
func golden(_ line: Int) throws -> String {
    let url = try XCTUnwrap(Bundle(for: TestBundle.self).url(forResource: "sessions", withExtension: "jsonl"))
    let lines = try String(contentsOf: url, encoding: .utf8).split(separator: "\n")
    return String(lines[line - 1])
}

final class TestBundle {}

/// A live permission request on the login thread, in the Rust shape, for
/// the checks a fixture does not hold.
func askFrame(question: String, truncated: Bool, options: String, seq: UInt64 = 5000) -> String {
    #"{"jsonrpc":"2.0","protocolVersion":1,"method":"session/update","epoch":"6f1c9a2e4b7d8c01","seq":\#(seq),"params":{"sessionId":"\#(loginThread)","update":{"sessionUpdate":"_axio/permission_request","questionId":"\#(question)","toolCall":{"toolCallId":"call_90","title":"Allow Bash: rm -rf build/","tool":"Bash","kind":"execute","status":"pending","rawInput":{"command":"rm -rf build/"}},"options":\#(options),"_meta":{"axio":{"inputTruncated":\#(truncated),"askedAt":"2026-12-12T21:06:30Z"}}}}}"#
}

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
