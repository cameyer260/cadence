import Foundation

public struct Book: Codable, Identifiable {
    public let id, title, author, format, status, stage, updated_at: String
    public let progress_pct, duration_ms, audio_size_bytes: Int
    public let error: String?
    public let progress: Change?
    public var ready: Bool { status == "READY" }
}

public struct Chapter: Codable, Identifiable {
    public let index, sentence_start, sentence_end, start_ms, end_ms: Int
    public let title: String
    public var id: Int { index }
}

public struct Sentence: Codable, Identifiable {
    public let id, chapter_index, paragraph_index, start_ms, end_ms: Int
    public let text: String
    public let anchor: Anchor?
    public struct Anchor: Codable {
        public let pdf: Page?
        public let epub: Passage?
    }
    public struct Page: Codable {
        public let page_number: Int
        public let bbox: [Double]
    }
    public struct Passage: Codable {
        public let href: String
        public let progression: Double
        public let quote: Quote
    }
    public struct Quote: Codable { public let exact, prefix, suffix: String }
}

public struct Manifest: Codable {
    public let book_id: String
    public let sentences: [Sentence]
    public let chapters: [Chapter]
    public let duration_ms: Int

    public func at(_ milliseconds: Int) -> Int {
        var lo = 0, hi = sentences.count
        while lo < hi {
            let mid = (lo + hi) / 2
            if sentences[mid].start_ms <= milliseconds { lo = mid + 1 }
            else { hi = mid }
        }
        return max(0, lo - 1)
    }
}

public struct Change: Codable, Identifiable {
    public var event_id = UUID().uuidString
    public var book_id, kind, updated_at, device_name, last_mode: String
    public var chapter_index, sentence_id, audio_offset_ms, client_seq: Int
    public var id, label, deleted_at: String?
    var key: String { kind == "progress" ? book_id : id ?? event_id }
    func beats(_ other: Change?) -> Bool {
        guard let other else { return true }
        return (updated_at, client_seq, event_id) > (other.updated_at, other.client_seq, other.event_id)
    }
}

struct Delta: Decodable {
    let mutation: Change?
    init(from decoder: Decoder) throws {
        let fields = try decoder.container(keyedBy: Fields.self)
        mutation = fields.contains(.event_id) ? try Change(from: decoder) : nil
    }
    enum Fields: String, CodingKey { case event_id }
}
struct Reply: Decodable { let new_seq: Int; let changes: [Delta]; let acked: [String] }
struct Batch: Encodable { let since_seq: Int; let events: [Change] }

public func clock(_ ms: Int) -> String {
    let s = max(ms,0) / 1000
    return s >= 3600 ? String(format: "%d:%02d:%02d",s/3600,s/60%60,s%60)
                     : String(format: "%d:%02d",s/60,s%60)
}
#if os(watchOS)
let device = "watch"
#else
let device = "iphone"
#endif
func timestamp() -> String {
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return f.string(from: Date())
}
