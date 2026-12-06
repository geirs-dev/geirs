//! The kotlinx-serialization `CodecContract` snippets, exactly as a
//! transport receives them.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::{Ir, Primitive, StringFormat, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind};
use geirs_testkit::generate::{target, with_codec};
use geirs_testkit::normalize_fixture_by_name;

fn with_ctx(ir: &Ir, options: &str, f: impl FnOnce(&EmitCtx, &dyn CodecContract)) {
    let lang = &geirs_lang_kotlin::KOTLIN;
    let t = target("kotlin", "kotlinx-serialization", "none", options);
    with_codec(lang, ir, &t, f);
}

#[test]
fn json_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let creds = TypeRef::named("Credentials");
        let e = codec.encode_json(cx, &creds, "body");
        assert_eq!(
            e.code,
            "defaultJson.encodeToString(Credentials.serializer(), body)"
        );
        assert!(e.fallible);
        let d = codec.decode_json(cx, &creds, "bytes");
        assert_eq!(
            d.code,
            "defaultJson.decodeFromString(Credentials.serializer(), bytes)"
        );
        let d = codec.decode_json(cx, &TypeRef::nullable(TypeRef::array(creds.clone())), "b");
        assert_eq!(
            d.code,
            "defaultJson.decodeFromString(ListSerializer(Credentials.serializer()).nullable, b)"
        );
        // Imports for a file other than `Models.kt` (a transport's client).
        assert_eq!(
            d.imports,
            [
                "kotlinx.serialization.builtins.ListSerializer",
                "kotlinx.serialization.builtins.nullable"
            ]
        );
        assert!(e.imports.is_empty(), "{:?}", e.imports);
        let s = codec.encode_text(
            cx,
            &TypeRef::Primitive(Primitive::String { format: None }),
            "v",
        );
        assert_eq!(s.imports, ["kotlinx.serialization.builtins.serializer"]);
        assert_eq!(codec.json_media_type(), "application/json");
        assert!(codec.validate(cx, &creds, "body").is_none());
    });
}

#[test]
fn text_snippets() {
    let ir = normalize_fixture_by_name("params-styles").unwrap();
    let uuid = TypeRef::Primitive(Primitive::String {
        format: Some(StringFormat::Uuid),
    });
    with_ctx(&ir, "", |cx, codec| {
        let e = codec.encode_text(cx, &uuid, "id");
        assert_eq!(e.code, "encodeText(UuidSerializer, id)");
        assert!(e.fallible);
        let d = codec.decode_text(cx, &uuid, "s");
        assert_eq!(d.code, "decodeText(UuidSerializer, s)");
        assert_eq!(d.imports, ["java.util.UUID"]);
        let map = TypeRef::Map {
            values: Box::new(TypeRef::Primitive(Primitive::Integer {
                bits: 32,
                signed: false,
            })),
        };
        assert_eq!(
            codec.encode_text(cx, &map, "m").code,
            "encodeText(MapSerializer(String.serializer(), UInt.serializer()), m)"
        );
    });
    with_ctx(&ir, "uuid = \"string\"", |cx, codec| {
        assert_eq!(
            codec.decode_text(cx, &uuid, "s").code,
            "decodeText(String.serializer(), s)"
        );
    });
}

#[test]
fn form_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    let (schema, parts) = ir
        .operations
        .iter()
        .find_map(|o| {
            o.body.as_ref().and_then(|b| {
                b.contents.iter().find_map(|c| match &c.kind {
                    geirs_core::BodyKind::Multipart { id, parts } => {
                        id.clone().map(|s| (s, parts.clone()))
                    }
                    _ => None,
                })
            })
        })
        .unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let mut kinds = Vec::new();
        for part in &parts {
            let f = codec.form_field(cx, &schema, part, "form");
            assert!(f.code.to_string().starts_with("form."), "{}", f.code);
            let p = codec.form_part(cx, part, "v");
            match p.kind {
                PartKind::File => assert_eq!(p.value.code, "v"),
                PartKind::Text => {
                    assert!(
                        p.value.code.to_string().starts_with("encodeText("),
                        "{}",
                        p.value.code
                    )
                }
                PartKind::Json => assert!(
                    p.value
                        .code
                        .to_string()
                        .starts_with("defaultJson.encodeToString("),
                    "{}",
                    p.value.code
                ),
            }
            kinds.push(p.kind);
        }
        assert!(kinds.contains(&PartKind::File), "{kinds:?}");
    });
}
