import XCTest
@testable import Axio

final class WireTests: XCTestCase {
    private func fixture(_ name: String) throws -> String {
        let url = try XCTUnwrap(Bundle(for: DemoRemote.self).url(forResource: name, withExtension: "jsonl"), name)
        return try String(contentsOf: url, encoding: .utf8)
    }

    func testEveryFixtureLineIsJSON() throws {
        for name in ["hello", "thread-\(loginThread)", "thread-\(parserThread)", "thread-\(terminalThread)",
                     "thread-1765494000000-0303", "thread-1765411000000-0505"] {
            XCTAssertFalse(try jsonLines(fixture(name)).isEmpty, name)
        }
    }

    func testHelloListsSessionsAndProjects() throws {
        let lines = try jsonLines(fixture("hello"))
        XCTAssertEqual(lines[0]["result"]["protocolVersion"].int, 1)
        XCTAssertEqual(lines[1]["result"]["sessions"].array.count, 5)
        XCTAssertEqual(lines[2]["result"]["projects"].array.map { $0["name"].string }, ["app", "axio", "site"])
    }

    func testUnknownUpdateKindIsKeptNotShown() throws {
        let j = try JSON.parse(#"{"sessionUpdate":"hologram","beams":3}"#)
        guard case .unknown(let kind, let raw) = Update(j) else { return XCTFail("not kept as unknown") }
        XCTAssertEqual(kind, "hologram")
        XCTAssertEqual(raw["beams"].int, 3)
        var r = ThreadReducer(view: DemoRemote.emptyView("s"))
        let changed = r.apply(Update(j))
        XCTAssertNil(changed)
        XCTAssertTrue(r.view.items.isEmpty)
    }

    func testUnknownFieldsDoNotBreakAKnownUpdate() throws {
        let j = try JSON.parse(#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi","lang":"en"},"future":true}"#)
        XCTAssertEqual(Update(j), .agentChunk(text: "hi"))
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
        r.apply(Update(try JSON.parse(#"{"sessionUpdate":"tool_call","toolCallId":"t1","title":"npm test","kind":"execute","status":"pending","rawInput":{"command":"npm test"}}"#)))
        r.apply(Update(try JSON.parse(#"{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"ok"}}]}"#)))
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
        XCTAssertEqual(homeRelative("/Users/me/code/app"), "~/code/app")
        XCTAssertEqual(homeRelative("/home/me/x"), "~/x")
        XCTAssertEqual(homeRelative("/opt/x"), "/opt/x")
    }
}
