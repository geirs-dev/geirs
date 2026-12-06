//! The Swift round-trip runner: one SwiftPM package whose test targets (one
//! per generated package) read a round-trip case file
//! (`geirs_testkit::roundtrip` format) and check every case. `swift test`
//! runs them all in one build.
//!
//! ```text
//! <harness>/Package.swift                          depends on every generated package by path
//! <harness>/Tests/<T>/Support.swift                JSON value type + the checker (same for all)
//! <harness>/Tests/<T>/RoundTripTests.swift         one `switch` arm per type: TypeId → Module.Name
//! <harness>/Tests/<T>/cases.json                   the cases
//! ```
//!
//! The runner has its own JSON value type, so it does not rely on the
//! generated runtime. It compares semantically (key order ignored, numbers
//! by value). Strings that are UUIDs compare case-insensitively:
//! Foundation's `UUID` writes upper-case digits (`uuid = "string"` keeps
//! the original text).

use geirs_core::Ir;
use geirs_plugin::Naming;

use crate::SwiftNaming;
use crate::codable::fallback_case;

/// One generated package under test.
#[derive(Debug)]
pub struct Entry<'a> {
    pub ir: &'a Ir,
    /// The module (and library) name of the generated package.
    pub module: String,
    /// Where the package is, relative to the harness directory
    /// (`../fx-enums`); its last component is the package identity.
    pub package_path: String,
    /// The name of the test target (`FxEnumsTests`).
    pub test_target: String,
    /// The contents of the case file (`cases.json`).
    pub cases_json: String,
}

/// The JSON value type of the runners (round-trip and conformance): it does
/// not rely on the generated runtime. `same` compares semantically.
pub(crate) const JSON_VALUE: &str = r#"enum GeirsJSON: Codable, Equatable {
    case null
    case bool(Bool)
    case int(Int64)
    case double(Double)
    case string(String)
    case array([GeirsJSON])
    case object([String: GeirsJSON])

    struct Key: CodingKey {
        var stringValue: String
        var intValue: Int? { nil }
        init(stringValue: String) { self.stringValue = stringValue }
        init?(intValue: Int) { return nil }
    }

    init(from decoder: any Decoder) throws {
        if let keyed = try? decoder.container(keyedBy: Key.self) {
            var object: [String: GeirsJSON] = [:]
            for key in keyed.allKeys {
                object[key.stringValue] = try keyed.decode(GeirsJSON.self, forKey: key)
            }
            self = .object(object)
            return
        }
        if var unkeyed = try? decoder.unkeyedContainer() {
            var array: [GeirsJSON] = []
            while !unkeyed.isAtEnd {
                array.append(try unkeyed.decode(GeirsJSON.self))
            }
            self = .array(array)
            return
        }
        let c = try decoder.singleValueContainer()
        if c.decodeNil() {
            self = .null
        } else if let value = try? c.decode(Bool.self) {
            self = .bool(value)
        } else if let value = try? c.decode(Int64.self) {
            self = .int(value)
        } else if let value = try? c.decode(Double.self) {
            self = .double(value)
        } else {
            self = .string(try c.decode(String.self))
        }
    }

    func encode(to encoder: any Encoder) throws {
        switch self {
        case .null:
            var c = encoder.singleValueContainer()
            try c.encodeNil()
        case .bool(let value):
            var c = encoder.singleValueContainer()
            try c.encode(value)
        case .int(let value):
            var c = encoder.singleValueContainer()
            try c.encode(value)
        case .double(let value):
            var c = encoder.singleValueContainer()
            try c.encode(value)
        case .string(let value):
            var c = encoder.singleValueContainer()
            try c.encode(value)
        case .array(let value):
            var c = encoder.unkeyedContainer()
            for element in value {
                try c.encode(element)
            }
        case .object(let value):
            var c = encoder.container(keyedBy: Key.self)
            for (key, element) in value {
                try c.encode(element, forKey: Key(stringValue: key))
            }
        }
    }

    static func looksLikeUUID(_ text: String) -> Bool {
        let scalars = Array(text.unicodeScalars)
        guard scalars.count == 36 else { return false }
        for (index, scalar) in scalars.enumerated() {
            if [8, 13, 18, 23].contains(index) {
                if scalar != "-" { return false }
            } else if !scalar.properties.isASCIIHexDigit {
                return false
            }
        }
        return true
    }

    /// Semantic equality: key order ignored, numbers by value.
    static func same(_ a: GeirsJSON, _ b: GeirsJSON) -> Bool {
        switch (a, b) {
        case (.null, .null):
            return true
        case (.bool(let x), .bool(let y)):
            return x == y
        case (.int(let x), .int(let y)):
            return x == y
        case (.int(let x), .double(let y)):
            return Double(x) == y
        case (.double(let x), .int(let y)):
            return x == Double(y)
        case (.double(let x), .double(let y)):
            return x == y
        case (.string(let x), .string(let y)):
            if x == y { return true }
            return looksLikeUUID(x) && looksLikeUUID(y) && x.lowercased() == y.lowercased()
        case (.array(let x), .array(let y)):
            return x.count == y.count && zip(x, y).allSatisfy { same($0, $1) }
        case (.object(let x), .object(let y)):
            return x.count == y.count && x.allSatisfy { key, value in
                y[key].map { same(value, $0) } ?? false
            }
        default:
            return false
        }
    }
}
"#;

const SUPPORT_HEAD: &str = r#"// Round-trip runner (generated for tests).

import Foundation
import XCTest

"#;

const SUPPORT_TAIL: &str = r#"struct GeirsCase: Decodable {
    let name: String
    let json: GeirsJSON
    let expect: String
    let encoded: GeirsJSON?
}

struct GeirsTypeCases: Decodable {
    let type: String
    let cases: [GeirsCase]
}

struct GeirsFailure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

enum GeirsRT {
    /// Reads `cases.json` next to `file` and runs `dispatch` on every case.
    static func run(file: String, _ dispatch: (String, GeirsCase) throws -> Void) throws {
        let url = URL(fileURLWithPath: file).deletingLastPathComponent().appendingPathComponent("cases.json")
        let files = try JSONDecoder().decode([GeirsTypeCases].self, from: Data(contentsOf: url))
        var passed = 0
        var failures: [String] = []
        for typeCases in files {
            for testCase in typeCases.cases {
                do {
                    try dispatch(typeCases.type, testCase)
                    passed += 1
                } catch {
                    failures.append("FAIL \(typeCases.type) \(testCase.name): \(error)")
                }
            }
        }
        print("\(passed) passed, \(failures.count) failed")
        XCTAssertTrue(failures.isEmpty, failures.joined(separator: "\n"))
    }

    static func check<T: Codable>(_ type: T.Type, _ testCase: GeirsCase, isUnknown: ((T) -> Bool)? = nil) throws {
        let input = try JSONEncoder().encode(testCase.json)
        let decoded: T
        do {
            decoded = try JSONDecoder().decode(T.self, from: input)
        } catch {
            if testCase.expect == "decode_error" {
                return
            }
            throw GeirsFailure("decode failed: \(error)")
        }
        if testCase.expect == "decode_error" {
            throw GeirsFailure("expected a decode error, decoded \(decoded)")
        }
        if testCase.expect == "unknown_preserved" {
            guard let isUnknown, isUnknown(decoded) else {
                throw GeirsFailure("expected the unknown case, got \(decoded)")
            }
        }
        let output = try JSONEncoder().encode(decoded)
        let back = try JSONDecoder().decode(GeirsJSON.self, from: output)
        let want = testCase.encoded ?? testCase.json
        guard GeirsJSON.same(back, want) else {
            throw GeirsFailure("re-encoded as \(back), expected \(want)")
        }
    }
}
"#;

fn support() -> String {
    format!("{SUPPORT_HEAD}{JSON_VALUE}\n{SUPPORT_TAIL}")
}

fn tests_file(entry: &Entry) -> String {
    let naming = SwiftNaming;
    let module = &entry.module;
    let mut arms = String::new();
    for (id, def) in &entry.ir.types {
        if def.usage.form && !def.usage.json {
            continue;
        }
        let name = {
            let n = naming.type_name(&def.name);
            if def.deprecated { format!("_{n}") } else { n }
        };
        let id = naming.string_literal(id.as_str());
        match fallback_case(&naming, def) {
            Some(unknown) => arms.push_str(&format!(
                "            case {id}:\n                try GeirsRT.check({module}.{name}.self, testCase, isUnknown: {{ if case .{unknown} = $0 {{ return true }} else {{ return false }} }})\n"
            )),
            None => arms.push_str(&format!(
                "            case {id}:\n                try GeirsRT.check({module}.{name}.self, testCase)\n"
            )),
        }
    }
    format!(
        "// Round-trip runner (generated for tests).\n\nimport XCTest\n@testable import {module}\n\nfinal class {target}: XCTestCase {{\n    func testRoundTrip() throws {{\n        try GeirsRT.run(file: #filePath) {{ typeId, testCase in\n            switch typeId {{\n{arms}            default:\n                throw GeirsFailure(\"unknown type \\(typeId)\")\n            }}\n        }}\n    }}\n}}\n",
        target = entry.test_target,
    )
}

/// `(path, content)` of the harness package for `entries`.
pub fn harness(entries: &[Entry]) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut deps = String::new();
    let mut targets = String::new();
    for e in entries {
        let identity = e
            .package_path
            .rsplit('/')
            .next()
            .unwrap_or(&e.package_path)
            .to_lowercase();
        deps.push_str(&format!("        .package(path: {:?}),\n", e.package_path));
        targets.push_str(&format!(
            "        .testTarget(\n            name: {t:?},\n            dependencies: [.product(name: {m:?}, package: {identity:?})],\n            path: \"Tests/{t}\",\n            exclude: [\"cases.json\"]\n        ),\n",
            t = e.test_target,
            m = e.module,
        ));
        files.push((format!("Tests/{}/Support.swift", e.test_target), support()));
        files.push((
            format!("Tests/{}/RoundTripTests.swift", e.test_target),
            tests_file(e),
        ));
        files.push((
            format!("Tests/{}/cases.json", e.test_target),
            e.cases_json.clone(),
        ));
    }
    let package = format!(
        "// swift-tools-version: 6.0\nimport PackageDescription\n\nlet package = Package(\n    name: \"geirs-roundtrip\",\n    platforms: [.macOS(.v10_15)],\n    dependencies: [\n{deps}    ],\n    targets: [\n{targets}    ],\n    swiftLanguageModes: [.v6]\n)\n"
    );
    files.push(("Package.swift".to_owned(), package));
    files
}
