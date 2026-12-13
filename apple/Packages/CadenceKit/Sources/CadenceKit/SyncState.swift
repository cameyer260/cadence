import Foundation

/// This entire value, including unsent mutations and the pull cursor, is one SQLite row.
struct SyncState: Codable {
    var books: [Book] = []
    private(set) var records: [String:Change] = [:]
    private(set) var pending: [String:Change] = [:]
    private(set) var seq = 0

    /// Local edits and WatchConnectivity deliveries need an acknowledgement from the server.
    /// Server mutations only update the local view. Duplicate and stale packets are harmless.
    @discardableResult
    mutating func merge(_ change: Change, queue: Bool) -> Bool {
        guard change.beats(records[change.key]) else { return false }
        records[change.key] = change
        if queue { pending[change.key] = change }
        return true
    }

    var batch: Batch { Batch(since_seq:seq, events:Array(pending.values.prefix(500))) }

    mutating func acknowledge(_ reply: Reply) {
        // A pause may have replaced a periodic checkpoint for the same book during the POST.
        let acknowledged = Set(reply.acked)
        pending = pending.filter { !acknowledged.contains($0.value.event_id) }
        seq = reply.new_seq
    }
}
