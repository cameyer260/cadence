import XCTest

// Requires a Debug simulator build and the disposable test library on localhost:38129:
// "Morning Walk" (Markdown, 98 s, chapters Departure and Return), "Lantern Notes" (EPUB),
// "Field Report" (PDF) and "Trail Notes" (TXT), 90 s each. Each test sets up its own state.
final class CadenceUITests: XCTestCase {
    private var firstLaunch = true
    override func setUp() { continueAfterFailure = false }

    @MainActor func testDownloadRemoveAndDownloadAgain() {
        let app = launch()
        details(app, "Morning Walk")
        if app.buttons["Listen"].exists {
            app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Remove download'")).firstMatch.tap()
        }
        expect(app.buttons["Download book"], 20, "the cloud copy")
        app.buttons["Download book"].tap()
        expect(app.buttons["Listen"], 120, "a finished whole-book download")
        for chapter in ["Departure", "Return"] {
            expect(app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", chapter)).firstMatch, 5, "chapter \(chapter)")
        }
        shot(app, "details-downloaded")
        app.swipeDown(velocity: .fast)
        expect(card(app, "Morning Walk", "Downloaded"), 10, "the downloaded mark in the library")
        shot(app, "library")
    }

    @MainActor func testPlayPauseSeekAndSkip() {
        let app = launch()
        listen(app, "Morning Walk")
        pause(app)
        XCTAssertEqual(time(app, "elapsed") + time(app, "remaining"), 98, accuracy: 1)
        // iOS 27's wider slider thumb offsets normalized drag targets by ~7-8%; verify seeking both ways.
        app.sliders["position"].adjust(toNormalizedSliderPosition: 0.2)
        let early = time(app, "elapsed")
        XCTAssertLessThan(early, 35, "seeking backward did not move near the start")
        app.sliders["position"].adjust(toNormalizedSliderPosition: 0.5)
        XCTAssertEqual(time(app, "elapsed"), 49, accuracy: 10)
        XCTAssertGreaterThan(time(app, "elapsed"), early + 15, "seeking forward did not advance the playhead")
        let start = time(app, "elapsed")
        app.buttons["play"].tap()
        expect(app.buttons.matching(NSPredicate(format: "identifier == 'play' AND value == 'Playing'")).firstMatch, 10, "playback")
        waitUntil("the clock advances") { self.time(app, "elapsed") >= start + 2 }
        shot(app, "playing")
        pause(app)
        let paused = time(app, "elapsed")
        Thread.sleep(forTimeInterval: 2)
        XCTAssertEqual(time(app, "elapsed"), paused, "paused playback moved")
        app.buttons["Forward"].tap()
        XCTAssertEqual(time(app, "elapsed"), paused + 15, accuracy: 1)
        app.buttons["Back"].tap()
        XCTAssertEqual(time(app, "elapsed"), paused, accuracy: 1)
    }

    @MainActor func testChapterSentenceSurvivesReadingSwitch() {
        let app = launch()
        listen(app, "Morning Walk")
        pause(app)
        app.buttons["Contents"].tap()
        app.segmentedControls.buttons["Chapters"].tap()
        app.collectionViews.buttons["Return"].tap()
        expect(app.staticTexts["Morning Walk · Return"], 10, "chapter Return in the player")
        let line = app.buttons.matching(NSPredicate(format: "identifier == 'sentence' AND label CONTAINS 'The boats rose.'")).firstMatch
        expect(line, 10, "the Return sentence")
        line.tap()
        XCTAssertTrue(line.isSelected, "tapped sentence is not active")
        let saved = time(app, "elapsed")
        mode(app, reading: true)
        let text = app.webViews.staticTexts.matching(NSPredicate(format: "label CONTAINS 'The boats rose.'")).firstMatch
        expect(text, 20, "the active sentence in the Markdown reader")
        XCTAssertTrue(app.windows.firstMatch.frame.intersects(text.frame), "reader opened away from the active sentence")
        Thread.sleep(forTimeInterval: 2)
        shot(app, "reading-return")
        mode(app, reading: false)
        XCTAssertEqual(time(app, "elapsed"), saved, "opening the reader moved the position")
        XCTAssertTrue(selected(app).contains("The boats rose."), "the active sentence changed")
    }

    @MainActor func testEveryFormatOpensForReadingWithoutMoving() {
        let app = launch()
        for title in ["Morning Walk", "Lantern Notes", "Field Report", "Trail Notes"] {
            listen(app, title)
            pause(app)
            app.sliders["position"].adjust(toNormalizedSliderPosition: title == "Lantern Notes" ? 0.58 : 0.5)
            let saved = time(app, "elapsed"), sentence = selected(app)
            mode(app, reading: true)
            if title == "Field Report" {
                expect(app.staticTexts["pdfPage"], 20, "the PDF page indicator")
                waitUntil("the middle page of the three-page PDF") { app.staticTexts["pdfPage"].label == "2/3" }
            } else {
                expect(app.webViews.firstMatch, 20, "the \(title) reader")
            }
            if title == "Lantern Notes" {
                // Leave a margin around the chapter boundary for slider rounding.
                let tides = app.webViews.descendants(matching: .any).matching(NSPredicate(format: "label == 'Tides'")).firstMatch
                expect(tides, 20, "the Tides EPUB section")
                XCTAssertTrue(app.windows.firstMatch.frame.intersects(tides.frame))
            }
            if ["Morning Walk", "Trail Notes"].contains(title) {
                let words = sentence.split(separator: " ").prefix(3).joined(separator: " ")
                let text = app.webViews.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
                expect(text, 20, "“\(words)” in the \(title) reader")
                XCTAssertTrue(app.windows.firstMatch.frame.intersects(text.frame), "\(title) opened away from the active sentence")
            }
            expect(app.staticTexts["readingProgress"], 5, "reading progress")
            Thread.sleep(forTimeInterval: 2)
            shot(app, "reading-\(title)")
            mode(app, reading: false)
            XCTAssertEqual(time(app, "elapsed"), saved, "opening \(title) for reading moved the position")
            XCTAssertEqual(selected(app), sentence, "opening \(title) for reading changed the sentence")
            app.buttons["Library"].tap()
            expect(app.navigationBars["Library"], 10, "the library")
        }
    }

    @MainActor func testPositionAndBookmarkSurviveRelaunch() {
        var app = launch()
        listen(app, "Morning Walk")
        pause(app)
        app.sliders["position"].adjust(toNormalizedSliderPosition: 0.3)
        let mark = app.buttons["bookmark"]
        if mark.isSelected { mark.tap() }
        mark.tap()
        XCTAssertTrue(mark.isSelected, "bookmark was not saved")
        let saved = time(app, "elapsed"), sentence = selected(app)
        shot(app, "bookmarked")
        app.terminate()
        app = launch(offline: true)
        let resume = app.buttons["nowPlaying"]
        expect(resume, 30, "the last book reopened after relaunch")
        XCTAssertTrue(resume.label.contains("Morning Walk"))
        resume.tap()
        expect(app.staticTexts["elapsed"], 10, "the player")
        XCTAssertEqual(time(app, "elapsed"), saved, accuracy: 1)
        XCTAssertEqual(selected(app), sentence)
        XCTAssertTrue(app.buttons["bookmark"].isSelected, "bookmark lost on relaunch")
        app.buttons["Contents"].tap()
        app.segmentedControls.buttons["Bookmarks"].tap()
        let row = app.collectionViews.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", String(sentence.prefix(40)))).firstMatch
        expect(row, 10, "the bookmark in Contents")
        shot(app, "bookmarks")
        row.swipeLeft()
        app.buttons["Delete"].tap()
        waitUntil("the bookmark is deleted") { !row.exists }
        app.buttons["Done"].tap()
        XCTAssertFalse(app.buttons["bookmark"].isSelected)
        // Reconnect. The pending deletion must beat the server's pre-offline state.
        app.terminate()
        app = launch()
        expect(app.buttons["nowPlaying"], 30, "resume after reconnecting")
        app.buttons["nowPlaying"].tap()
        expect(app.buttons["bookmark"], 10, "bookmark control after reconnecting")
        XCTAssertFalse(app.buttons["bookmark"].isSelected)
        XCTAssertEqual(selected(app), sentence)
    }
}

@MainActor extension CadenceUITests {
    func launch(offline: Bool = false) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchEnvironment["CADENCE_SIMULATOR_PORT"] = "38129"
        if firstLaunch { app.launchEnvironment["CADENCE_RESET_FIXTURE"] = "1"; firstLaunch = false }
        if offline { app.launchEnvironment["CADENCE_SIMULATOR_OFFLINE"] = "1" }
        app.launch()
        expect(app.navigationBars["Library"], 30, "the library")
        XCTAssertFalse(app.navigationBars["Settings"].exists, "first launch was not configured for the test library")
        expect(app.buttons.matching(identifier: "book").firstMatch, 30, "books from the test library")
        return app
    }
    func card(_ app: XCUIApplication, _ title: String, _ detail: String = "") -> XCUIElement {
        let matches = app.buttons.matching(NSPredicate(format: "identifier == 'book' AND label CONTAINS %@", title))
        if detail.isEmpty { return matches.firstMatch }
        return matches.matching(NSPredicate(format: "label CONTAINS %@", detail)).firstMatch
    }
    func details(_ app: XCUIApplication, _ title: String) {
        let book = card(app, title)
        for _ in 0..<4 where !book.isHittable { app.swipeUp() }
        book.tap()
        expect(app.staticTexts[title], 10, "details for \(title)")
        let actions = app.buttons.matching(NSPredicate(format: "label IN {'Listen', 'Download book'}")).firstMatch
        expect(actions, 20, "\(title) to be ready")
    }
    func listen(_ app: XCUIApplication, _ title: String) {
        details(app, title)
        if app.buttons["Download book"].exists { app.buttons["Download book"].tap() }
        expect(app.buttons["Listen"], 120, "\(title) downloaded")
        app.buttons["Listen"].tap()
        expect(app.staticTexts["elapsed"], 10, "the \(title) player")
        expect(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", title + " · ")).firstMatch, 5, "\(title) in the player")
    }
    func pause(_ app: XCUIApplication) {
        let play = app.buttons["play"]
        if play.value as? String == "Playing" { play.tap() }
        waitUntil("playback paused") { play.value as? String == "Paused" }
    }
    func mode(_ app: XCUIApplication, reading: Bool) {
        app.segmentedControls["mode"].buttons.element(boundBy: reading ? 1 : 0).tap()
        expect(reading ? app.staticTexts["readingProgress"] : app.staticTexts["elapsed"], 10, reading ? "Reading" : "Listening")
    }
    func selected(_ app: XCUIApplication) -> String {
        let line = app.buttons.matching(NSPredicate(format: "identifier == 'sentence' AND selected == true")).firstMatch
        expect(line, 10, "the active sentence")
        return line.label
    }
    func time(_ app: XCUIApplication, _ id: String) -> Int { seconds(app.staticTexts[id].label) }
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

/// Seconds in a "m:ss", "h:mm:ss" or "Chapter · m:ss" label.
func seconds(_ label: String) -> Int {
    let clock = label.components(separatedBy: " · ").last!.trimmingCharacters(in: CharacterSet(charactersIn: "−- "))
    return clock.split(separator: ":").reduce(0) { $0 * 60 + (Int($1) ?? 0) }
}
