import XCTest
@testable import CadenceKit

final class ModelsTests: XCTestCase {
    func testTimeline() throws {
        let json = """
        {"book_id":"a","chapters":[],"duration_ms":2000,"sentences":[
        {"id":0,"chapter_index":0,"paragraph_index":0,"text":"","start_ms":50,"end_ms":900},
        {"id":1,"chapter_index":0,"paragraph_index":1,"text":"","start_ms":900,"end_ms":2000}]}
        """
        let m = try JSONDecoder().decode(Manifest.self,from:Data(json.utf8))
        XCTAssertEqual(m.at(0),0)
        XCTAssertEqual(m.at(899),0)
        XCTAssertEqual(m.at(900),1)
        XCTAssertEqual(m.at(5000),1)
        XCTAssertEqual(clock(3601000),"1:00:01")
    }

    func testSavedOffsetUsesPublishedTimeline() throws {
        let m = Manifest(book_id:"b", sentences:[0, 900, 900, 1800].enumerated().map { i, start in
            Sentence(id:i, chapter_index:0, paragraph_index:i, start_ms:start,
                     end_ms:start+900, text:"", anchor:nil)
        }, chapters:[], duration_ms:2700)
        XCTAssertEqual(m.offset(sentence:3, milliseconds:0),1800)
        XCTAssertEqual(m.offset(sentence:1, milliseconds:1000),1000)
        XCTAssertEqual(m.offset(sentence:2, milliseconds:2100),900)
        XCTAssertEqual(m.offset(sentence:3, milliseconds:2700),2700)
        XCTAssertEqual(m.offset(sentence:8, milliseconds:0),1800)
    }

    func testBackgroundCompletionHandlesEitherOrder() {
        let events = BackgroundEvents()
        var completed = [Int]()
        events.register { completed.append(1) }
        events.register { completed.append(2) }
        XCTAssertTrue(completed.isEmpty)
        events.finish()
        XCTAssertEqual(completed,[1,2])
        events.finish()
        events.register { completed.append(3) }
        XCTAssertEqual(completed,[1,2,3])
        events.register { completed.append(4) }
        XCTAssertEqual(completed,[1,2,3])
        events.finish()
        XCTAssertEqual(completed,[1,2,3,4])
    }

    func testQueuedBookFromServer() throws {
        let json = """
        [{"id":"b1","title":"T","auto_title":true,"author":"","format":"epub","status":"QUEUED","stage":"Queued",
        "progress_pct":0,"error":null,"attempts":0,"progress":null,"updated_at":"2026-12-11T21:04:15.125Z",
        "readable":false,"duration_ms":0,"audio_size_bytes":0}]
        """
        let books = try JSONDecoder().decode([Book].self,from:Data(json.utf8))
        XCTAssertEqual(books.first?.ready,false)
        XCTAssertNil(books.first?.progress)
    }

    func testSyncReplySkipsLibraryChangesAndOrdersEvents() throws {
        let json = """
        {"new_seq":4,"acked":["e1"],"changes":[
        {"id":"b1","deleted_at":null},
        {"event_id":"e1","book_id":"b1","kind":"progress","updated_at":"2026-12-11T21:04:15.125Z","client_seq":2,
         "device_name":"watch","chapter_index":0,"sentence_id":1,"audio_offset_ms":900,"last_mode":"listening",
         "id":null,"label":null,"deleted_at":null}]}
        """
        let reply = try JSONDecoder().decode(Reply.self,from:Data(json.utf8))
        let changes = reply.changes.compactMap(\.mutation)
        XCTAssertEqual(reply.new_seq,4)
        XCTAssertEqual(changes.count,1)
        XCTAssertEqual(changes[0].key,"b1")
        var later = changes[0]
        later.event_id = "e2"
        later.client_seq = 3
        XCTAssertTrue(later.beats(changes[0]))
        XCTAssertFalse(changes[0].beats(later))
        XCTAssertTrue(changes[0].beats(nil))
    }
}
