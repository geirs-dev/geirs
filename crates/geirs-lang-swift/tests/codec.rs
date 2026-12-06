//! The codable `CodecContract` snippets, exactly as a transport receives them.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::{Ir, Primitive, StringFormat, TypeId, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind};
use geirs_testkit::generate::{target, with_codec};
use geirs_testkit::normalize_fixture_by_name;

fn with_ctx(ir: &Ir, options: &str, f: impl FnOnce(&EmitCtx, &dyn CodecContract)) {
    let lang = &geirs_lang_swift::SWIFT;
    let t = target("swift", "codable", "none", options);
    with_codec(lang, ir, &t, f);
}

#[test]
fn json_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let pet = TypeRef::named("Credentials");
        let e = codec.encode_json(cx, &pet, "body");
        assert_eq!(e.code, "try JSONEncoder().encode(body)");
        assert!(e.fallible);
        assert_eq!(e.imports, ["Foundation"]);
        let d = codec.decode_json(cx, &pet, "bytes");
        assert_eq!(
            d.code,
            "try JSONDecoder().decode(Credentials.self, from: bytes)"
        );
        assert!(d.fallible);
        let d = codec.decode_json(cx, &TypeRef::nullable(TypeRef::array(pet.clone())), "b");
        assert_eq!(
            d.code,
            "try JSONDecoder().decode([Credentials]?.self, from: b)"
        );
        assert_eq!(codec.json_media_type(), "application/json");
        assert!(codec.validate(cx, &pet, "body").is_none());
    });
    with_ctx(&ir, "validation = \"on\"", |cx, codec| {
        assert!(
            codec
                .validate(cx, &TypeRef::named("Credentials"), "body")
                .is_none()
        );
    });
}

#[test]
fn text_snippets() {
    let ir = normalize_fixture_by_name("params-styles").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let uuid = TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::Uuid),
        });
        let e = codec.encode_text(cx, &uuid, "id");
        assert_eq!(e.code, "try encodeText(id)");
        assert!(e.fallible);
        let d = codec.decode_text(cx, &uuid, "s");
        assert_eq!(d.code, "try decodeText(UUID.self, from: s)");
        assert_eq!(d.imports, ["Foundation"]);
    });
    with_ctx(&ir, "uuid = \"string\"", |cx, codec| {
        let uuid = TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::Uuid),
        });
        assert_eq!(
            codec.decode_text(cx, &uuid, "s").code,
            "try decodeText(String.self, from: s)"
        );
    });
}

#[test]
fn form_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    let op = ir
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
    let (schema, parts) = op;
    with_ctx(&ir, "", |cx, codec| {
        let mut kinds = Vec::new();
        for part in &parts {
            let f = codec.form_field(cx, &schema, part, "form");
            assert!(f.code.to_string().starts_with("form."), "{}", f.code);
            let p = codec.form_part(cx, part, "v");
            match p.kind {
                PartKind::File => assert_eq!(p.value.code, "v"),
                PartKind::Text => assert_eq!(p.value.code, "try encodeText(v)"),
                PartKind::Json => assert_eq!(p.value.code, "try JSONEncoder().encode(v)"),
            }
            kinds.push(p.kind);
        }
        assert!(kinds.contains(&PartKind::File), "{kinds:?}");
    });
    let _ = TypeId::new("x");
}
