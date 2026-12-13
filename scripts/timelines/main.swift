import Foundation

struct Fixture: Decodable {
    let book: Book
    let reader, watch: Manifest
    let expected: [Int]
}

let files = try FileManager.default.contentsOfDirectory(atPath: "fixtures")
precondition(files.count == 8)
for name in files {
    let url = URL(fileURLWithPath: "fixtures").appendingPathComponent(name)
    let sample = try JSONDecoder().decode(Fixture.self, from: Data(contentsOf: url))
    precondition(sample.book.ready)
    for m in [sample.reader, sample.watch] {
        precondition(m.book_id == sample.book.id && m.duration_ms == sample.book.duration_ms)
        let boundaries = sample.expected + [m.duration_ms]
        for (id, start) in sample.expected.enumerated() {
            let end = boundaries[id + 1]
            precondition(m.offset(sentence: id, milliseconds: 0) == start)
            for ms in [start, (start + end) / 2, end - 1] {
                precondition(m.at(ms) == id, "\(name) at \(ms)")
                precondition(m.offset(sentence: id, milliseconds: ms) == ms)
            }
        }
    }
}
print("CadenceKit decoded and checked eight reader manifests and eight Watch timelines")
