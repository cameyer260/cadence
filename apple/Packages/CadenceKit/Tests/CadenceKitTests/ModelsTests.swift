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
}
