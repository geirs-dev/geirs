//! The Java round-trip runner: one class per generated package, in that
//! package (`GeirsJson` is package-private), that reads a round-trip case
//! file (`geirs_testkit::roundtrip` format) and checks every case, and a
//! driver that runs them all in one JVM.
//!
//! ```text
//! <pkg>/GeirsRoundTrip.java     one `case` per type: TypeId → decoder, encoder, unknown check
//! geirs/harness/RoundTrips.java main(<dir>): runs every runner on <dir>/<pkg>.json
//! ```
//!
//! Each case is decoded from JSON bytes with the model's codec and
//! re-encoded; the result is compared semantically (key order ignored,
//! numbers by value). Named types are also read and written through a plain
//! `ObjectMapper` (`convertValue` / `valueToTree`), which goes through the
//! models' `@JsonCreator` / `@JsonValue`.

use geirs_core::{Ir, TypeKind};
use geirs_plugin::Naming;

use crate::JavaNaming;
use crate::jackson::{Flavor, fallback_class};

/// One generated package under test.
#[derive(Debug)]
pub struct Entry<'a> {
    pub ir: &'a Ir,
    /// The Java package (`fx.enums`).
    pub package: String,
    /// The Jackson version the package was generated for.
    pub jackson: Flavor,
}

/// The semantic JSON comparison the runners use (Java source of a static
/// method `same(JsonNode, JsonNode)`).
pub(crate) const SAME: &str = r#"    static boolean same(com.fasterxml.jackson.databind.JsonNode a, com.fasterxml.jackson.databind.JsonNode b) {
        if (a.isNumber() && b.isNumber()) {
            return a.decimalValue().compareTo(b.decimalValue()) == 0;
        }
        if (a.isObject() && b.isObject()) {
            if (a.size() != b.size()) {
                return false;
            }
            for (java.util.Map.Entry<String, com.fasterxml.jackson.databind.JsonNode> e : a.properties()) {
                com.fasterxml.jackson.databind.JsonNode other = b.get(e.getKey());
                if (other == null || !same(e.getValue(), other)) {
                    return false;
                }
            }
            return true;
        }
        if (a.isArray() && b.isArray()) {
            if (a.size() != b.size()) {
                return false;
            }
            for (int i = 0; i < a.size(); i++) {
                if (!same(a.get(i), b.get(i))) {
                    return false;
                }
            }
            return true;
        }
        return a.equals(b);
    }
"#;

const RUNNER_HEAD: &str = r#"// Round-trip runner (generated for tests).
package __PACKAGE__;

@SuppressWarnings("deprecation")
public final class GeirsRoundTrip {
    private GeirsRoundTrip() {}

__SAME__
    private static <T> void check(
            com.fasterxml.jackson.databind.JsonNode c,
            GeirsJson.Decoder<T> decoder,
            GeirsJson.Encoder<T> encoder,
            Class<?> type,
            java.util.function.Predicate<Object> isUnknown) throws Exception {
        String expect = GeirsJson.stringValue(c.get("expect"));
        com.fasterxml.jackson.databind.JsonNode json = c.get("json");
        com.fasterxml.jackson.databind.JsonNode want = c.has("encoded") ? c.get("encoded") : json;
        byte[] input = GeirsJson.MAPPER.writeValueAsBytes(json);
        T decoded;
        try {
            decoded = GeirsJson.fromBytes(input, decoder);
        } catch (JsonDecodeException e) {
            if (expect.equals("decode_error")) {
                if (type != null) {
                    try {
                        GeirsJson.MAPPER.convertValue(json, type);
                    } catch (RuntimeException expected) {
                        return;
                    }
                    throw new IllegalStateException("ObjectMapper decoded what the codec rejects");
                }
                return;
            }
            throw new IllegalStateException("decode failed: " + e.getMessage(), e);
        }
        if (expect.equals("decode_error")) {
            throw new IllegalStateException("expected a decode error, decoded " + decoded);
        }
        if (expect.equals("unknown_preserved") && (isUnknown == null || !isUnknown.test(decoded))) {
            throw new IllegalStateException("expected the unknown variant, got " + decoded);
        }
        com.fasterxml.jackson.databind.JsonNode back = GeirsJson.MAPPER.readTree(GeirsJson.toBytes(encoder.encode(decoded)));
        if (!same(back, want)) {
            throw new IllegalStateException("re-encoded as " + back + ", expected " + want);
        }
        if (type != null) {
            Object viaMapper = GeirsJson.MAPPER.convertValue(json, type);
            if (!viaMapper.equals(decoded)) {
                throw new IllegalStateException("ObjectMapper decoded " + viaMapper + ", the codec " + decoded);
            }
            com.fasterxml.jackson.databind.JsonNode written = GeirsJson.MAPPER.valueToTree(decoded);
            if (!same(written, want)) {
                throw new IllegalStateException("ObjectMapper wrote " + written + ", expected " + want);
            }
        }
    }

    /** Runs every case of the file; prints failures, returns their number. */
    public static int run(java.nio.file.Path file) throws Exception {
        com.fasterxml.jackson.databind.JsonNode all = GeirsJson.MAPPER.readTree(java.nio.file.Files.readAllBytes(file));
        int passed = 0;
        int failed = 0;
        for (com.fasterxml.jackson.databind.JsonNode t : all) {
            String type = GeirsJson.stringValue(t.get("type"));
            for (com.fasterxml.jackson.databind.JsonNode c : t.get("cases")) {
                try {
                    dispatch(type, c);
                    passed++;
                } catch (Exception e) {
                    failed++;
                    System.out.println("FAIL __PACKAGE__ " + type + " " + GeirsJson.stringValue(c.get("name")) + ": " + e);
                }
            }
        }
        System.out.println("__PACKAGE__: " + passed + " passed, " + failed + " failed");
        return failed;
    }

    private static void dispatch(String type, com.fasterxml.jackson.databind.JsonNode c) throws Exception {
        switch (type) {
"#;

const RUNNER_TAIL: &str = r#"            default:
                throw new IllegalStateException("unknown type " + type);
        }
    }
}
"#;

/// The source of `<package>/GeirsRoundTrip.java` for `entry`.
pub fn runner(entry: &Entry) -> String {
    let naming = JavaNaming;
    let mut arms = String::new();
    for (id, def) in &entry.ir.types {
        if def.usage.form && !def.usage.json {
            continue;
        }
        let name = naming.type_name(&def.name);
        let unknown = match fallback_class(&naming, def) {
            Some(u) => format!("v -> v instanceof {name}.{u}"),
            None => "null".to_owned(),
        };
        let class = match &def.kind {
            TypeKind::Struct(_)
            | TypeKind::Alias(_)
            | TypeKind::Enum(_)
            | TypeKind::TaggedUnion(_)
            | TypeKind::Tuple(_)
            | TypeKind::UntaggedUnion(_) => format!("{name}.class"),
        };
        arms.push_str(&format!(
            "            case {}:\n                check(c, {name}::decodeJson, {name}::toJson, {class}, {unknown});\n                break;\n",
            naming.string_literal(id.as_str())
        ));
    }
    entry.jackson.adapt(&format!(
        "{}{arms}{RUNNER_TAIL}",
        RUNNER_HEAD
            .replace("__PACKAGE__", &entry.package)
            .replace("__SAME__", SAME)
    ))
}

/// The source of the driver `geirs/harness/RoundTrips.java`: `main(dir)`
/// runs the runner of every package on `<dir>/<package>.json`.
pub fn driver(entries: &[Entry]) -> String {
    let mut calls = String::new();
    for e in entries {
        calls.push_str(&format!(
            "        failed += {}.GeirsRoundTrip.run(dir.resolve({}));\n",
            e.package,
            JavaNaming.string_literal(&format!("{}.json", e.package))
        ));
    }
    format!(
        "// Round-trip driver (generated for tests).\npackage geirs.harness;\n\npublic final class RoundTrips {{\n    private RoundTrips() {{}}\n\n    public static void main(String[] args) throws Exception {{\n        java.nio.file.Path dir = java.nio.file.Path.of(args[0]);\n        int failed = 0;\n{calls}        System.exit(failed == 0 ? 0 : 1);\n    }}\n}}\n"
    )
}
