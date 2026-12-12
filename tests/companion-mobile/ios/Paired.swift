import XCTest

final class Paired: XCTestCase {
    @MainActor
    func testNativePair() throws {
        continueAfterFailure = false
        let app = XCUIApplication(bundleIdentifier: "org.opensimgear.companion")
        let handoff = URL(fileURLWithPath:#filePath).deletingLastPathComponent()
        func signal(_ name: String) throws {
            try Data().write(to: handoff.appendingPathComponent(name + ".flag"),options:.atomic)
        }
        func read(_ name: String) throws -> Data {
            let url = handoff.appendingPathComponent(name + ".flag")
            for _ in 0..<200 {
                if let data = try? Data(contentsOf: url) { return data }
                Thread.sleep(forTimeInterval: 0.1)
            }
            throw NSError(domain: name + " timed out", code:1)
        }
        func reveal(_ element: XCUIElement) {
            for _ in 0..<5 {
                let frame = element.frame
                if element.isHittable && app.frame.contains(frame) { return }
                if frame.midY > app.frame.midY { app.swipeUp() } else { app.swipeDown() }
            }
            XCTAssertTrue(element.isHittable)
        }
        func tap(_ name:String) {
            let el=app.buttons.matching(NSPredicate(format:"label CONTAINS %@", name)).firstMatch
            XCTAssertTrue(el.waitForExistence(timeout:12), name)
            expectation(for: NSPredicate(format:"isEnabled == true"), evaluatedWith: el)
            waitForExpectations(timeout: 8)
            reveal(el)
            el.tap()
        }
        app.launch()
        XCTAssertTrue(app.staticTexts["Disarmed"].waitForExistence(timeout:12))
        app.swipeUp()
        XCTAssertFalse(app.buttons["Forget host"].exists)
        let endpoint=app.textFields["Cockpit host"]
        XCTAssertTrue(endpoint.waitForExistence(timeout:10))
        XCTAssertFalse(app.buttons["Retry protected storage"].exists)
        try signal("ready")
        let offer=try JSONDecoder().decode([String:String].self, from:read("offer"))
        let code=app.textFields["Pairing code"]
        endpoint.tap()
        endpoint.typeText(try XCTUnwrap(offer["endpoint"]))
        code.tap()
        code.typeText(try XCTUnwrap(offer["code"]))
        if app.buttons["Done"].isHittable { app.buttons["Done"].tap() }
        tap("Pair with Cockpit")
        XCTAssertTrue(app.buttons["Refresh assignments"].waitForExistence(timeout:15))
        try signal("paired")
        _ = try read("assigned")
        tap("Refresh assignments")
        let connect=app.buttons["Connect"]
        let active = app.staticTexts["Remote panel active"]
        let offline = app.staticTexts["Offline view · Disarmed"]
        func connectAndStart() {
            expectation(for: NSPredicate(format:"isEnabled == true"), evaluatedWith: connect)
            waitForExpectations(timeout: 10)
            reveal(connect)
            connect.tap()
            tap("Start panel")
            XCTAssertTrue(active.waitForExistence(timeout: 10))
        }
        func waitDisarmed() {
            let state = app.staticTexts.matching(NSPredicate(format: "label ENDSWITH %@", "Disarmed")).firstMatch
            XCTAssertTrue(state.waitForExistence(timeout: 8))
            XCTAssertFalse(active.exists)
            XCTAssertFalse(app.buttons["probe: press"].exists)
        }
        func touch(_ phase: String) throws {
            try signal(phase + "-armed")
            _ = try read(phase + "-baseline")
            let button = app.buttons["probe: press"]
            XCTAssertTrue(button.isHittable)
            XCTAssertGreaterThan(button.frame.minX, 0, "Pairing left the first control clipped")
            button.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).press(forDuration: 0.15)
            try signal(phase + "-touch")
            _ = try read(phase + "-confirmed")
        }
        connectAndStart()
        try signal("active")
        _ = try read("observed")
        waitDisarmed()
        connectAndStart()
        try touch("transport")
        waitDisarmed()
        _ = try read("disconnected")
        tap("Disconnect")
        XCTAssertTrue(app.staticTexts["DISCONNECTED"].waitForExistence(timeout: 8))
        connectAndStart()
        try touch("rotation")
        XCUIDevice.shared.orientation = .landscapeLeft
        expectation(for: NSPredicate { _, _ in app.frame.width > app.frame.height }, evaluatedWith: app)
        waitForExpectations(timeout: 5)
        waitDisarmed()
        try signal("rotated")
        _ = try read("neutral")
        XCUIDevice.shared.orientation = .portrait
        expectation(for: NSPredicate { _, _ in app.frame.width < app.frame.height }, evaluatedWith: app)
        waitForExpectations(timeout: 5)
        waitDisarmed()
        connectAndStart()
        try touch("background")
        XCUIDevice.shared.press(.home)
        try signal("home")
        _ = try read("withdrawn")
        app.activate()
        waitDisarmed()
        app.terminate()
        app.launch()
        XCTAssertTrue(app.staticTexts["Disarmed"].waitForExistence(timeout:10))
        app.swipeUp()
        XCTAssertTrue(app.buttons["Forget host"].waitForExistence(timeout:10))
        tap("Open offline")
        XCTAssertTrue(offline.waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["probe: press"].exists)
        try signal("restored")
        _ = try read("stopped")
        connectAndStart()
        try signal("connected")
        _ = try read("revoked")
        waitDisarmed()
        tap("Forget host")
        XCTAssertTrue(endpoint.waitForExistence(timeout:8))
    }
}
