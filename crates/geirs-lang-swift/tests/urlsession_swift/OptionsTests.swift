// Per-call and default request options, credentials, errors of the
// transport and cancellation (security-schemes fixture).

import Foundation
import XCTest
import __MODULE__
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

final class OptionsTests: XCTestCase {
    override func setUp() {
        Stub.state.reset()
    }

    func testPathPrefixOfTheBaseURLIsKept() async throws {
        let client = Client(baseURL: stubBase, session: stubSession())
        try await client.noAuth()
        XCTAssertEqual(Stub.state.last.url.absoluteString, "http://stub.test/api/public")
        XCTAssertEqual(Stub.state.last.method, "GET")
    }

    func testCallHeadersReplaceTheClientsWhateverTheCase() async throws {
        let client = Client(
            baseURL: stubBase, session: stubSession(),
            defaultHeaders: ["X-Trace": "t1", "X-Keep": "k"],
            credentials: Credentials(bearerToken: "b1", apiKeys: ["api_key_header": "k1", "session_cookie": "s1"]))

        // The client's default headers are sent.
        try await client.noAuth()
        XCTAssertEqual(Stub.state.last.header("X-Trace"), "t1")
        XCTAssertEqual(Stub.state.last.header("X-Keep"), "k")

        // A header of the call replaces the default of the same name, whatever the case.
        try await client.noAuth(options: RequestOptions(headers: ["x-trace": "t2", "X-New": "n"]))
        XCTAssertEqual(Stub.state.last.header("X-Trace"), "t2")
        XCTAssertEqual(Stub.state.last.header("X-Keep"), "k")
        XCTAssertEqual(Stub.state.last.header("X-New"), "n")

        // Two names that differ only in case: the one that sorts last wins.
        try await client.noAuth(options: RequestOptions(headers: ["X-New": "a", "x-NEW": "b"]))
        XCTAssertEqual(Stub.state.last.header("X-New"), "b")

        // A call does not change the client's defaults.
        try await client.noAuth()
        XCTAssertEqual(Stub.state.last.header("X-Trace"), "t1")
        XCTAssertNil(Stub.state.last.header("X-New"))

        // The headers of the credentials can be replaced for one call:
        // Authorization, an API key header, the Cookie header.
        try await client.bearerOrKey()
        XCTAssertEqual(Stub.state.last.header("Authorization"), "Bearer b1")
        try await client.bearerOrKey(options: RequestOptions(headers: ["authorization": "Bearer other"]))
        XCTAssertEqual(Stub.state.last.header("Authorization"), "Bearer other")
        try await client.usesDefault()
        XCTAssertEqual(Stub.state.last.header("Cookie"), "session_token=s1")
        try await client.usesDefault(options: RequestOptions(headers: ["COOKIE": "other=1"]))
        XCTAssertEqual(Stub.state.last.header("Cookie"), "other=1")
    }

    func testDefaultAuthorizationGivesWayToTheCredentials() async throws {
        let client = Client(
            baseURL: stubBase, session: stubSession(),
            defaultHeaders: ["Authorization": "Bearer default"],
            credentials: Credentials(bearerToken: "b1"))
        try await client.bearerOrKey()
        XCTAssertEqual(Stub.state.last.header("Authorization"), "Bearer b1")
        try await client.noAuth()
        XCTAssertEqual(Stub.state.last.header("Authorization"), "Bearer default")
    }

    func testTimeoutIsTheRequestsTimeoutInterval() async throws {
        let plain = Client(baseURL: stubBase, session: stubSession())
        try await plain.noAuth()
        XCTAssertEqual(Stub.state.last.timeout, 60, "the URLRequest default")

        let client = Client(baseURL: stubBase, session: stubSession(), timeout: .seconds(5))
        try await client.noAuth()
        XCTAssertEqual(Stub.state.last.timeout, 5)

        // A call replaces the client's timeout, or turns it off.
        try await client.noAuth(options: RequestOptions(timeout: .seconds(2)))
        XCTAssertEqual(Stub.state.last.timeout, 2)
        let off = TimeInterval(Int32.max)
        try await client.noAuth(options: RequestOptions(timeout: .disabled))
        XCTAssertEqual(Stub.state.last.timeout, off)
        try await client.noAuth(options: RequestOptions(timeout: .seconds(0)))
        XCTAssertEqual(Stub.state.last.timeout, off, "zero or less is disabled")
        try await client.noAuth(options: RequestOptions(timeout: .seconds(-1)))
        XCTAssertEqual(Stub.state.last.timeout, off)

        // nil keeps the client's.
        try await client.noAuth(options: RequestOptions(headers: ["X-A": "b"]))
        XCTAssertEqual(Stub.state.last.timeout, 5)

        // A client without a timeout takes the call's.
        try await plain.noAuth(options: RequestOptions(timeout: .seconds(3)))
        XCTAssertEqual(Stub.state.last.timeout, 3)
        let disabled = Client(baseURL: stubBase, session: stubSession(), timeout: .disabled)
        try await disabled.noAuth()
        XCTAssertEqual(Stub.state.last.timeout, off)
    }

    func testMissingCredentialsSendNothing() async throws {
        let client = Client(baseURL: stubBase, session: stubSession())
        do {
            try await client.scoped()
            XCTFail("expected MissingCredentialsError")
        } catch let error as MissingCredentialsError {
            XCTAssertEqual(error.operation, "scoped")
            XCTAssertEqual(error.alternatives, [["oauth"]])
            XCTAssertTrue("\(error.localizedDescription)".contains("oauth"))
        }
        XCTAssertTrue(Stub.state.requests.isEmpty)

        // The default security requirement is the session cookie.
        do {
            try await client.usesDefault()
            XCTFail("expected MissingCredentialsError")
        } catch is MissingCredentialsError {}

        // All the schemes of one alternative are needed together.
        let half = Client(baseURL: stubBase, session: stubSession(), credentials: Credentials(apiKeys: ["api_key_header": "k"]))
        do {
            try await half.bearerOrKey()
            XCTFail("expected MissingCredentialsError")
        } catch let error as MissingCredentialsError {
            XCTAssertEqual(error.alternatives, [["bearer"], ["api_key_header", "api_key_query"]])
        }
        XCTAssertTrue(Stub.state.requests.isEmpty)
    }

    func testOptionalAuthGoesOnAnonymously() async throws {
        let client = Client(baseURL: stubBase, session: stubSession())
        try await client.optionalAuth()
        XCTAssertNil(Stub.state.last.header("Authorization"))
        try await client.anonymousOnly()
        let withToken = Client(baseURL: stubBase, session: stubSession(), credentials: Credentials(bearerToken: "tok"))
        try await withToken.optionalAuth()
        XCTAssertEqual(Stub.state.last.header("Authorization"), "Bearer tok")
        // An OAuth 2.0 scheme takes a ready access token as a bearer.
        try await withToken.scoped()
        XCTAssertEqual(Stub.state.last.header("Authorization"), "Bearer tok")
    }

    func testApiKeysGoWhereTheSchemeSaysAndCookiesAreMerged() async throws {
        let client = Client(
            baseURL: stubBase, session: stubSession(),
            cookies: ["b": "2", "a": "1"],
            credentials: Credentials(apiKeys: [
                "session_cookie": "s 1", "api_key_header": "kh", "api_key_query": "k&q",
            ]))
        try await client.bearerOrKey()
        XCTAssertEqual(Stub.state.last.header("X-API-Key"), "kh")
        XCTAssertEqual(Stub.state.last.query, ["api_key=k%26q"])
        XCTAssertEqual(Stub.state.last.header("Cookie"), "a=1; b=2")
        try await client.usesDefault()
        // The client's cookies come first (sorted by name), then the credentials'.
        XCTAssertEqual(Stub.state.last.header("Cookie"), "a=1; b=2; session_token=s 1")
    }

    func testTransportErrorsPassThrough() async throws {
        let client = Client(baseURL: stubBase, session: stubSession())
        Stub.state.fail(.notConnectedToInternet)
        do {
            try await client.noAuth()
            XCTFail("expected a URLError")
        } catch let error as URLError {
            XCTAssertEqual(error.code, .notConnectedToInternet)
        }
        Stub.state.fail(.timedOut)
        do {
            try await client.noAuth()
            XCTFail("expected a URLError")
        } catch let error as URLError {
            XCTAssertEqual(error.code, .timedOut)
        }
    }

    func testCancellingTheTaskCancelsTheRequest() async throws {
        let client = Client(baseURL: stubBase, session: stubSession())
        Stub.state.hang()
        let task = Task { try await client.noAuth() }
        await waitUntil("the request to start") { Stub.state.requests.count == 1 }
        XCTAssertEqual(Stub.state.stopped, 0)
        task.cancel()
        do {
            try await task.value
            XCTFail("expected the call to fail")
        } catch {
            let cancelled = error is CancellationError || (error as? URLError)?.code == .cancelled
            XCTAssertTrue(cancelled, "\(error)")
        }
        await waitUntil("the request to be stopped") { Stub.state.stopped == 1 }
    }

    func testACancelledTaskSendsNothingMoreAndTheClientStaysUsable() async throws {
        let client = Client(baseURL: stubBase, session: stubSession())
        Stub.state.hang()
        let task = Task { try await client.noAuth() }
        await waitUntil("the request to start") { Stub.state.requests.count == 1 }
        task.cancel()
        _ = try? await task.value
        Stub.state.respond(200)
        try await client.noAuth()
        XCTAssertEqual(Stub.state.requests.count, 2)
    }

    func testTheClientIsSafeToUseFromManyTasks() async throws {
        let client = Client(baseURL: stubBase, session: stubSession(), credentials: Credentials(bearerToken: "b"))
        try await withThrowingTaskGroup(of: Void.self) { group in
            for index in 0..<20 {
                group.addTask {
                    try await client.optionalAuth(options: RequestOptions(headers: ["X-I": "\(index)"]))
                }
            }
            try await group.waitForAll()
        }
        XCTAssertEqual(Stub.state.requests.count, 20)
        XCTAssertEqual(Set(Stub.state.requests.compactMap { $0.header("X-I") }).count, 20)
    }
}
