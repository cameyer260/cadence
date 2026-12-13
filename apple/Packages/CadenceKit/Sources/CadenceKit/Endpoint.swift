import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// Simulator UI tests use a disposable library on the Mac's loopback interface.
/// The launch environment cannot select a host, a path or an arbitrary port.
enum Endpoint {
    case service
    #if DEBUG && (targetEnvironment(simulator) || os(Linux))
    case fixture
    #endif

    static let current: Endpoint = {
        #if DEBUG && targetEnvironment(simulator)
        if ProcessInfo.processInfo.environment["CADENCE_SIMULATOR_PORT"] == "38129" { return .fixture }
        #endif
        return .service
    }()

    var isFixture: Bool { self != .service }
    var simulateDisconnection: Bool {
        #if DEBUG && targetEnvironment(simulator)
        return isFixture && ProcessInfo.processInfo.environment["CADENCE_SIMULATOR_OFFLINE"] == "1"
        #else
        return false
        #endif
    }

    private var base: URL {
        switch self {
        case .service: return URL(string: "https://books.christophermeyer.dev/api/v1/")!
        #if DEBUG && (targetEnvironment(simulator) || os(Linux))
        case .fixture: return URL(string: "http://localhost:38129/api/v1/")!
        #endif
        }
    }

    func request(_ path: String, client: String, secret: String) -> URLRequest {
        var request = URLRequest(url: base.appendingPathComponent(path))
        if !isFixture {
            request.setValue(client, forHTTPHeaderField: "CF-Access-Client-Id")
            request.setValue(secret, forHTTPHeaderField: "CF-Access-Client-Secret")
        }
        request.setValue(device, forHTTPHeaderField: "X-Device-Name")
        request.cachePolicy = .reloadIgnoringLocalCacheData
        return request
    }

    func accepts(_ url: URL?) -> Bool {
        guard let url else { return false }
        return url.scheme == base.scheme && url.host == base.host && url.port == base.port
            && url.user == nil && url.password == nil && url.path.hasPrefix(base.path + "/")
    }
}
