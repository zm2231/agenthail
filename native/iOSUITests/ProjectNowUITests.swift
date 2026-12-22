import XCTest

@MainActor
final class ProjectNowUITests: XCTestCase {
    private func launch(_ scenario: String, theme: String = "dark") -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["--preview-session", "--preview-project", "-preview-now", scenario, "--preview-theme", theme]
        app.launch()
        XCTAssertTrue(now(app).waitForExistence(timeout: 15))
        return app
    }

    private func now(_ app: XCUIApplication) -> XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Now'")).firstMatch
    }

    func testTheLeadComesFirstThenNowThenWork() {
        let app = launch("single")
        XCTAssertTrue(app.staticTexts["Lead"].waitForExistence(timeout: 5))
        XCTAssertLessThan(top(app.staticTexts["Lead"]), top(now(app)), "the lead is the first card, whatever Now holds")
        let work = app.staticTexts["Work"]
        XCTAssertTrue(work.waitForExistence(timeout: 5))
        XCTAssertLessThan(top(now(app)), top(work), "Now comes before the work list")
        XCTAssertTrue(app.staticTexts["Now · 2"].exists)
        XCTAssertFalse(nowGroup(app, "main").exists, "one checkout needs no line over its rows")
        XCTAssertLessThan(top(app.buttons["project-session-computer::waiting"]), top(app.buttons["project-session-computer::idle"]))
    }

    func testTheLeadStaysFirstWithNothingInNow() {
        let app = launch("empty")
        XCTAssertTrue(app.staticTexts["Lead"].waitForExistence(timeout: 5))
        XCTAssertLessThan(top(app.staticTexts["Lead"]), top(now(app)))
        XCTAssertTrue(app.staticTexts["Nothing in the last day"].exists)
    }

    func testALongSleepingStatusStaysInsideTheLeadCard() {
        let app = launch("sleeping")
        let lead = app.buttons["project-lead"]
        XCTAssertTrue(lead.waitForExistence(timeout: 5))
        let screen = app.windows.firstMatch.frame
        for element in [lead, app.staticTexts["project-lead-status"], app.buttons["Open"], app.buttons["project-brief"]] {
            XCTAssertTrue(element.exists)
            XCTAssertGreaterThanOrEqual(element.frame.minX, screen.minX, "\(element.identifier) starts on screen")
            XCTAssertLessThanOrEqual(element.frame.maxX, screen.maxX, "\(element.identifier) ends on screen")
        }
        record(app, "sleeping lead")
    }

    private func record(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    private func top(_ element: XCUIElement) -> CGFloat { element.frame.minY }

    private func projectList(_ app: XCUIApplication) -> XCUIElement {
        app.collectionViews.containing(NSPredicate(format: "label BEGINSWITH 'Now'")).firstMatch
    }

    private func nowGroup(_ app: XCUIApplication, _ checkout: String) -> XCUIElement {
        app.staticTexts["project-now-group-computer::checkout-" + checkout]
    }

    func testSeveralCheckoutsGroupUnderCloseLinesAndSortByWhatNeedsThePerson() {
        let app = launch("multi")
        let line = nowGroup(app, "export")
        let title = app.buttons["project-session-computer::csv"].staticTexts["Add CSV export"]
        XCTAssertTrue(line.waitForExistence(timeout: 5))
        XCTAssertTrue(title.waitForExistence(timeout: 5))
        XCTAssertLessThan(title.frame.minY - line.frame.maxY, 22, "the line reads as the header of the rows under it")
        XCTAssertTrue(app.staticTexts["Now · 5"].exists)
        XCTAssertTrue(projectList(app).exists, "the project's list is on screen")
        XCTAssertFalse(projectList(app).staticTexts["Recent"].exists, "the project shows no Recent section")
        XCTAssertFalse(projectList(app).staticTexts["Running now · 3"].exists)
        let search = nowGroup(app, "search")
        let export = nowGroup(app, "export")
        let main = nowGroup(app, "main")
        XCTAssertEqual(search.label, "fix/search · modified")
        XCTAssertEqual(export.label, "feat/export")
        XCTAssertLessThan(top(search), top(export))
        XCTAssertLessThan(top(export), top(main))
        let waiting = app.buttons["project-session-computer::waiting"]
        let build = app.buttons["project-session-computer::build"]
        XCTAssertLessThan(top(search), top(waiting))
        XCTAssertLessThan(top(waiting), top(build), "waiting on you sorts above running")
        waiting.tapWhenReady()
        XCTAssertTrue(app.buttons["Session menu"].waitForExistence(timeout: 10), "a row opens its session")
    }

    func testShots() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["NOW_SHOTS"] == "1", "eight launches, too slow for every run")
        for scenario in ["multi", "single", "unreachable", "plain"] {
            for theme in ["dark", "light"] {
                let app = launch(scenario, theme: theme)
                sleep(1)
                record(app, "\(scenario)-\(theme)")
                app.terminate()
            }
        }
    }
}
