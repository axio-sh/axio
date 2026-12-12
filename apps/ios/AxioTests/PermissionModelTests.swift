import XCTest
@testable import Axio

@MainActor
final class PermissionModelTests: XCTestCase {
    private func login() throws -> (RemoteStore, DemoRemote, PermissionModel) {
        let (store, demo) = makeStore()
        let thread = ThreadModel(store: store, session: loginThread)
        thread.appear()
        let q = try XCTUnwrap(thread.question)
        return (store, demo, PermissionModel(store: store, session: loginThread, question: q))
    }

    func testTheOptionsAreTheCoresInItsOrder() throws {
        let (_, _, model) = try login()
        XCTAssertEqual(model.heading, "Allow Bash in app?")
        XCTAssertEqual(model.options.map(\.id), ["0", "1", "2", "3"])
        XCTAssertEqual(model.options.map(\.name), [
            "Yes",
            "Yes, and don't ask again for Bash(npm test:*) in this project",
            "Yes, for the rest of this session",
            "No",
        ])
        XCTAssertEqual(model.options.map(\.kind), [.allowOnce, .allowAlways, .allowAlways, .rejectOnce])
    }

    func testYesAnswersAtOnce() throws {
        let (_, demo, model) = try login()
        XCTAssertTrue(model.tap(model.options[0]))
        XCTAssertTrue(model.answered)
        XCTAssertEqual(demo.answers.map(\.question), [loginQuestion])
    }

    func testOptionsThatKeepAllowingNeedASecondTap() throws {
        let (_, demo, model) = try login()
        let always = model.options[1]
        XCTAssertFalse(model.tap(always))
        XCTAssertEqual(model.title(always), "Tap again: Yes, and don't ask again for Bash(npm test:*) in this project")
        XCTAssertTrue(demo.answers.isEmpty, "one tap sends nothing")
        XCTAssertTrue(model.tap(always))
        XCTAssertEqual(demo.answers.map(\.option), ["1"])
    }

    func testTappingAnotherOptionMovesTheConfirmation() throws {
        let (_, demo, model) = try login()
        XCTAssertFalse(model.tap(model.options[1]))
        XCTAssertFalse(model.tap(model.options[2]))
        XCTAssertEqual(model.title(model.options[1]), model.options[1].name)
        XCTAssertTrue(demo.answers.isEmpty)
    }

    func testSwipingAwayIsNoAnswer() throws {
        let (store, demo, model) = try login()
        XCTAssertFalse(model.tap(model.options[1]))
        model.dismissed()
        demo.drain()
        XCTAssertTrue(demo.answers.isEmpty)
        XCTAssertEqual(store.views[loginThread]?.pending?.id, loginQuestion, "the question stays open")
        XCTAssertEqual(model.title(model.options[1]), model.options[1].name, "the half-confirmed tap is forgotten")
        XCTAssertFalse(model.closed)
    }

    func testAnAnswerFromAnotherScreenClosesTheSheetAndSaysWho() throws {
        let (store, demo) = makeStore()
        let thread = ThreadModel(store: store, session: parserThread)
        thread.appear()
        demo.drain()
        let model = PermissionModel(store: store, session: parserThread, question: try XCTUnwrap(thread.question))
        XCTAssertNil(model.resolvedElsewhere)
        demo.expireWaits()
        demo.step()
        XCTAssertEqual(model.resolvedElsewhere, "Answered on studio-mac")
        XCTAssertTrue(model.closed)
        XCTAssertFalse(model.tap(model.options[0]), "a late answer is refused")
        XCTAssertEqual(model.error, "Already answered on studio-mac.")
        XCTAssertTrue(demo.answers.isEmpty)
    }

    func testACutRequestOffersOnlyNoAndTheComputer() throws {
        let (store, _, full) = try login()
        var q = full.question
        q.inputTruncated = true
        let model = PermissionModel(store: store, session: loginThread, question: q)
        XCTAssertEqual(model.options.map(\.name), ["No"])
        XCTAssertNotNil(model.truncatedNote)
    }

    // MARK: An answer goes only to the question reviewed

    func testAnAnswerGoesOnlyToTheToolCallItReviewed() throws {
        let (store, demo, open) = try login()
        var other = open.question
        other.toolCallId = "call_99"
        let model = PermissionModel(store: store, session: loginThread, question: other)
        XCTAssertFalse(model.tap(model.options[0]))
        XCTAssertTrue(demo.answers.isEmpty, "the thread asks about call_12, not call_99")
        XCTAssertEqual(model.error, "This question changed. Close this and review it again.")
    }

    func testAnAnswerGoesOnlyToTheComputerItReviewed() throws {
        let (store, demo, model) = try login()
        XCTAssertEqual(model.key.computer, studioMac)
        store.selected = buildBox
        XCTAssertFalse(model.tap(model.options[0]))
        XCTAssertTrue(demo.answers.isEmpty)
        store.selected = studioMac
        XCTAssertTrue(model.tap(model.options[0]), "back on the computer it reviewed, it answers")
        XCTAssertEqual(demo.answers.map(\.question), [loginQuestion])
    }

    func testTheCoreRefusesAnAnswerForAnotherComputer() throws {
        let (_, demo, _) = try login()
        XCTAssertThrowsError(try demo.answer(computer: buildBox, session: loginThread, question: loginQuestion, option: "0")) {
            XCTAssertEqual($0 as? RemoteError, .notFound)
        }
        XCTAssertTrue(demo.answers.isEmpty)
    }

    func testAReconnectClearsTheArmedConfirmation() throws {
        let (store, demo, model) = try login()
        let always = model.options[1]
        XCTAssertFalse(model.tap(always))
        store.handle(.connection(computer: studioMac, state: .offline(retryInMs: 2000)))
        store.handle(.connection(computer: studioMac, state: .online))
        XCTAssertEqual(model.title(always), always.name, "the first tap no longer counts")
        XCTAssertFalse(model.tap(always), "so this tap arms again")
        XCTAssertTrue(demo.answers.isEmpty)
        XCTAssertTrue(model.tap(always))
        XCTAssertEqual(demo.answers.map(\.option), ["1"])
    }

    func testAttachingAgainClearsTheArmedConfirmation() throws {
        let (store, demo, model) = try login()
        let always = model.options[2]
        XCTAssertFalse(model.tap(always))
        store.open(loginThread)
        XCTAssertFalse(model.tap(always))
        XCTAssertTrue(demo.answers.isEmpty)
    }

    // MARK: At most one answer per question

    func testTwoAnswersBeforeAnyStepSendOne() throws {
        let (store, demo, _) = try login()
        try store.answer(loginThread, question: loginQuestion, option: "0")
        XCTAssertThrowsError(try store.answer(loginThread, question: loginQuestion, option: "3")) {
            XCTAssertEqual($0 as? RemoteError, .alreadyAnswered(by: "iPhone"))
        }
        XCTAssertEqual(demo.answers.map(\.option), ["0"])
        XCTAssertNil(demo.openThread(computer: studioMac, session: loginThread).pending, "taken at once")
    }

    func testAnswersRacingFromManyThreadsSendOne() throws {
        let (_, demo, _) = try login()
        Self.race(demo)
        XCTAssertEqual(demo.answers.count, 1)
    }

    /// Off the main actor, so the answers really run at once.
    nonisolated private static func race(_ demo: DemoRemote) {
        DispatchQueue.concurrentPerform(iterations: 16) { i in
            try? demo.answer(computer: studioMac, session: loginThread, question: loginQuestion, option: i % 2 == 0 ? "0" : "3")
        }
    }

    func testARepeatTapSendsOneAnswer() throws {
        let (_, demo, model) = try login()
        XCTAssertTrue(model.tap(model.options[0]))
        XCTAssertFalse(model.tap(model.options[0]))
        XCTAssertFalse(model.tap(model.options[3]))
        XCTAssertEqual(demo.answers.count, 1)
    }

    // MARK: What the phone may approve

    private static let cutOptions = #"[{"optionId":"0","name":"Yes","kind":"allow_once","_meta":{"axio":{"scope":"once"}}},{"optionId":"1","name":"Yes, and don't ask again","kind":"allow_always","_meta":{"axio":{"scope":"project"}}},{"optionId":"2","name":"No","kind":"reject_once","_meta":{"axio":{"scope":"once"}}},{"optionId":"3","name":"No, and don't ask again","kind":"reject_always","_meta":{"axio":{"scope":"project"}}}]"#

    private static let strangeOptions = #"[{"optionId":"0","name":"Yes","kind":"allow_once","_meta":{"axio":{"scope":"once"}}},{"optionId":"1","name":"Yes, from now on","kind":"allow_forever","_meta":{"axio":{"scope":"once"}}},{"optionId":"2","name":"Yes, everywhere","kind":"allow_always","_meta":{"axio":{"scope":"everywhere"}}},{"optionId":"3","name":"No","kind":"reject_once","_meta":{"axio":{"scope":"once"}}}]"#

    private func ask(_ options: String, truncated: Bool, id: String) throws -> (RemoteStore, DemoRemote, PermissionModel) {
        let (store, demo, _) = try login()
        try demo.deliver(askFrame(question: id, truncated: truncated, options: options))
        let q = try XCTUnwrap(store.views[loginThread]?.pending)
        XCTAssertEqual(q.id, id)
        return (store, demo, PermissionModel(store: store, session: loginThread, question: q))
    }

    func testACutRequestTakesOnlyRejectOnceAtTheCore() throws {
        let (store, demo, _) = try ask(Self.cutOptions, truncated: true, id: "c41d0e9b7a2f5863")
        for option in ["0", "1", "3"] {
            XCTAssertThrowsError(try store.answer(loginThread, question: "c41d0e9b7a2f5863", option: option), option) {
                XCTAssertEqual($0 as? RemoteError, .notSelectable)
            }
        }
        XCTAssertTrue(demo.answers.isEmpty)
        try store.answer(loginThread, question: "c41d0e9b7a2f5863", option: "2")
        XCTAssertEqual(demo.answers.map(\.option), ["2"])
    }

    func testACutRequestOffersOnlyNoAndRefusesTheRest() throws {
        let (_, demo, model) = try ask(Self.cutOptions, truncated: true, id: "c41d0e9b7a2f5863")
        XCTAssertEqual(model.options.map(\.name), ["No"], "not even \"No, and don't ask again\"")
        let all = model.question.options
        for o in [all[0], all[1], all[1], all[3], all[3]] { XCTAssertFalse(model.tap(o), o.name) }
        XCTAssertTrue(demo.answers.isEmpty)
    }

    func testAnUnknownKindOrScopeIsShownButNotSelectable() throws {
        let (store, demo, model) = try ask(Self.strangeOptions, truncated: false, id: "9e57b1a04c3d2f68")
        XCTAssertEqual(model.options.map(\.id), ["0", "1", "2", "3"], "every option is shown")
        XCTAssertEqual(model.options.map(\.kind), [.allowOnce, .unknown("allow_forever"), .allowAlways, .rejectOnce])
        XCTAssertEqual(model.options[2].scope, .unknown("everywhere"))
        XCTAssertEqual(model.options.map(model.selectable), [true, false, false, true])
        for o in [model.options[1], model.options[1], model.options[2], model.options[2]] { XCTAssertFalse(model.tap(o)) }
        for option in ["1", "2"] {
            XCTAssertThrowsError(try store.answer(loginThread, question: "9e57b1a04c3d2f68", option: option)) {
                XCTAssertEqual($0 as? RemoteError, .notSelectable)
            }
        }
        XCTAssertTrue(demo.answers.isEmpty)
    }

    func testHiddenCharactersAreShown() {
        XCTAssertEqual(VisibleText.make("rm -rf ./\u{202E}gpj.exe"), "rm -rf ./⟨U+202E⟩gpj.exe")
        XCTAssertEqual(VisibleText.make("a\u{200B}b\tc"), "a⟨U+200B⟩b⟨U+0009⟩c")
        XCTAssertEqual(VisibleText.make("echo \u{1B}[2J"), "echo ⟨U+001B⟩[2J")
        XCTAssertEqual(VisibleText.make("one\ntwo"), "one\ntwo")
    }
}

@MainActor
final class PairModelTests: XCTestCase {
    func testPairingIsVisibleButWaitsForTheReview() {
        let (store, _) = makeStore()
        let model = PairModel(store: store)
        XCTAssertFalse(model.canPair)
        XCTAssertEqual(PairModel.unavailable, "Pairing arrives after the security review.")
        model.address = "studio-mac.example-tailnet.ts.net:7717"
        model.code = "7K3M-Q9TD-XW4P-HB2R"
        model.pair()
        XCTAssertEqual(model.error, "Pairing arrives after the security review.")
        XCTAssertEqual(store.computers.count, 2, "nothing was added")
    }

    func testCodesReadTheWayTheComputerWritesThem() {
        XCTAssertEqual(PairModel.parseCode("7k3m-q9td-xw4p-hb2r"), "7K3M-Q9TD-XW4P-HB2R")
        XCTAssertEqual(PairModel.parseCode("7K3M Q9TD XW4P HB2O"), "7K3M-Q9TD-XW4P-HB20")
        XCTAssertEqual(PairModel.parseCode("iLoo-0000-0000-0000"), "1100-0000-0000-0000")
        XCTAssertNil(PairModel.parseCode("7K3M-Q9TD-XW4P"))
        XCTAssertNil(PairModel.parseCode("7K3M-Q9TD-XW4P-HB2U"), "U is not in the alphabet")
    }

    func testTheHintCountsCharacters() {
        let (store, _) = makeStore()
        let model = PairModel(store: store)
        model.code = "7K3M-Q9"
        XCTAssertEqual(model.codeHint, "6 of 16 characters")
        model.code = "7K3M-Q9TD-XW4P-HB2R"
        XCTAssertEqual(model.codeHint, "Code looks right")
    }

    func testAChangedKeyIsShownWithBothFingerprints() {
        let (store, _) = makeStore()
        let box = store.computers.first { $0.name == "build-box" }
        XCTAssertEqual(box?.state, .identityChanged(saved: "5B08 E2C1 94AF 3D70", now: "91D2 77B0 0C4E E815"))
        store.selected = box?.id
        XCTAssertTrue(ThreadListModel(store: store).identityChanged)
        XCTAssertEqual(IdentityChangedView.spell("5B08 E2C1"), "5 B 0 8 E 2 C 1")
    }
}

@MainActor
final class NewTaskModelTests: XCTestCase {
    func testProjectsComeFromTheComputerMostRecentFirst() {
        let (store, _) = makeStore()
        let model = NewTaskModel(store: store)
        XCTAssertEqual(model.projects.map(\.name), ["axio", "app", "site"])
        XCTAssertEqual(model.project?.name, "axio")
        XCTAssertEqual(model.computerName, "studio-mac")
    }

    func testStartNeedsAProjectAndText() {
        let (store, _) = makeStore()
        let model = NewTaskModel(store: store)
        XCTAssertFalse(model.canStart)
        model.text = "   "
        XCTAssertFalse(model.canStart)
        model.text = "run the login test twenty times"
        XCTAssertTrue(model.canStart)
        model.project = nil
        XCTAssertFalse(model.canStart)
        XCTAssertNil(model.start())
    }

    func testStartingOpensANewRunningThread() throws {
        let (store, demo) = makeStore()
        let model = NewTaskModel(store: store)
        model.project = model.projects.first { $0.name == "app" }
        model.text = "run the login test twenty times and tell me which assertion fails"
        let session = try XCTUnwrap(model.start())
        let row = try XCTUnwrap(store.rows.first { $0.session == session })
        XCTAssertEqual(row.title, "Run the login test twenty times and tell me whi…")
        XCTAssertEqual(row.project, "app")
        XCTAssertEqual(row.state, .running)
        let thread = ThreadModel(store: store, session: session)
        thread.appear()
        demo.drain()
        XCTAssertEqual(thread.view?.items.first, .user(text: model.text, from: "iPhone"))
        XCTAssertTrue(thread.view?.lastAssistant?.hasPrefix("Demo data: nothing ran.") ?? false)
        XCTAssertEqual(store.rows.first { $0.session == session }?.state, .idle)
    }

    func testDictationSaysItIsNotAvailable() {
        XCTAssertEqual(Dictation.title, "Dictation isn't available yet")
    }
}
