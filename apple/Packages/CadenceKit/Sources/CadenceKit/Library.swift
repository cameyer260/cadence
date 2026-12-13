import SwiftUI
import GRDB
import Network

@MainActor public final class Library: ObservableObject {
    @Published private var data = SyncState()
    @Published public var notice: String?
    @Published public var offer: Change?
    @Published public var downloading = Set<String>()
    @Published public var synced: Date?
    @Published public var configured = Credentials.read() != nil
    @Published public var online = false
    public var books: [Book] { data.books }
    private static var resumeKey: String { Endpoint.current.isFixture ? "lastFixtureBook" : "lastBook" }
    public internal(set) var lastBookID: String? {
        get { UserDefaults.standard.string(forKey:Self.resumeKey) }
        set { UserDefaults.standard.set(newValue,forKey:Self.resumeKey) }
    }
    public var pending: Int { data.pending.count }
    private let backgroundEvents = BackgroundEvents()
    public func afterBackgroundTransfers(_ completion: @escaping () -> Void) {
        backgroundEvents.register(completion)
    }
    private var db: DatabaseQueue?
    private let bridge = Bridge(), network = Connection(), transfers = Transfers()
    private let path = NWPathMonitor()
    private var syncing = false
    private var again = false
    private var lastRelay = Date.distantPast

    public init() {
        do {
            #if DEBUG && targetEnvironment(simulator)
            // New transient servers issue new book IDs. Never replay a previous test's outbox
            // against them. A relaunch during the same test deliberately keeps its files.
            if Endpoint.current.isFixture, ProcessInfo.processInfo.environment["CADENCE_RESET_FIXTURE"] == "1" {
                if FileManager.default.fileExists(atPath:Disk.root.path) {
                    try FileManager.default.removeItem(at:Disk.root)
                }
                UserDefaults.standard.removeObject(forKey:Self.resumeKey)
            }
            #endif
            try FileManager.default.createDirectory(at:Disk.root,withIntermediateDirectories:true)
            let queue = try DatabaseQueue(path:Disk.root.appendingPathComponent("state.sqlite").path)
            db = queue
            data = try queue.write { db in
                try db.execute(sql:"CREATE TABLE IF NOT EXISTS state (id INTEGER PRIMARY KEY, payload BLOB NOT NULL)")
                if let blob = try Data.fetchOne(db,sql:"SELECT payload FROM state WHERE id=1") {
                    return try JSONDecoder().decode(SyncState.self,from:blob)
                }
                return SyncState()
            }
        } catch { db = nil; notice = error.localizedDescription }
        transfers.changed = { [weak self] id,problem in
            Task { @MainActor in
                guard let self else { return }
                if let problem { self.notice = problem; self.downloading.remove(id) }
                if let book = self.books.first(where:{$0.id == id}),self.local(book) {
                    self.downloading.remove(id)
                }
            }
        }
        transfers.finished = { [weak self] in
            Task { @MainActor in self?.backgroundEvents.finish() }
        }
        transfers.reconnect { [weak self] ids in self?.downloading.formUnion(ids) }
        bridge.receive = { [weak self] packet in
            Task { @MainActor in self?.accept(packet) }
        }
        bridge.activate()
        path.pathUpdateHandler = { [weak self] status in
            if status.status == .satisfied { Task { @MainActor in await self?.sync() } }
        }
        path.start(queue:DispatchQueue(label:"Cadence.Network"))
        Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for:.seconds(20))
                guard self != nil else { return }
                await self?.sync()
            }
        }
    }

    private func persist() {
        do {
            let blob = try JSONEncoder().encode(data)
            try db?.write { db in
                try db.execute(sql:"INSERT OR REPLACE INTO state VALUES(1,?)",arguments:[blob])
            }
        } catch { notice = error.localizedDescription }
    }
    public func configure(client:String,secret:String) {
        do {
            try Credentials(client:client.trimmingCharacters(in:.whitespacesAndNewlines),
                            secret:secret.trimmingCharacters(in:.whitespacesAndNewlines)).store()
            configured = true
            bridge.shareCredentials()
            flush()
        } catch { notice = error.localizedDescription }
    }
    private func accept(_ packet:[String:Any]) {
        #if os(watchOS)
        if let bytes = packet["access"] as? Data,
           let c = try? JSONDecoder().decode(Credentials.self,from:bytes) {
            configure(client:c.client,secret:c.secret)
        }
        #endif
        if let bytes = packet["change"] as? Data, let e = try? JSONDecoder().decode(Change.self,from:bytes) {
            merge(e,queue:true)
            persist()
            flush()
        }
    }
    private func merge(_ e:Change,queue:Bool) {
        let old = data.records[e.key]
        guard data.merge(e,queue:queue) else { return }
        if let old, e.kind == "progress", e.device_name != device,
           old.device_name != e.device_name,
           old.chapter_index != e.chapter_index || abs(old.audio_offset_ms-e.audio_offset_ms)>120000 {
            offer = e
        }
    }
    public func sync() async {
        guard let c = Credentials.read() else { return }
        // A flush requested during an exchange (pause, bookmark, relay) runs once that exchange ends.
        if syncing { again = true; return }
        syncing = true
        defer { syncing = false }
        repeat {
            again = false
            guard await exchange(c) else { break }
        } while again
    }
    private func exchange(_ c: Credentials) async -> Bool {
        do {
            var req = c.request("sync")
            req.httpMethod = "POST"
            req.setValue("application/json",forHTTPHeaderField:"Content-Type")
            req.httpBody = try JSONEncoder().encode(data.batch)
            let reply: Reply = try await network.fetch(req)
            data.acknowledge(reply)
            for change in reply.changes.compactMap(\.mutation) { merge(change,queue:false) }
            persist()
            let library: [Book] = try await network.fetch(c.request("books"))
            for b in library {
                if let e = b.progress { merge(e,queue:false) }
                if !books.contains(where:{$0.id == b.id && $0.updated_at == b.updated_at}) {
                    Task { await self.cover(b,c) }
                }
            }
            for b in books where !library.contains(where:{$0.id == b.id}) { remove(b) }
            data.books = library
            synced = Date()
            online = true
            persist()
            return true
        } catch {
            online = false
            if (error as? URLError)?.code == .userAuthenticationRequired { notice = "Check the Access service token." }
            return false
        }
    }
    public func flush() { Task { await sync() } }
    public func position(_ b:Book) -> Change? { data.records[b.id] ?? b.progress }
    public func bookmarks(_ b:Book) -> [Change] {
        data.records.values.filter { $0.kind=="bookmark" && $0.book_id==b.id && $0.deleted_at==nil }
            .sorted { $0.sentence_id < $1.sentence_id }
    }
    public func save(_ b:Book, _ sentence:Sentence, ms:Int, mode:String, bookmark:Bool = false, removing:Change? = nil) {
        let now = timestamp()
        let event = Change(book_id:b.id,kind:bookmark ? "bookmark":"progress",updated_at:now,device_name:device,
            last_mode:mode,chapter_index:sentence.chapter_index,sentence_id:sentence.id,audio_offset_ms:ms,
            client_seq:Int(Date().timeIntervalSince1970*1000),id:bookmark ? (removing?.id ?? UUID().uuidString):nil,
            label:bookmark ? String(sentence.text.prefix(100)):nil,deleted_at:removing == nil ? nil:now)
        merge(event,queue:true)
        persist()
        if bookmark || Date().timeIntervalSince(lastRelay)>10 {
            bridge.relay(event)
            lastRelay = Date()
        }
        if bookmark { flush() }
    }
    public func relayPosition(_ b: Book) {
        if let p = data.pending[b.id] { bridge.relay(p) }
        flush()
    }
    public func local(_ b:Book) -> Bool {
        Disk.items(b).allSatisfy { Disk.exists(file(b,$0)) }
    }
    public func file(_ b:Book,_ item:String) -> URL {
        Disk.file(b.id,Disk.name(b,item))
    }
    public func storage(_ b:Book) -> String {
        let size = Disk.items(b).reduce(0) { sum,item in
            sum + ((try? file(b,item).resourceValues(forKeys:[.fileSizeKey]).fileSize) ?? 0)
        }
        return ByteCountFormatter.string(fromByteCount:Int64(size),countStyle:.file)
    }
    public func download(_ b:Book) {
        guard let c = Credentials.read(),b.ready,!downloading.contains(b.id) else { return }
        do { try transfers.start(b,c); downloading.insert(b.id) }
        catch { notice = error.localizedDescription }
    }
    public func remove(_ b:Book) {
        transfers.remove(b)
        downloading.remove(b.id)
        objectWillChange.send()
    }
    public func coverURL(_ b:Book) -> URL { Disk.root.appendingPathComponent(b.id+".jpg") }
    private func cover(_ b:Book,_ c:Credentials) async {
        if let (bytes,res) = try? await URLSession.shared.data(for:c.request("books/"+b.id+"/cover"),delegate:network),
           res.mimeType == "image/jpeg" {
            try? bytes.write(to:coverURL(b),options:.atomic)
            objectWillChange.send()
        }
    }
}
