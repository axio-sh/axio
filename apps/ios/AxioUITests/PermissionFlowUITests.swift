import XCTest

/// Opens a thread that is waiting for an answer and answers it, through the
/// app as a person would, against the demo data.
@MainActor
final class PermissionFlowUITests: XCTestCase {
    override func setUp() async throws {
        continueAfterFailure = false
    }

    private func launch() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-uitest"]
        app.launch()
        return app
    }

    private func openLoginThread(_ app: XCUIApplication) {
        let row = app.descendants(matching: .any)["thread-1765497600000-4242"]
        XCTAssertTrue(row.waitForExistence(timeout: 10), "the thread list shows the waiting thread")
        row.tap()
    }

    func testOpenAThreadAndAnswerItsPermission() {
        let app = launch()
        openLoginThread(app)

        let review = app.buttons["review"]
        XCTAssertTrue(review.waitForExistence(timeout: 10), "the ask card is shown")
        review.tap()

        let yes = app.buttons["option-0"]
        XCTAssertTrue(yes.waitForExistence(timeout: 5), "the sheet offers the core's options")
        XCTAssertTrue(app.buttons["option-3"].exists, "No is offered too")
        yes.tap()

        XCTAssertTrue(yes.waitForNonExistence(timeout: 5), "the sheet closes once answered")
        XCTAssertTrue(review.waitForNonExistence(timeout: 10), "the question is withdrawn")
        let reply = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "wait for the navigation")).firstMatch
        XCTAssertTrue(reply.waitForExistence(timeout: 15), "the turn carries on and streams its reply")
    }

    func testAnAnswerFromTheComputerClosesTheSheetSayingWho() {
        let app = launch()
        let row = app.descendants(matching: .any)["thread-1765497700000-1717"]
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        row.tap()

        let review = app.buttons["review"]
        XCTAssertTrue(review.waitForExistence(timeout: 10), "the edit question arrives")
        review.tap()
        XCTAssertTrue(app.buttons["option-0"].waitForExistence(timeout: 5))

        // Nobody answers on the phone; the computer does.
        let said = app.descendants(matching: .any)["resolved-elsewhere"]
        XCTAssertTrue(said.waitForExistence(timeout: 20), "the sheet says who answered")
        XCTAssertTrue(said.label.contains("studio-mac"), said.label)
        XCTAssertTrue(said.waitForNonExistence(timeout: 10), "then it closes")
        XCTAssertFalse(review.exists, "and nothing is left to answer")
    }

    func testSwipingTheSheetAwayLeavesTheQuestionOpen() {
        let app = launch()
        openLoginThread(app)

        let review = app.buttons["review"]
        XCTAssertTrue(review.waitForExistence(timeout: 10))
        review.tap()
        let yes = app.buttons["option-0"]
        XCTAssertTrue(yes.waitForExistence(timeout: 5))

        let heading = app.staticTexts["Allow Bash in app?"]
        XCTAssertTrue(heading.exists)
        // Drag the sheet down by its content, as a person swipes it away.
        heading.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            .press(forDuration: 0.1, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.99)))

        XCTAssertTrue(yes.waitForNonExistence(timeout: 5), "the sheet is gone")
        XCTAssertTrue(review.waitForExistence(timeout: 5), "and the question is still waiting")
    }

    func testTheDemoIsLabelledWhereverAComputerIsShown() {
        let app = launch()
        let header = app.descendants(matching: .any)["computer-header"]
        XCTAssertTrue(header.waitForExistence(timeout: 10))
        XCTAssertTrue(header.label.contains("demo data"), header.label)

        app.buttons["computers"].tap()
        let row = app.buttons["computer-studio-mac"]
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        XCTAssertTrue(row.label.contains("demo data"), row.label)
    }

    func testAToolCardShowsWhetherItOpens() {
        let app = launch()
        openLoginThread(app)

        // The command waiting for an answer has no output yet: its header is
        // text, not a button that does nothing.
        let waiting = app.descendants(matching: .any)["tool-call_12"]
        XCTAssertTrue(waiting.waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["tool-call_12"].exists)

        let search = app.buttons["tool-toolu_02"]
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        XCTAssertEqual(search.value as? String, "Collapsed")
        search.tap()
        let open = expectation(for: NSPredicate(format: "value == %@", "Expanded"), evaluatedWith: search)
        wait(for: [open], timeout: 5)
    }
}
