// Text, binary and no-content bodies (binary-and-text-responses fixture).

import Foundation
import XCTest
import __MODULE__
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

final class BinaryTests: XCTestCase {
    override func setUp() {
        Stub.state.reset()
    }

    private func client() -> Client {
        Client(baseURL: stubBase, session: stubSession())
    }

    func testBinaryBodiesAndResponsesAreData() async throws {
        let archive = Data([0, 1, 2, 255, 254])
        Stub.state.respond(200, headers: ["Content-Type": "application/zip"], data: archive)
        let sent = Data([9, 8, 7, 0])
        let got = try await client().exportZip(body: sent)
        XCTAssertEqual(got, archive)
        XCTAssertEqual(Stub.state.last.body, sent)
        XCTAssertEqual(Stub.state.last.header("Content-Type"), "application/octet-stream")
        // A call can send another content type.
        _ = try await client().exportZip(body: sent, options: RequestOptions(headers: ["content-type": "application/x-custom"]))
        XCTAssertEqual(Stub.state.last.header("Content-Type"), "application/x-custom")
    }

    func testErrorBodiesOfAnotherMediaTypeAreParsedAsDocumented() async throws {
        Stub.state.respond(422, headers: ["Content-Type": "application/problem+json"], body: #"{"title":"bad"}"#)
        do {
            _ = try await client().exportZip(body: Data())
            XCTFail("expected an APIError")
        } catch let error as APIError {
            XCTAssertEqual(error.statusCode, 422)
            XCTAssertEqual((error.parsed as? Problem)?.title, "bad")
        }
        // `default` documents no body.
        Stub.state.respond(302, body: "elsewhere")
        do {
            _ = try await client().exportZip(body: Data())
            XCTFail("expected an APIError")
        } catch let error as APIError {
            XCTAssertEqual(error.statusCode, 302)
            XCTAssertNil(error.parsed)
        }
    }

    func testTextResponseWithDeclaredHeadersIsAResponseValue() async throws {
        Stub.state.respond(200, headers: ["X-Rate-Limit": "10", "Content-Type": "text/csv"], body: "a,b\n1,2\n")
        let response = try await client().exportCsv()
        XCTAssertEqual(response.statusCode, 200)
        XCTAssertEqual(response.headers["x-rate-limit"], "10")
        guard case .status200(let csv) = response.body else { return XCTFail("\(response.body)") }
        XCTAssertEqual(csv, "a,b\n1,2\n")
    }

    func testTextBodiesAreSentAsGiven() async throws {
        Stub.state.respond(204)
        _ = try await client().putNote(body: "# héllo\n")
        XCTAssertEqual(Stub.state.last.method, "PUT")
        XCTAssertEqual(Stub.state.last.header("Content-Type"), "text/markdown")
        XCTAssertEqual(Stub.state.last.text, "# héllo\n")
    }

    func testNoContentIsVoid() async throws {
        Stub.state.respond(204)
        _ = try await client().putNote()
        XCTAssertTrue(Stub.state.last.body.isEmpty)
        XCTAssertNil(Stub.state.last.header("Content-Type"))
    }
}
