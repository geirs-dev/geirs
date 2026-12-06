// Shapes no fixture reaches (urlsession_specs/edges.yaml): reserved and
// duplicated argument names, a model named like the client, multipart bodies
// with files, forms from models, deprecated models and operations.

import Foundation
import XCTest
import __MODULE__
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

final class EdgesTests: XCTestCase {
    override func setUp() {
        Stub.state.reset()
    }

    func testAModelNamedLikeTheClientMakesTheClientTakeANumber() async throws {
        // `Client` is the model; the client is `Client2`.
        let client = Client2(baseURL: stubBase, session: stubSession())
        Stub.state.respond(200, body: #"{"name":"n"}"#)
        let model: Client = try await client.getClient()
        XCTAssertEqual(model.name, "n")
        // The error model (`ApiError`) is not the client's `APIError`.
        Stub.state.respond(409, body: #"{"code":7}"#)
        do {
            _ = try await client.getClient()
            XCTFail("expected an APIError")
        } catch let error as APIError {
            XCTAssertEqual((error.parsed as? ApiError)?.code, 7)
        }
    }

    func testReservedAndDuplicatedArgumentNames() async throws {
        let client = Client2(
            baseURL: stubBase, session: stubSession(),
            credentials: Credentials(apiKeys: ["key_query": "kq"]))
        Stub.state.respond(200, body: "null")
        let result = try await client.getThing(
            type: .a, id: 1, id2: 2, url: "https://example.com/x y", ctx: try XCTUnwrap(DateTime(rfc3339: "2024-01-02T03:04:05+02:00")),
            options_: "o", body_: "b", form_: "f", encodeText: "e", default: "d", in: "i",
            ids: [1, nil, 3], maybe: nil, when: "2024-01-02", shape: nil,
            options: RequestOptions(headers: ["X-Call": "1"]))
        XCTAssertNil(result)
        let r = Stub.state.last
        XCTAssertEqual(r.url.path, "/api/things/a/1")
        XCTAssertEqual(
            r.query.sorted(),
            [
                "body=b", "default=d", "encodeText=e", "form=f", "id=2", "ids=1,3", "in=i", "key=kq",
                "options=o", "url=https%3A%2F%2Fexample.com%2Fx%20y",
            ])
        XCTAssertEqual(r.header("ctx"), "2024-01-02T03:04:05+02:00")
        XCTAssertEqual(r.header("X-Call"), "1")
        XCTAssertEqual(r.header("Cookie"), "when=2024-01-02")
    }

    func testInlineMultipartBodiesWithFiles() async throws {
        let client = Client2(baseURL: stubBase, session: stubSession())
        Stub.state.respond(204)
        try await client.upload(
            body: UploadBody(
                file: FileUpload(data: Data([1, 2, 3]), fileName: "a \"b\".bin", contentType: "image/png"),
                note: "hi",
                when: try XCTUnwrap(DateTime(rfc3339: "2024-01-02T03:04:05Z")),
                tags: ["x", "y"]))
        let r = Stub.state.last
        let contentType = try XCTUnwrap(r.header("Content-Type"))
        XCTAssertTrue(contentType.hasPrefix("multipart/form-data; boundary=geirs-"), contentType)
        let boundary = String(contentType.dropFirst("multipart/form-data; boundary=".count))
        let text = String(decoding: r.body, as: UTF8.self)
        XCTAssertTrue(text.hasPrefix("--\(boundary)\r\n"))
        XCTAssertTrue(text.hasSuffix("\r\n--\(boundary)--\r\n"))
        XCTAssertTrue(
            text.contains("Content-Disposition: form-data; name=\"file\"; filename=\"a \\\"b\\\".bin\"\r\nContent-Type: image/png\r\n\r\n"),
            text)
        XCTAssertTrue(text.contains("name=\"note\"\r\n\r\nhi\r\n"), text)
        XCTAssertTrue(text.contains("name=\"when\"\r\n\r\n2024-01-02T03:04:05Z\r\n"), text)
        XCTAssertEqual(text.components(separatedBy: "name=\"tags\"").count - 1, 2)
        XCTAssertEqual(r.body.range(of: Data([13, 10, 13, 10, 1, 2, 3, 13, 10])) != nil, true)
    }

    func testSeveralRequestContentsGiveSeveralMethods() async throws {
        let client = Client2(baseURL: stubBase, session: stubSession())
        Stub.state.respond(200, body: "done")
        let text = try await client.putSettings(form: Settings(name: .value("n"), level: 2, flags: [true, false]))
        XCTAssertEqual(text, "done")
        XCTAssertEqual(Stub.state.last.header("Content-Type"), "application/x-www-form-urlencoded")
        XCTAssertEqual(Stub.state.last.text, "name=n&level=2&flags=true&flags=false")
        _ = try await client.putSettingsMultipart(form: Blob(data: Data([5]), label: "l"))
        XCTAssertTrue(try XCTUnwrap(Stub.state.last.header("Content-Type")).hasPrefix("multipart/form-data"))
        XCTAssertTrue(Stub.state.last.text.contains("name=\"label\"\r\n\r\nl\r\n"))
        XCTAssertTrue(Stub.state.last.text.contains("name=\"data\"\r\nContent-Type: application/octet-stream\r\n\r\n"))
    }

    func testDeclaredSuccessHeadersWithoutABody() async throws {
        let client = Client2(baseURL: stubBase, session: stubSession())
        Stub.state.respond(201, headers: ["Location": "/blobs/1"])
        let response = try await client.postBlob(body: Blob(label: "x"))
        XCTAssertEqual(response.statusCode, 201)
        XCTAssertEqual(response.headers["location"], "/blobs/1")
        guard case .status201 = response.body else { return XCTFail("\(response.body)") }
    }

    func testARecursiveUntaggedUnionDecodesInLinearTime() async throws {
        let client = Client2(baseURL: stubBase, session: stubSession())
        var json = #"{"v":0,"w":0}"#
        for _ in 0..<24 {
            json = #"{"v":0,"w":0,"next":"# + json + "}"
        }
        Stub.state.respond(200, body: json)
        let start = Date()
        var depth = 0
        var tree = try await client.getTree()
        while true {
            guard case .bigTree(let big) = tree else { return XCTFail("not a BigTree") }
            depth += 1
            guard let next = big.next else { break }
            tree = next
        }
        XCTAssertEqual(depth, 25)
        XCTAssertLessThan(Date().timeIntervalSince(start), 5)
    }
}
