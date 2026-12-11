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
        XCTAssertEqual(demo.answers.map(\.question), ["q-19"])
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
        XCTAssertEqual(store.views[loginThread]?.pending?.id, "q-19", "the question stays open")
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
