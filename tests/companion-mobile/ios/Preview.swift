import XCTest

final class Preview: XCTestCase {
    @MainActor
    func testNativePreview() throws {
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier: "org.opensimgear.companion")
        app.launch()
        let start = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Start local preview")).firstMatch
        XCTAssertTrue(start.waitForExistence(timeout: 20))
        XCTAssertTrue(app.staticTexts["Disarmed"].exists)
        start.tap()
        let active = app.staticTexts["Local preview running"]
        XCTAssertTrue(active.waitForExistence(timeout: 5))
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 10) || app.state == .runningBackgroundSuspended)
        app.activate()
        XCTAssertTrue(start.waitForExistence(timeout: 10))
        XCTAssertFalse(active.exists)
        start.tap()
        XCTAssertTrue(active.waitForExistence(timeout: 5))
        app.terminate()
        app.launch()
        XCTAssertTrue(start.waitForExistence(timeout: 15))
        XCTAssertFalse(active.exists)
        app.swipeUp()
        XCTAssertTrue(app.buttons["Pair with Cockpit"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["Retry protected storage"].exists)
    }
}
