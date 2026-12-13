import Foundation

enum Disk {
    static let root = URL.applicationSupportDirectory.appendingPathComponent(Endpoint.current.isFixture ? "CadenceFixture" : "Cadence",isDirectory:true)
    static func file(_ id: String,_ item: String) -> URL {
        root.appendingPathComponent(id,isDirectory:true).appendingPathComponent(item)
    }
    static func items(_ b: Book) -> [String] {
        #if os(watchOS)
        return ["timeline","audio"]
        #else
        return ["manifest","source","audio"] + (["md","txt"].contains(b.format) ? ["rendered"] : [])
        #endif
    }
    static func name(_ b: Book,_ item: String) -> String {
        switch item {
        case "source": return "source."+b.format
        case "audio": return "audio.m4a"
        case "timeline","manifest": return "manifest.json"
        default: return item
        }
    }
    static func exists(_ url: URL) -> Bool { FileManager.default.fileExists(atPath:url.path) }
}

final class Transfers: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    var changed: ((String,String?) -> Void)?
    var finished: (() -> Void)?
    private lazy var session: URLSession = {
        let config = URLSessionConfiguration.background(withIdentifier:"dev.christophermeyer.cadence."+device+(Endpoint.current.isFixture ? ".fixture":""))
        config.sessionSendsLaunchEvents = true
        config.allowsCellularAccess = true
        config.isDiscretionary = false
        return URLSession(configuration:config,delegate:self,delegateQueue:.main)
    }()
    func reconnect(_ receive: @escaping ([String])->Void) {
        session.getAllTasks { tasks in
            let ids = tasks.compactMap { $0.taskDescription?.components(separatedBy:"/").first }
            DispatchQueue.main.async { receive(ids) }
        }
    }
    func start(_ b: Book, _ c: Credentials) throws {
        if Endpoint.current.simulateDisconnection { throw URLError(.notConnectedToInternet) }
        let fm = FileManager.default
        var dir = Disk.root.appendingPathComponent(b.id,isDirectory:true)
        try fm.createDirectory(at:dir,withIntermediateDirectories:true)
        var flags = URLResourceValues()
        flags.isExcludedFromBackup = true
        try dir.setResourceValues(flags)
        for item in Disk.items(b) {
            let name = Disk.name(b,item)
            let out = Disk.file(b.id,name)
            guard !Disk.exists(out) else { continue }
            let resume = out.appendingPathExtension("resume")
            let task: URLSessionDownloadTask
            if let data = try? Data(contentsOf:resume) {
                task = session.downloadTask(withResumeData:data)
                try? fm.removeItem(at:resume)
            } else {
                task = session.downloadTask(with:c.request("books/"+b.id+"/"+item))
            }
            task.taskDescription = b.id+"/"+name
            task.resume()
        }
    }
    func remove(_ b: Book) {
        session.getAllTasks { tasks in
            for task in tasks where task.taskDescription?.hasPrefix(b.id+"/") == true { task.cancel() }
        }
        try? FileManager.default.removeItem(at:Disk.root.appendingPathComponent(b.id))
    }
    func urlSession(_ session: URLSession,downloadTask task: URLSessionDownloadTask,
                    didFinishDownloadingTo location: URL) {
        guard let parts = task.taskDescription?.components(separatedBy:"/"), parts.count == 2 else { return }
        let dest = Disk.file(parts[0],parts[1])
        do {
            guard let r = task.response as? HTTPURLResponse, [200,206].contains(r.statusCode),
                  Endpoint.current.accepts(r.url), r.mimeType != "text/html" else {
                throw URLError(.userAuthenticationRequired)
            }
            if parts[1] == "manifest.json" {
                let m = try JSONDecoder().decode(Manifest.self,from:Data(contentsOf:location))
                guard m.book_id == parts[0], !m.sentences.isEmpty else { throw URLError(.cannotDecodeContentData) }
            }
            // A retry can overlap a transfer that was still running. Keep the newest complete copy.
            try? FileManager.default.removeItem(at:dest)
            try FileManager.default.moveItem(at:location,to:dest)
            changed?(parts[0],nil)
        } catch { changed?(parts[0],error.localizedDescription) }
    }
    func urlSession(_ session: URLSession,task: URLSessionTask,didCompleteWithError error: Error?) {
        guard let error = error as NSError?,
              let parts = task.taskDescription?.components(separatedBy:"/"),parts.count == 2 else { return }
        // Removing a download cancels without a reason. The system cancels with a reason,
        // for example after a force quit, and supplies resume data for the next attempt.
        let removed = error.code == NSURLErrorCancelled && error.userInfo[NSURLErrorBackgroundTaskCancelledReasonKey] == nil
        guard !removed else { return }
        if let data = error.userInfo[NSURLSessionDownloadTaskResumeData] as? Data {
            try? data.write(to:Disk.file(parts[0],parts[1]).appendingPathExtension("resume"),options:.atomic)
        }
        changed?(parts[0],error.localizedDescription)
    }
    func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) { finished?() }
}
