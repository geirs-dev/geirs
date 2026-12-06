// Responses, errors and bodies (client-shapes fixture).

import Foundation
import XCTest
import __MODULE__
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

final class ShapesTests: XCTestCase {
    override func setUp() {
        Stub.state.reset()
    }

    private func client() -> Client {
        Client(baseURL: stubBase, session: stubSession(), credentials: Credentials(basicAuth: (user: "u", password: "p")))
    }

    func testSeveralSuccessStatusesKeepTheStatusAndTheHeaders() async throws {
        Stub.state.respond(200, headers: ["X-Mode": "fast"], body: #"{"name":"n"}"#)
        let ok = try await client().multiSuccess(body: Small(name: "in"))
        XCTAssertEqual(ok.statusCode, 200)
        XCTAssertEqual(ok.headers["x-mode"], "fast")
        XCTAssertEqual(ok.headers.value(for: "X-MODE"), "fast")
        guard case .status200(let small) = ok.body else { return XCTFail("\(ok.body)") }
        XCTAssertEqual(small.name, "n")
        XCTAssertEqual(Stub.state.last.method, "POST")
        XCTAssertEqual(Stub.state.last.header("Content-Type"), "application/json")
        XCTAssertEqual(Stub.state.last.text, #"{"name":"in"}"#)

        Stub.state.respond(202, body: #"{"id":"j1"}"#)
        let accepted = try await client().multiSuccess()
        XCTAssertEqual(accepted.statusCode, 202)
        guard case .status202(let job) = accepted.body else { return XCTFail("\(accepted.body)") }
        XCTAssertEqual(job.id, "j1")
        // An optional body left out sends none.
        XCTAssertTrue(Stub.state.last.body.isEmpty)
        XCTAssertNil(Stub.state.last.header("Content-Type"))

        Stub.state.respond(204)
        let none = try await client().multiSuccess()
        XCTAssertEqual(none.statusCode, 204)
        guard case .status204 = none.body else { return XCTFail("\(none.body)") }
    }

    func testDocumentedErrorsCarryTheParsedBody() async throws {
        // A range with a JSON body.
        Stub.state.respond(404, headers: ["X-Why": "gone"], body: #"{"f1":"x"}"#)
        do {
            _ = try await client().multiSuccess()
            XCTFail("expected an APIError")
        } catch let error as APIError {
            XCTAssertEqual(error.statusCode, 404)
            XCTAssertEqual(error.headers["x-why"], "gone")
            XCTAssertEqual(String(decoding: error.body, as: UTF8.self), #"{"f1":"x"}"#)
            XCTAssertEqual((error.parsed as? Big)?.f1, "x")
        }
        // An exact status with a text body.
        Stub.state.respond(503, body: "busy")
        do {
            _ = try await client().multiSuccess()
            XCTFail("expected an APIError")
        } catch let error as APIError {
            XCTAssertEqual(error.parsed as? String, "busy")
        }
        // `default` without a body: parsed stays nil.
        Stub.state.respond(500, body: "boom")
        do {
            _ = try await client().multiSuccess()
            XCTFail("expected an APIError")
        } catch let error as APIError {
            XCTAssertEqual(error.statusCode, 500)
            XCTAssertNil(error.parsed)
            XCTAssertEqual(String(decoding: error.body, as: UTF8.self), "boom")
        }
        // A documented error body that does not decode is still an APIError.
        Stub.state.respond(400, body: "not json")
        do {
            _ = try await client().multiSuccess()
            XCTFail("expected an APIError")
        } catch let error as APIError {
            XCTAssertNil(error.parsed)
        }
    }

    func testUndocumentedStatusesAreUnexpected() async throws {
        // `manyInputs` documents only 200.
        for status in [201, 404, 500] {
            Stub.state.respond(status, body: "x")
            do {
                _ = try await client().manyInputs(a: "a", b: 1, q1: "1", q2: "2", q3: "3", q4: "4", xTrace: "t")
                XCTFail("expected an error")
            } catch let error as UnexpectedStatusError {
                XCTAssertEqual(error.statusCode, status)
                XCTAssertEqual(String(decoding: error.body, as: UTF8.self), "x")
            }
        }
    }

    func testASuccessBodyThatDoesNotDecodeIsADecodeError() async throws {
        Stub.state.respond(200, body: #"{"name": 1}"#)
        do {
            _ = try await client().multiSuccess()
            XCTFail("expected a DecodeError")
        } catch let error as DecodeError {
            XCTAssertEqual(error.statusCode, 200)
            XCTAssertEqual(String(decoding: error.body, as: UTF8.self), #"{"name": 1}"#)
            XCTAssertTrue(error.underlying is DecodingError)
        }
    }

    func testBasicAuthIsBase64OfUserAndPassword() async throws {
        Stub.state.respond(200, body: #"{"name":"n"}"#)
        _ = try await client().manyInputs(a: "a", b: 1, q1: "1", q2: "2", q3: "3", q4: "4", xTrace: "t")
        XCTAssertEqual(Stub.state.last.header("Authorization"), "Basic dTpw")
        // The URL: path parameters escaped, queries listed, the optional one left out.
        XCTAssertEqual(Stub.state.last.url.path, "/api/many/a/1")
        XCTAssertEqual(Stub.state.last.query, ["q1=1", "q2=2", "q3=3", "q4=4"])
        XCTAssertEqual(Stub.state.last.header("X-Trace"), "t")
    }

    func testPathValuesAreEscapedPerSegment() async throws {
        _ = try? await client().manyInputs(a: "a b/c;d", b: 1, q1: "é&=", q2: "", q3: "~-._", q4: "+", xTrace: "t")
        XCTAssertEqual(Stub.state.last.url.absoluteString, "http://stub.test/api/many/a%20b%2Fc%3Bd/1?q1=%C3%A9%26%3D&q2=&q3=~-._&q4=%2B")
    }

    func testUrlencodedBodies() async throws {
        Stub.state.respond(204)
        try await client().submitForm(body: SubmitFormBody(name: "a b&c", tags: ["x", "y z"], count: 3, active: true))
        XCTAssertEqual(Stub.state.last.header("Content-Type"), "application/x-www-form-urlencoded")
        XCTAssertEqual(Stub.state.last.text, "name=a+b%26c&tags=x&tags=y+z&count=3&active=true")
        try await client().submitForm(body: SubmitFormBody(name: "n"))
        XCTAssertEqual(Stub.state.last.text, "name=n")
    }

    func testObjectParametersAreSortedByName() async throws {
        Stub.state.respond(204)
        try await client().queryStyles(
            maybe: nil, flat: QueryStylesFlat(m: 3, n: "z"), extra: ["b": "2", "a": "1"])
        XCTAssertEqual(Stub.state.last.query.sorted(), ["a=1", "b=2", "m=3", "n=z"])
    }

    func testRequestOptionsReachEveryMethod() async throws {
        Stub.state.respond(204)
        try await client().submitForm(
            body: SubmitFormBody(name: "n"),
            options: RequestOptions(headers: ["Content-Type": "text/x-other"], timeout: .seconds(9)))
        // The call's headers also replace the operation's content type.
        XCTAssertEqual(Stub.state.last.header("Content-Type"), "text/x-other")
        XCTAssertEqual(Stub.state.last.timeout, 9)
    }
}
