import XCTest
@testable import Axio

/// The phone reads the frames `crates/axio-protocol` writes. `Golden/
/// sessions.jsonl` is a copy of that crate's `fixtures/sessions.jsonl`
/// (from 7aba312, PR #267); the first test holds the copy to the crate's
/// file whenever the crate is in the checkout.
@MainActor
final class GoldenWireTests: XCTestCase {
    func testTheCopyIsTheCratesFixture() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let rust = root.appendingPathComponent("crates/axio-protocol/fixtures/sessions.jsonl")
        guard FileManager.default.fileExists(atPath: rust.path) else {
            throw XCTSkip("crates/axio-protocol is not in this checkout yet (PR #267); nothing to compare")
        }
        let copy = try XCTUnwrap(Bundle(for: TestBundle.self).url(forResource: "sessions", withExtension: "jsonl"))
        XCTAssertEqual(try Data(contentsOf: copy), try Data(contentsOf: rust),
                       "AxioTests/Golden/sessions.jsonl differs from the crate's: copy it again")
    }

    func testEveryFrameCarriesItsVersionAndWholeIds() throws {
        for n in 1...34 {
            let f = try Frame(JSON.parse(golden(n)))
            XCTAssertEqual(f.protocolVersion, 1, "line \(n)")
            if f.method == "session/update" {
                let su = try SessionUpdate(f)
                XCTAssertEqual(su.epoch, "6f1c9a2e4b7d8c01", "line \(n)")
            }
        }
        XCTAssertEqual(try Frame(JSON.parse(golden(4))).id, 3)
    }

    func testAttachReadsStateAndTheQuestionWhereRustPutsThem() throws {
        let a = try Attach(Frame(JSON.parse(golden(4))).result)
        XCTAssertEqual(a.session, loginThread)
        XCTAssertEqual(a.epoch, "6f1c9a2e4b7d8c01")
        XCTAssertEqual(a.seq, 4180)
        XCTAssertFalse(a.resumed)
        XCTAssertEqual(a.view.title, "fix the flaky login test")
        XCTAssertEqual(a.view.project, "app")
        XCTAssertTrue(a.view.running)
        XCTAssertEqual(a.view.usage, Usage(used: 81234, size: 200000))
        XCTAssertTrue(a.view.hasOlder)
        XCTAssertNil(a.view.elsewhere)
        XCTAssertEqual(a.updates.count, 3)
        let q = try XCTUnwrap(a.view.pending, "the pending question is untagged, at state._meta.axio.pending")
        XCTAssertEqual(q.id, loginQuestion)
        XCTAssertEqual(q.toolCallId, "call_12", "from the embedded toolCall")
        XCTAssertEqual(q.tool, "Bash")
        XCTAssertEqual(q.title, "Allow Bash: npm test -- login --repeat 20")
        XCTAssertEqual(q.command, "npm test -- login --repeat 20")
        XCTAssertEqual(q.cwd, "~/code/app")
        XCTAssertFalse(q.inputTruncated, "from _meta.axio.inputTruncated")
        XCTAssertEqual(q.askedAt, wireDate("2026-12-12T21:04:02Z"))
        XCTAssertEqual(q.options.map(\.kind), [.allowOnce, .allowAlways, .allowAlways, .rejectOnce])
        XCTAssertEqual(q.options.map(\.scope), [.once, .project, .session, .once])
    }

    func testAResumedAttachReadsItsEvents() throws {
        let a = try Attach(Frame(JSON.parse(golden(6))).result)
        XCTAssertTrue(a.resumed)
        XCTAssertEqual(a.seq, 4182)
        XCTAssertEqual(a.events.map { $0.seq }, [4181, 4182])
        XCTAssertEqual(a.events.map { $0.update }, [.agentChunk(text: "It races the "), .agentChunk(text: "session cookie.")])
    }

    func testALiveRequestCarriesItsToolCallAndItsSeqOnTheEnvelope() throws {
        let su = try SessionUpdate(Frame(JSON.parse(golden(9))))
        XCTAssertEqual(su.seq, 4183)
        guard case .permissionRequest(let q) = su.update else { return XCTFail("\(su.update)") }
        XCTAssertEqual(q.id, loginQuestion)
        XCTAssertEqual(q.toolCallId, "call_12")
        XCTAssertEqual(q.command, "npm test -- login --repeat 20")
        XCTAssertFalse(q.inputTruncated)
    }

    func testTheAxioKindsDecode() throws {
        func update(_ n: Int) throws -> Update { try SessionUpdate(Frame(JSON.parse(golden(n)))).update }
        XCTAssertEqual(try update(10), .thoughtChunk(text: "Checking the test."))
        XCTAssertEqual(try update(11), .status(state: "thinking", text: nil))
        XCTAssertEqual(try update(13), .usage(Usage(used: 81234, size: 200000)))
        XCTAssertEqual(try update(14), .notice("Session compacted"))
        XCTAssertEqual(try update(15), .modeUpdate("default"))
        XCTAssertEqual(try update(18), .permissionResolved(questionId: loginQuestion, optionId: "0", by: "Terminal"))
        XCTAssertEqual(try update(19), .turnEnd(stopReason: "end_turn", error: nil, unsteered: []))
        XCTAssertEqual(try update(23), .turnStart(turnId: "t-8"))
    }

    func testARowReadsItsMeta() throws {
        let list = try Frame(JSON.parse(golden(2))).result
        let row = try ThreadRow(wire: list["sessions"].array[0])
        XCTAssertEqual(row.state, .waiting)
        XCTAssertEqual(row.pending, 1)
        XCTAssertEqual(row.project, "app")
        let changed = try ThreadRow(wire: Frame(JSON.parse(golden(33))).params)
        XCTAssertEqual(changed.state, .idle)
        XCTAssertEqual(changed.pending, 0)
    }

    /// The demo replays its own fixtures; the golden frames go through the
    /// same path and leave the thread as the Rust frames say.
    func testTheGoldenFramesDriveTheDemo() throws {
        let (store, demo) = makeStore()
        let thread = ThreadModel(store: store, session: loginThread)
        thread.appear()
        let fixture = try XCTUnwrap(thread.question)
        let rust = try XCTUnwrap(Attach(Frame(JSON.parse(golden(4))).result).view.pending)
        XCTAssertEqual(fixture.id, rust.id)
        XCTAssertEqual(fixture.toolCallId, rust.toolCallId)
        XCTAssertEqual(fixture.options, rust.options)
        XCTAssertEqual(fixture.command, rust.command)

        for n in [9, 10, 11, 12, 13, 14, 15] { try demo.deliver(golden(n)) }
        XCTAssertEqual(thread.question?.id, loginQuestion)
        XCTAssertEqual(demo.cursor(loginThread)?.seq, 4189)

        try demo.deliver(golden(18))
        XCTAssertNil(thread.question)
        XCTAssertEqual(store.resolutions[loginThread]?.question, loginQuestion)
        XCTAssertEqual(store.resolutions[loginThread]?.by, "Terminal")
        try demo.deliver(golden(19))
        XCTAssertFalse(thread.running)
        try demo.deliver(golden(33))
        XCTAssertEqual(store.rows.first { $0.session == loginThread }?.state, .idle)
        XCTAssertEqual(demo.cursor(loginThread)?.seq, 4191)
        XCTAssertEqual(demo.rejected, [])
    }
}
