import XCTest

// Requires a Debug simulator build and the disposable test library on localhost:38129.
// Uses "Trail Notes" (90 s) so iPhone journeys on Morning Walk are not disturbed.
final class CadenceWatchUITests: XCTestCase {
    override func setUp() { continueAfterFailure = false }

    @MainActor func testCloudDownloadPlayAndRelaunch() {
        var app = launch()
        let local = row(app, "watchBook"), cloud = row(app, "cloudBook")
        if local.waitForExistence(timeout: 5) {
            reveal(app, local)
            local.swipeLeft()
            app.buttons["Remove"].tap()
        }
        expect(cloud, 30, "Trail Notes in Cloud Library")
        reveal(app, cloud)
        shot(app, "cloud")
        cloud.tap()
        expect(local, 120, "Trail Notes downloaded to the Watch")
        shot(app, "on-watch")
        reveal(app, local)
        local.tap()
        let play = app.buttons["play"]
        expect(play, 10, "the Watch player")
        if play.value as? String == "Playing" { play.tap() }
        let start = seconds(app.staticTexts["watchTime"].label)
        play.tap()
        waitUntil("the Watch clock advances", 15) { seconds(app.staticTexts["watchTime"].label) >= start + 2 }
        shot(app, "playing")
        play.tap()
        waitUntil("Watch playback paused") { play.value as? String == "Paused" }
        let paused = seconds(app.staticTexts["watchTime"].label)
        app.buttons["Forward"].tap()
        XCTAssertEqual(seconds(app.staticTexts["watchTime"].label), paused + 15, accuracy: 1)
        app.terminate()
        app = launch()
        expect(row(app, "watchBook"), 10, "the download after relaunch")
        XCTAssertFalse(row(app, "cloudBook").exists, "Trail Notes returned to the cloud list")
        shot(app, "relaunched")
    }
}

@MainActor extension CadenceWatchUITests {
    func launch() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchEnvironment["CADENCE_SIMULATOR_PORT"] = "38129"
        app.launch()
        expect(app.buttons.matching(NSPredicate(format: "identifier IN {'watchBook', 'cloudBook'}")).firstMatch, 30, "books from the test library")
        XCTAssertFalse(app.staticTexts["Save your Access token in Cadence on iPhone first."].exists, "first launch was not configured")
        return app
    }
    func row(_ app: XCUIApplication, _ id: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "identifier == %@ AND label CONTAINS 'Trail Notes'", id)).firstMatch
    }
    func reveal(_ app: XCUIApplication, _ element: XCUIElement) {
        for _ in 0..<5 where !element.isHittable { app.swipeUp() }
    }
    func expect(_ element: XCUIElement, _ timeout: TimeInterval, _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        if !element.waitForExistence(timeout: timeout) {
            shot(XCUIApplication(), "missing \(what)")
            XCTFail("Timed out waiting for \(what)", file: file, line: line)
        }
    }
    func waitUntil(_ what: String, _ timeout: TimeInterval = 10, _ check: @escaping () -> Bool) {
        let done = expectation(for: NSPredicate { _, _ in check() }, evaluatedWith: nil)
        done.expectationDescription = what
        wait(for: [done], timeout: timeout)
    }
    func shot(_ app: XCUIApplication, _ name: String) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}

func seconds(_ label: String) -> Int {
    let clock = label.components(separatedBy: " · ").last!.trimmingCharacters(in: CharacterSet(charactersIn: "−- "))
    return clock.split(separator: ":").reduce(0) { $0 * 60 + (Int($1) ?? 0) }
}
