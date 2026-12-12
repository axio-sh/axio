import XCTest
@testable import Axio

@MainActor
final class ThreadListModelTests: XCTestCase {
    func testNeedsYouComesFirstThenRunningThenTheRest() {
        let (store, _) = makeStore()
        let model = ThreadListModel(store: store)
        XCTAssertEqual(model.sections.map(\.title), ["Needs you", "Running", "Recent"])
        XCTAssertEqual(model.sections[0].rows.map(\.title), ["Fix the flaky login test"])
        XCTAssertEqual(model.sections[1].rows.map(\.title), ["Port the parser"])
        XCTAssertEqual(model.sections[2].rows.map(\.title), ["Dark mode tokens", "Release notes 0.15", "Bench budget for start-up"])
    }

    func testConnectsAndSaysSo() {
        let (store, _) = makeStore()
        let model = ThreadListModel(store: store)
        XCTAssertEqual(model.computerName, "studio-mac")
        XCTAssertEqual(model.connection, "online")
        XCTAssertFalse(model.identityChanged)
    }

    func testRowsAreReadStateBeforeAge() {
        let (store, _) = makeStore()
        let row = store.rows.first { $0.session == loginThread }!
        let label = ThreadListModel.spokenLabel(row, now: row.updatedAt.addingTimeInterval(120))
        XCTAssertEqual(label, "Fix the flaky login test, needs you, app, Allow Bash: npm test -- login --repeat 20, 2 minutes ago")
        let held = store.rows.first { $0.session == terminalThread }!
        XCTAssertEqual(ThreadListModel.stateWord(held.state), "In the terminal, read only")
    }

    func testAgesAreShort() {
        let now = Date()
        XCTAssertEqual(Age.short(now.addingTimeInterval(-20), now: now), "now")
        XCTAssertEqual(Age.short(now.addingTimeInterval(-130), now: now), "2m")
        XCTAssertEqual(Age.short(now.addingTimeInterval(-3 * 3600), now: now), "3h")
        XCTAssertEqual(Age.spoken(now.addingTimeInterval(-86400), now: now), "1 day ago")
    }

    func testAnsweringMovesTheRowOutOfNeedsYou() throws {
        let (store, demo) = makeStore()
        let thread = ThreadModel(store: store, session: loginThread)
        thread.appear()
        try store.answer(loginThread, question: loginQuestion, option: "0")
        demo.drain()
        let model = ThreadListModel(store: store)
        XCTAssertFalse(model.sections.contains { $0.title == "Needs you" })
        XCTAssertEqual(store.rows.first { $0.session == loginThread }?.state, .idle)
    }
}

@MainActor
final class ThreadModelTests: XCTestCase {
    func testOpeningBuildsTheThreadFromTheSnapshot() throws {
        let (store, _) = makeStore()
        let model = ThreadModel(store: store, session: loginThread)
        model.appear()
        let view = try XCTUnwrap(model.view)
        XCTAssertEqual(view.title, "Fix the flaky login test")
        XCTAssertEqual(model.subtitle, "app · default · sonnet · 41% context")
        XCTAssertEqual(view.items.count, 6)
        XCTAssertEqual(view.items[0], .user(text: "the login test fails 1 in 5 runs, find out why", from: "iPhone"))
        guard case .thinking = view.items[1], case .tool(let read) = view.items[2], case .tool(let run) = view.items[5] else {
            return XCTFail("items: \(view.items)")
        }
        XCTAssertEqual(read.status, .done)
        XCTAssertEqual(run.status, .pending)
        XCTAssertTrue(model.running)
        XCTAssertNil(model.status, "an open question replaces the working line")
        let q = try XCTUnwrap(model.question)
        XCTAssertEqual(q.id, loginQuestion)
        XCTAssertEqual(q.tool, "Bash")
        XCTAssertEqual(q.command, "npm test -- login --repeat 20")
        XCTAssertEqual(q.cwd, "~/code/app")
    }

    func testTextStreamsInAsItArrives() throws {
        let (store, demo) = makeStore()
        let model = ThreadModel(store: store, session: parserThread)
        model.appear()
        XCTAssertNil(model.view?.lastAssistant)
        XCTAssertEqual(model.status, "Working")
        var seen: [String] = []
        for _ in 0..<10 {
            demo.step()
            seen.append(model.view?.lastAssistant ?? "")
        }
        XCTAssertEqual(seen.first, "The tokenizer ")
        XCTAssertEqual(seen.last, "The tokenizer gives each token a span, so the parser no longer needs to count characters. I'll change `parse_expr` to take the token stream and keep the error positions from the spans.")
        XCTAssertEqual(seen, seen.sorted { $0.count < $1.count }, "text only grows")
        XCTAssertEqual(model.view?.items.count, 6, "chunks join one item")
    }

    func testAnEditQuestionArrivesWithItsDiff() throws {
        let (store, demo) = makeStore()
        let model = ThreadModel(store: store, session: parserThread)
        model.appear()
        demo.drain()
        let q = try XCTUnwrap(model.question)
        XCTAssertEqual(q.tool, "Edit")
        XCTAssertNil(q.command)
        XCTAssertEqual(q.diff?.path, "~/code/axio/src/parse.rs")
        XCTAssertEqual(q.options.map(\.scope), [.once, .mode, .once])
        XCTAssertEqual(store.rows.first { $0.session == parserThread }?.state, .waiting)
    }

    func testALiveQuestionIsAskedWhenItArrives() throws {
        // The app was launched ten minutes ago; the question comes now.
        var demo: DemoRemote!
        let store = RemoteStore { listener in
            demo = DemoRemote(listener: listener, pacing: .manual, now: Date().addingTimeInterval(-600))
            return demo
        }
        let model = ThreadModel(store: store, session: parserThread)
        model.appear()
        demo.drain()
        let q = try XCTUnwrap(model.question)
        XCTAssertLessThan(abs(q.askedAt.timeIntervalSinceNow), 5)
        let row = try XCTUnwrap(store.rows.first { $0.session == parserThread })
        XCTAssertLessThan(abs(row.updatedAt.timeIntervalSinceNow), 5)
    }

    func testAllowingLetsTheTurnFinish() throws {
        let (store, demo) = makeStore()
        let model = ThreadModel(store: store, session: loginThread)
        model.appear()
        try store.answer(loginThread, question: loginQuestion, option: "0")
        demo.drain()
        XCTAssertNil(model.question)
        XCTAssertFalse(model.running)
        XCTAssertEqual(model.view?.lastAssistant,
                       "3 of 20 runs failed, all on the same assertion: the cookie is read before the redirect finishes. The fix is to wait for the navigation before reading the jar.")
        guard case .tool(let run)? = model.view?.items.first(where: { if case .tool(let t) = $0 { t.id == "call_12" } else { false } }) else {
            return XCTFail()
        }
        XCTAssertEqual(run.status, .done)
        XCTAssertTrue(run.output.hasPrefix("17 passed, 3 failed"))
        XCTAssertEqual(demo.answers.map(\.option), ["0"])
    }

    func testRefusingEndsTheTurnWithoutRunning() throws {
        let (store, demo) = makeStore()
        let model = ThreadModel(store: store, session: loginThread)
        model.appear()
        try store.answer(loginThread, question: loginQuestion, option: "3")
        demo.drain()
        XCTAssertNil(model.question)
        XCTAssertTrue(model.view?.assistantText.contains("I won't run it.") ?? false)
        guard case .tool(let run)? = model.view?.items.first(where: { if case .tool(let t) = $0 { t.id == "call_12" } else { false } }) else {
            return XCTFail()
        }
        XCTAssertEqual(run.status, .failed)
    }

    func testStopEndsTheTurnAndWithdrawsTheQuestion() {
        let (store, demo) = makeStore()
        let model = ThreadModel(store: store, session: loginThread)
        model.appear()
        XCTAssertTrue(model.canStop)
        model.stop()
        demo.drain()
        XCTAssertFalse(model.running)
        XCTAssertNil(model.question)
        XCTAssertEqual(model.view?.items.last, .notice(text: "Stopped"))
        XCTAssertEqual(store.resolutions[loginThread]?.question, loginQuestion)
    }

    func testSendingWhileRunningAddsToTheTurn() {
        let (store, demo) = makeStore()
        let model = ThreadModel(store: store, session: parserThread)
        model.appear()
        XCTAssertEqual(model.placeholder, "Add to this turn…")
        XCTAssertFalse(model.canSend)
        model.composer = "  keep the old error type  "
        XCTAssertTrue(model.canSend)
        model.send()
        XCTAssertEqual(model.composer, "")
        demo.step()
        XCTAssertEqual(model.view?.items.last, .user(text: "keep the old error type", from: "iPhone"))
        XCTAssertTrue(model.running)
    }

    func testSendingWhenIdleRunsATurn() {
        let (store, demo) = makeStore()
        let model = ThreadModel(store: store, session: "1765494000000-0303")
        model.appear()
        XCTAssertEqual(model.placeholder, "Reply…")
        model.composer = "check the focus ring too"
        model.send()
        demo.drain()
        XCTAssertFalse(model.running)
        XCTAssertTrue(model.view?.lastAssistant?.hasPrefix("Demo data: this message went nowhere.") ?? false)
    }

    func testAThreadHeldByTheTerminalIsReadOnly() {
        let (store, _) = makeStore()
        let model = ThreadModel(store: store, session: terminalThread)
        model.appear()
        XCTAssertTrue(model.readOnly)
        model.composer = "hello"
        XCTAssertFalse(model.canSend)
        XCTAssertFalse(model.canStop)
        XCTAssertEqual(model.readOnlyNote, "This thread runs in the terminal. You can read it here; answer it there.")
    }

    func testTheDraftSurvivesLeavingTheThread() {
        let (store, _) = makeStore()
        let first = ThreadModel(store: store, session: loginThread)
        first.appear()
        first.composer = "half a thought"
        first.disappear()
        let again = ThreadModel(store: store, session: loginThread)
        again.appear()
        XCTAssertEqual(again.composer, "half a thought")
    }

    func testReviewOpensTheSheetOnlyForAnOpenQuestion() {
        let (store, _) = makeStore()
        let idle = ThreadModel(store: store, session: "1765411000000-0505")
        idle.appear()
        idle.review()
        XCTAssertNil(idle.reviewing)
        let asking = ThreadModel(store: store, session: loginThread)
        asking.appear()
        asking.review()
        XCTAssertEqual(asking.reviewing?.id, loginQuestion)
    }

    func testModelNamesAreShort() {
        XCTAssertEqual(ThreadModel.shortModel("anthropic/claude-sonnet-5-5"), "sonnet")
        XCTAssertEqual(ThreadModel.shortModel("openai/gpt-6"), "gpt-6")
    }
}

/// The demo is labelled, and a build without it has no computers at all.
@MainActor
final class DemoGateTests: XCTestCase {
    func testTheDemoStoreSaysItIsTheDemo() {
        let (store, _) = makeStore()
        XCTAssertTrue(store.isDemo)
    }

    func testWithoutTheDemoThereIsNoComputer() throws {
        let store = RemoteStore { _ in NoRemote() }
        XCTAssertFalse(store.isDemo)
        XCTAssertTrue(store.computers.isEmpty, "the app opens on add-a-computer")
        XCTAssertNil(store.selected)
        XCTAssertTrue(store.rows.isEmpty)
        XCTAssertTrue(store.projects().isEmpty)
        let pair = PairModel(store: store)
        pair.pair()
        XCTAssertEqual(pair.error, PairModel.unavailable)
    }
}
