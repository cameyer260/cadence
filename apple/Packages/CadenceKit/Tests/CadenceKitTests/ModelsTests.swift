import XCTest
@testable import CadenceKit

final class ModelsTests: XCTestCase {
    func testDestinationsAreIsolated() throws {
        let service = Endpoint.service
        let live = service.request("books/a/source",client:"test-id",secret:"test-secret")
        XCTAssertTrue(service.accepts(live.url))
        XCTAssertEqual(live.value(forHTTPHeaderField:"CF-Access-Client-Secret"),"test-secret")
        for bad in ["http://books.christophermeyer.dev/api/v1/books", "https://books.christophermeyer.dev:4000/api/v1/books",
                    "https://books.christophermeyer.dev/login", "https://books.christophermeyer.dev.example.org/api/v1/books"] {
            XCTAssertFalse(service.accepts(URL(string:bad)))
        }
        #if DEBUG && (targetEnvironment(simulator) || os(Linux))
        let local = Endpoint.fixture
        let req = local.request("books/a/audio",client:"test-id",secret:"test-secret")
        XCTAssertEqual(req.url?.absoluteString,"http://localhost:38129/api/v1/books/a/audio")
        XCTAssertTrue(local.accepts(req.url))
        XCTAssertFalse(local.accepts(live.url))
        XCTAssertFalse(service.accepts(req.url))
        XCTAssertFalse(local.accepts(URL(string:"http://localhost:38130/api/v1/books/a/audio")))
        XCTAssertNil(req.value(forHTTPHeaderField:"CF-Access-Client-Id"))
        XCTAssertNil(req.value(forHTTPHeaderField:"CF-Access-Client-Secret"))
        #endif
    }

    func testWalkSurvivesLostReplyRelaunchAndLateRelay() throws {
        var watch = SyncState(), phone = SyncState()
        var checkpoint = Change(book_id:"book",kind:"progress",updated_at:"2026-12-13T10:00:00.000Z",
            device_name:"watch",last_mode:"listening",chapter_index:1,sentence_id:42,
            audio_offset_ms:142100,client_seq:10)
        checkpoint.event_id = "cellular-checkpoint"
        watch.merge(checkpoint,queue:true)
        let sent = try XCTUnwrap(watch.batch.events.first)
        var pause = checkpoint
        pause.event_id = "final-pause"
        pause.client_seq += 1
        pause.audio_offset_ms += 500
        watch.merge(pause,queue:true)
        // The OS suspends the app in a dead spot. Restore the exact JSON used by Library.
        watch = try JSONDecoder().decode(SyncState.self,from:JSONEncoder().encode(watch))
        watch.acknowledge(Reply(new_seq:5,changes:[],acked:[sent.event_id]))
        XCTAssertEqual(watch.batch.events.map(\.event_id),[pause.event_id])
        XCTAssertEqual(watch.batch.since_seq,5)
        XCTAssertTrue(phone.merge(pause,queue:true))
        XCTAssertFalse(phone.merge(sent,queue:true))
        XCTAssertEqual(phone.records["book"]?.audio_offset_ms,142600)
        let ack = Reply(new_seq:6,changes:[],acked:[pause.event_id])
        phone.acknowledge(ack)
        watch.acknowledge(ack)
        XCTAssertFalse(phone.merge(pause,queue:true))
        XCTAssertTrue(phone.pending.isEmpty)
        XCTAssertTrue(watch.pending.isEmpty)
        XCTAssertEqual(phone.records["book"]?.event_id,watch.records["book"]?.event_id)
    }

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
