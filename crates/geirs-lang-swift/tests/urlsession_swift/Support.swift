// A URLProtocol stub for the behavior tests of the generated clients: it
// records the requests it sees and answers as told, without a network.

import Foundation
import XCTest
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

struct Recorded: Sendable {
    var method: String
    var url: URL
    var fields: [String: String]
    var body: Data
    var timeout: TimeInterval

    /// The value of the header `name` (any case); fails if two fields differ
    /// only in case.
    func header(_ name: String) -> String? {
        let matches = fields.filter { $0.key.lowercased() == name.lowercased() }
        precondition(matches.count <= 1, "header \(name) twice: \(matches)")
        return matches.first?.value
    }

    var text: String {
        String(decoding: body, as: UTF8.self)
    }

    var query: [String] {
        (url.query ?? "").split(separator: "&").map(String.init)
    }
}

enum Answer: Sendable {
    case respond(status: Int, headers: [String: String], body: Data)
    case hang
    case fail(URLError.Code)
}

final class StubState: @unchecked Sendable {
    private let lock = NSLock()
    private var recorded: [Recorded] = []
    private var answer: Answer = .respond(status: 200, headers: [:], body: Data())
    private var stoppedCount = 0

    private func locked<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }

    func reset() {
        locked {
            recorded = []
            answer = .respond(status: 200, headers: [:], body: Data())
            stoppedCount = 0
        }
    }

    var requests: [Recorded] { locked { recorded } }
    var stopped: Int { locked { stoppedCount } }
    var last: Recorded {
        guard let last = requests.last else {
            preconditionFailure("the stub saw no request")
        }
        return last
    }

    func record(_ request: Recorded) { locked { recorded.append(request) } }
    func markStopped() { locked { stoppedCount += 1 } }
    var current: Answer { locked { answer } }

    func respond(_ status: Int = 200, headers: [String: String] = [:], body: String = "") {
        locked { answer = .respond(status: status, headers: headers, body: Data(body.utf8)) }
    }

    func respond(_ status: Int = 200, headers: [String: String] = [:], data: Data) {
        locked { answer = .respond(status: status, headers: headers, body: data) }
    }

    func hang() { locked { answer = .hang } }
    func fail(_ code: URLError.Code) { locked { answer = .fail(code) } }
}

final class Stub: URLProtocol, @unchecked Sendable {
    static let state = StubState()

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    private static func readBody(_ request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let n = stream.read(&buffer, maxLength: buffer.count)
            if n <= 0 { break }
            data.append(buffer, count: n)
        }
        return data
    }

    override func startLoading() {
        guard let url = request.url else { return }
        Stub.state.record(
            Recorded(
                method: request.httpMethod ?? "GET",
                url: url,
                fields: request.allHTTPHeaderFields ?? [:],
                body: Stub.readBody(request),
                timeout: request.timeoutInterval))
        switch Stub.state.current {
        case .respond(let status, let headers, let body):
            guard let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers) else {
                return
            }
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: body)
            client?.urlProtocolDidFinishLoading(self)
        case .hang:
            break
        case .fail(let code):
            client?.urlProtocol(self, didFailWithError: URLError(code))
        }
    }

    override func stopLoading() {
        Stub.state.markStopped()
    }
}

let stubBase = URL(string: "http://stub.test/api/")!

func stubSession() -> URLSession {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.protocolClasses = [Stub.self]
    return URLSession(configuration: configuration)
}

/// Polls until `condition` holds (five seconds at most).
func waitUntil(_ message: String = "condition", _ condition: () -> Bool) async {
    for _ in 0..<500 {
        if condition() { return }
        try? await Task.sleep(nanoseconds: 10_000_000)
    }
    XCTFail("timed out waiting for \(message)")
}
