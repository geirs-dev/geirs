//! The jackson `CodecContract` snippets, exactly as a transport receives them.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::{Ir, Primitive, StringFormat, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind};
use geirs_testkit::generate::{target, with_codec};
use geirs_testkit::normalize_fixture_by_name;

fn with_ctx(ir: &Ir, options: &str, f: impl FnOnce(&EmitCtx, &dyn CodecContract)) {
    let lang = &geirs_lang_java::JAVA;
    let t = target("java", "jackson", "none", options);
    with_codec(lang, ir, &t, f);
}

#[test]
fn json_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let creds = TypeRef::named("Credentials");
        let e = codec.encode_json(cx, &creds, "body");
        assert_eq!(e.code, "GeirsJson.toBytes(body.toJson())");
        assert!(!e.fallible);
        assert!(e.imports.is_empty());
        let d = codec.decode_json(cx, &creds, "bytes");
        assert_eq!(
            d.code,
            "GeirsJson.fromBytes(bytes, Credentials::decodeJson)"
        );
        assert!(d.fallible);
        let list = TypeRef::nullable(TypeRef::array(creds.clone()));
        assert_eq!(
            codec.decode_json(cx, &list, "b").code,
            "GeirsJson.fromBytes(b, GeirsJson.decodeNullable(GeirsJson.decodeList(Credentials::decodeJson)))"
        );
        assert_eq!(
            codec.encode_json(cx, &list, "v").code,
            "GeirsJson.toBytes(GeirsJson.encodeNullable(GeirsJson.encodeList(Credentials::toJson)).encode(v))"
        );
        assert_eq!(codec.json_media_type(), "application/json");
        assert!(codec.validate(cx, &creds, "body").is_none());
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
    let uuid = TypeRef::Primitive(Primitive::String {
        format: Some(StringFormat::Uuid),
    });
    let int = TypeRef::Primitive(Primitive::Integer {
        bits: 32,
        signed: true,
    });
    with_ctx(&ir, "", |cx, codec| {
        let e = codec.encode_text(cx, &uuid, "id");
        assert_eq!(e.code, "GeirsJson.toText(GeirsJson.encodeUuid(id))");
        assert!(!e.fallible);
        let d = codec.decode_text(cx, &uuid, "s");
        assert_eq!(d.code, "GeirsJson.fromText(s, GeirsJson::decodeUuid)");
        assert!(d.fallible);
        assert_eq!(
            codec.encode_text(cx, &int, "n").code,
            "GeirsJson.toText(GeirsJson.encodeInt32(n))"
        );
    });
    with_ctx(&ir, "uuid = \"string\"", |cx, codec| {
        assert_eq!(
            codec.decode_text(cx, &uuid, "s").code,
            "GeirsJson.fromText(s, GeirsJson::decodeString)"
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
            assert!(
                f.code.to_string().starts_with("form.") && f.code.to_string().ends_with("()"),
                "{}",
                f.code
            );
            let p = codec.form_part(cx, part, "v");
            match p.kind {
                PartKind::File => assert_eq!(p.value.code, "v"),
                PartKind::Text => {
                    assert!(
                        p.value.code.to_string().starts_with("GeirsJson.toText("),
                        "{}",
                        p.value.code
                    );
                }
                PartKind::Json => {
                    assert!(
                        p.value.code.to_string().starts_with("GeirsJson.toBytes("),
                        "{}",
                        p.value.code
                    );
                }
            }
            kinds.push(p.kind);
        }
        assert!(kinds.contains(&PartKind::File), "{kinds:?}");
    });
}

#[test]
fn any_values_are_json_nodes() {
    let ir = normalize_fixture_by_name("params-styles").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let any = TypeRef::Primitive(Primitive::JsonValue);
        assert_eq!(
            codec.decode_json(cx, &any, "b").code,
            "GeirsJson.fromBytes(b, GeirsJson::decodeAny)"
        );
        assert_eq!(
            codec.encode_json(cx, &any, "v").code,
            "GeirsJson.toBytes(GeirsJson.encodeAny(v))"
        );
    });
}
