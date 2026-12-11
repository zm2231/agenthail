import XCTest

@MainActor
final class LimitSwitchUITests: XCTestCase {
    func testAStoppedSessionOffersAnotherAccountOfItsProxy() {
        let app = XCUIApplication()
        app.launchArguments = ["--preview-session", "--preview-inspector", "--preview-limit-switch"]
        app.launch()
        let details = app.collectionViews.firstMatch
        XCTAssertTrue(details.waitForExistence(timeout: 10))
        let switchTo = app.buttons["Switch to team@example.com"]
        for _ in 0..<4 where !(switchTo.exists && switchTo.isHittable) { details.swipeUp() }
        XCTAssertTrue(switchTo.isHittable, "a stop with an offer shows the switch")
        XCTAssertTrue(app.buttons["Resume now"].exists)
        let offer = XCTAttachment(screenshot: app.screenshot())
        offer.name = "limit stop with a switch offer"
        offer.lifetime = .keepAlways
        add(offer)
    }
}
