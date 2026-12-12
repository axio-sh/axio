import XCTest
@testable import Axio

final class WireTests: XCTestCase {
    private func fixture(_ name: String) throws -> String {
        let url = try XCTUnwrap(Bundle(for: DemoRemote.self).url(forResource: name, withExtension: "jsonl"), name)
        return try String(contentsOf: url, encoding: .utf8)
    }

    private static let threads = ["thread-1765497600000-4242", "thread-1765497700000-1717", "thread-1765490000000-0404",
                                  "thread-1765494000000-0303", "thread-1765411000000-0505"]

    /// The demo's fixtures are frames in the Rust shapes: each decodes with
    /// the same decoders the golden fixture passes.
    func testEveryFixtureFrameDecodes() throws {
        for line in try jsonLines(fixture("hello")) { XCTAssertEqual(try Frame(line).protocolVersion, 1) }
        for name in Self.threads {
            let lines = try jsonLines(fixture(name))
            XCTAssertNoThrow(try Attach(Frame(lines[0]).result), name)
            for line in lines.dropFirst() where line["_demo"].isNull {
                let f = try Frame(line)
                switch f.method {
                case "session/update": XCTAssertNoThrow(try SessionUpdate(f), "\(name): \(line)")
                case "_axio/sessions/changed": XCTAssertNoThrow(try ThreadRow(wire: f.params), "\(name): \(line)")
                default: XCTFail("\(name): unexpected \(String(describing: f.method))")
                }
            }
        }
    }

    func testHelloListsSessionsAndProjects() throws {
        let lines = try jsonLines(fixture("hello"))
        XCTAssertEqual(lines[0]["result"]["_meta"]["axio"]["host"]["id"].string, studioMac)
        XCTAssertEqual(lines[1]["result"]["sessions"].array.count, 5)
        XCTAssertEqual(lines[2]["result"]["projects"].array.map { $0["name"].string }, ["app", "axio", "site"])
    }

    // MARK: Integers at their declared widths

    func testIntegersKeepEveryDigit() throws {
        XCTAssertEqual(try JSON.parse("18446744073709551615").uint64, UInt64.max)
        XCTAssertEqual(try JSON.parse("9007199254740993").uint64, 9_007_199_254_740_993, "2^53 + 1 survives")
        XCTAssertEqual(try JSON.parse("4294967295").uint32, UInt32.max)
        XCTAssertEqual(try JSON.parse("0").uint64, 0)
    }

    func testValuesThatAreNotThatIntegerAreRefused() throws {
        for text in ["-1", "1.5", "1.0", "1e3", "18446744073709551616", #""5""#, "true", "null"] {
            XCTAssertNil(try JSON.parse(text).uint64, text)
        }
        XCTAssertNil(try JSON.parse("4294967296").uint32)
        for text in ["01", "1.", ".5", "+1", "0x10", "1e", "--1"] {
            XCTAssertThrowsError(try JSON.parse(text), "\(text) is not JSON")
        }
    }

    func testAFrameReadsSeqAsAU64() throws {
        let max = try Frame(JSON.parse(#"{"protocolVersion":1,"method":"session/update","epoch":"e","seq":18446744073709551615,"params":{}}"#))
        XCTAssertEqual(max.seq, UInt64.max)
        for seq in ["-1", "1.5", "1e3", #""4183""#, "18446744073709551616"] {
            let line = #"{"protocolVersion":1,"method":"session/update","epoch":"e","seq":\#(seq),"params":{}}"#
            XCTAssertThrowsError(try Frame(JSON.parse(line)), seq)
        }
        XCTAssertThrowsError(try Frame(JSON.parse(#"{"jsonrpc":"2.0","id":1,"result":{}}"#)), "protocolVersion is required")
        XCTAssertThrowsError(try Frame(JSON.parse(#"{"protocolVersion":-1,"id":1,"result":{}}"#)))
        XCTAssertThrowsError(try Frame(JSON.parse(#"{"protocolVersion":1,"id":1.5,"result":{}}"#)))
    }

    func testOtherWidthsAreChecked() throws {
        let row = #"{"sessionId":"s","cwd":"/work/demo","title":"t","updatedAt":"2026-12-12T21:04:11Z","_meta":{"axio":{"state":"idle","pending":4294967296}}}"#
        XCTAssertThrowsError(try ThreadRow(wire: JSON.parse(row)), "pending is a u32")
        let usage = #"{"sessionUpdate":"usage_update","used":1.5,"size":200000}"#
        XCTAssertThrowsError(try Update(JSON.parse(usage)))
        let big = #"{"sessionUpdate":"usage_update","used":18446744073709551615,"size":18446744073709551615}"#
        XCTAssertEqual(try Update(JSON.parse(big)), .usage(Usage(used: .max, size: .max)))
    }

    @MainActor
    func testTheDemoRefusesAFrameWithABadSeq() throws {
        let (store, demo) = makeStore()
        ThreadModel(store: store, session: loginThread).appear()
        let before = store.views[loginThread]
        try demo.deliver(#"{"jsonrpc":"2.0","protocolVersion":1,"method":"session/update","epoch":"6f1c9a2e4b7d8c01","seq":-1,"params":{"sessionId":"\#(loginThread)","update":{"sessionUpdate":"_axio/notice","text":"x"}}}"#)
        XCTAssertEqual(demo.rejected.count, 1)
        XCTAssertEqual(store.views[loginThread], before, "nothing changed")
        try demo.deliver(#"{"jsonrpc":"2.0","protocolVersion":1,"method":"session/update","epoch":"6f1c9a2e4b7d8c01","seq":18446744073709551615,"params":{"sessionId":"\#(loginThread)","update":{"sessionUpdate":"_axio/notice","text":"x"}}}"#)
        XCTAssertEqual(demo.cursor(loginThread)?.seq, UInt64.max)
        XCTAssertEqual(store.views[loginThread]?.items.last, .notice(text: "x"))
    }

    func testQuestionIdsAreSixteenHexDigits() throws {
        XCTAssertEqual(try Question.id("6a289cc5baf7b7a5"), "6a289cc5baf7b7a5")
        for bad in ["q-19", "6a289cc5baf7b7a", "6a289cc5baf7b7a5f", "6a289cc5baf7b7g5"] {
            XCTAssertThrowsError(try Question.id(bad), bad)
        }
    }

    // MARK: Updates

    func testUnknownUpdateKindIsKeptNotShown() throws {
        let j = try JSON.parse(#"{"sessionUpdate":"hologram","beams":3}"#)
        guard case .unknown(let kind, let raw) = try Update(j) else { return XCTFail("not kept as unknown") }
        XCTAssertEqual(kind, "hologram")
        XCTAssertEqual(raw["beams"].int, 3)
        var r = ThreadReducer(view: DemoRemote.emptyView("s"))
        let changed = r.apply(try Update(j))
        XCTAssertNil(changed)
        XCTAssertTrue(r.view.items.isEmpty)
    }

    func testTheOldUnprefixedKindsAreUnknown() throws {
        guard case .unknown = try Update(JSON.parse(#"{"sessionUpdate":"permission_request","questionId":"6a289cc5baf7b7a5"}"#)) else {
            return XCTFail("the protocol names it _axio/permission_request")
        }
    }

    func testUnknownFieldsDoNotBreakAKnownUpdate() throws {
        let j = try JSON.parse(#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi","lang":"en"},"future":true}"#)
        XCTAssertEqual(try Update(j), .agentChunk(text: "hi"))
    }

    func testChunksCoalesceIntoOneItem() {
        var r = ThreadReducer(view: DemoRemote.emptyView("s"))
        r.apply(.agentChunk(text: "It races "))
        let at = r.apply(.agentChunk(text: "the cookie."))
        XCTAssertEqual(at, 0)
        XCTAssertEqual(r.view.items, [.assistant(text: "It races the cookie.")])
        r.apply(.thoughtChunk(text: "hm"))
        r.apply(.agentChunk(text: "Next"))
        XCTAssertEqual(r.view.items.count, 3)
    }

    func testToolUpdatesReplaceTheirCard() throws {
        var r = ThreadReducer(view: DemoRemote.emptyView("s"))
        r.apply(try Update(JSON.parse(#"{"sessionUpdate":"tool_call","toolCallId":"t1","title":"npm test","kind":"execute","status":"pending","rawInput":{"command":"npm test"}}"#)))
        r.apply(try Update(JSON.parse(#"{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"ok"}}]}"#)))
        guard case .tool(let t) = r.view.items.first else { return XCTFail() }
        XCTAssertEqual(r.view.items.count, 1)
        XCTAssertEqual(t.status, .done)
        XCTAssertEqual(t.output, "ok")
    }

    func testTurnEndClosesTheQuestionAndSaysWhy() {
        var r = ThreadReducer(view: DemoRemote.emptyView("s"))
        r.apply(.turnStart(turnId: "t"))
        r.apply(.turnEnd(stopReason: "cancelled", error: nil, unsteered: []))
        XCTAssertFalse(r.view.running)
        XCTAssertEqual(r.view.items.last, .notice(text: "Stopped"))
    }

    func testPathsShowFromHome() {
        XCTAssertEqual(homeRelative("/Users/dev/code/app"), "~/code/app")
        XCTAssertEqual(homeRelative("/home/u/x"), "~/x")
        XCTAssertEqual(homeRelative("/work/demo"), "/work/demo")
    }
}
