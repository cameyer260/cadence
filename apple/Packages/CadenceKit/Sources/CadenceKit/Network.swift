import Foundation
import Security
import WatchConnectivity

struct Credentials: Codable {
    let client, secret: String
    private static var query: [String:Any] {
        [kSecClass as String:kSecClassGenericPassword,
         kSecAttrService as String:"Cadence.Access", kSecAttrAccount as String:"owner"]
    }
    func store() throws {
        let attrs: [String:Any] = [
            kSecValueData as String:try JSONEncoder().encode(self),
            kSecAttrAccessible as String:kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        ]
        var code = SecItemUpdate(Self.query as CFDictionary, attrs as CFDictionary)
        if code == errSecItemNotFound {
            code = SecItemAdd(Self.query.merging(attrs){_,b in b} as CFDictionary,nil)
        }
        if code != errSecSuccess { throw NSError(domain:NSOSStatusErrorDomain,code:Int(code)) }
    }
    static func read() -> Credentials? {
        var q = query
        q[kSecReturnData as String] = true
        var result: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary,&result) == errSecSuccess,
              let data = result as? Data else { return nil }
        return try? JSONDecoder().decode(Self.self,from:data)
    }
    func request(_ path: String) -> URLRequest {
        let base = URL(string:"https://books.christophermeyer.dev/api/v1/")!
        var req = URLRequest(url:base.appendingPathComponent(path))
        req.setValue(client,forHTTPHeaderField:"CF-Access-Client-Id")
        req.setValue(secret,forHTTPHeaderField:"CF-Access-Client-Secret")
        req.setValue(device,forHTTPHeaderField:"X-Device-Name")
        req.cachePolicy = .reloadIgnoringLocalCacheData
        return req
    }
}

final class Connection: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
                    completionHandler: @escaping (URLRequest?) -> Void) { completionHandler(nil) }
    func fetch<T: Decodable>(_ req: URLRequest) async throws -> T {
        let (data,response) = try await URLSession.shared.data(for:req,delegate:self)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard status == 200 else {
            // Access answers a bad service token with 401, 403 or a login redirect.
            // Other failures are transient and should not ask the owner to re-enter the token.
            throw URLError([401,403].contains(status) || (300..<400).contains(status)
                           ? .userAuthenticationRequired : .badServerResponse)
        }
        return try JSONDecoder().decode(T.self, from:data)
    }
}

final class Bridge: NSObject, WCSessionDelegate {
    var receive: (([String:Any])->Void)?
    func activate() {
        guard WCSession.isSupported() else { return }
        WCSession.default.delegate = self
        WCSession.default.activate()
    }
    func relay(_ event: Change) {
        guard WCSession.isSupported(), WCSession.default.activationState == .activated,
              let data = try? JSONEncoder().encode(event) else { return }
        let session = WCSession.default
        let packet = ["change":data]
        if session.isReachable {
            session.sendMessage(packet,replyHandler:nil,errorHandler:{ _ in session.transferUserInfo(packet) })
        } else {
            if event.kind == "progress" {
                for old in session.outstandingUserInfoTransfers {
                    if let data = old.userInfo["change"] as? Data,
                       let e = try? JSONDecoder().decode(Change.self,from:data),
                       e.kind == "progress", e.book_id == event.book_id { old.cancel() }
                }
            }
            session.transferUserInfo(packet)
        }
    }
    func shareCredentials() {
        #if os(iOS)
        if WCSession.isSupported(), WCSession.default.activationState == .activated,
           let c = Credentials.read(), let data = try? JSONEncoder().encode(c) {
            try? WCSession.default.updateApplicationContext(["access":data])
        }
        #endif
    }
    func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {
        if state == .activated {
            shareCredentials()
            receive?(session.receivedApplicationContext)
        }
    }
    func session(_ session: WCSession,didReceiveMessage message: [String:Any]) { receive?(message) }
    func session(_ session: WCSession,didReceiveUserInfo userInfo: [String:Any]) { receive?(userInfo) }
    func session(_ session: WCSession,didReceiveApplicationContext context: [String:Any]) { receive?(context) }
    #if os(iOS)
    func sessionDidBecomeInactive(_ session: WCSession) {}
    func sessionDidDeactivate(_ session: WCSession) { session.activate() }
    func sessionWatchStateDidChange(_ session: WCSession) { shareCredentials() }
    #endif
}
