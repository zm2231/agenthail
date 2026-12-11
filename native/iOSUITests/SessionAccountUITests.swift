import XCTest

@MainActor
final class SessionAccountUITests: XCTestCase {
    func testTheInspectorPicksASessionsProxyAccount() {
        let app = XCUIApplication()
        app.launchArguments = ["--preview-session", "--preview-inspector", "--preview-session-account"]
        app.launch()
        let details = app.collectionViews.firstMatch
        XCTAssertTrue(details.waitForExistence(timeout: 10))
        let account = app.buttons["session-account"]
        for _ in 0..<4 where !(account.exists && account.isHittable) { details.swipeUp() }
        XCTAssertTrue(account.isHittable, "a proxied session shows its account")
        XCTAssertTrue(account.label.contains("team@example.com (project)"), "the account says it follows the project: \(account.label)")
        attach(app, "account from the project")

        account.tap()
        XCTAssertTrue(app.buttons["Automatic"].waitForExistence(timeout: 5), "the picker offers Automatic")
        XCTAssertTrue(app.buttons["Project default (team@example.com)"].exists, "the picker offers the project default")
        XCTAssertTrue(app.buttons["team@example.com · has room"].exists, "an account shows its room")
        let spare = app.buttons["spare@example.com · no room"]
        XCTAssertTrue(spare.exists, "a full account says so")
        attach(app, "account picker")
        spare.tap()

        let pinned = NSPredicate(format: "label CONTAINS %@", "spare@example.com (this session)")
        expectation(for: pinned, evaluatedWith: account)
        waitForExpectations(timeout: 10)
        attach(app, "account pinned to this session")
    }

    private func attach(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }
}
