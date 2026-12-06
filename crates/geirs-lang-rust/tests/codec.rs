//! The serde `CodecContract` snippets, exactly as a transport receives them.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::{BodyKind, Ir, Primitive, TypeId, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind};
use geirs_testkit::generate::{target, with_codec};
use geirs_testkit::normalize_fixture_by_name;

fn with_ctx(ir: &Ir, options: &str, f: impl FnOnce(&EmitCtx, &dyn CodecContract)) {
    let lang = &geirs_lang_rust::RUST;
    let t = target("rust", "serde", "none", options);
    with_codec(lang, ir, &t, f);
}

#[test]
fn json_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let pet = TypeRef::named("Credentials");
        let e = codec.encode_json(cx, &pet, "body");
        assert_eq!(e.code, "serde_json::to_vec(&body)");
        assert!(e.fallible);
        let d = codec.decode_json(cx, &pet, "bytes");
        assert_eq!(d.code, "serde_json::from_slice::<Credentials>(&bytes)");
        assert!(d.imports.is_empty());
        assert_eq!(d.code.models().len(), 1);
        let d = codec.decode_json(cx, &TypeRef::nullable(TypeRef::array(pet.clone())), "b");
        assert_eq!(
            d.code,
            "serde_json::from_slice::<Option<Vec<Credentials>>>(&b)"
        );
        assert_eq!(cx.codec().json_media_type(), "application/json");
        // Validation is off by default.
        assert!(codec.validate(cx, &pet, "body").is_none());
    });
    with_ctx(&ir, "validation = \"on\"", |cx, codec| {
        let v = codec
            .validate(cx, &TypeRef::named("Credentials"), "body")
            .unwrap();
        assert_eq!(v.code, "crate::model_runtime::Validate::validate(&body)");
    });
}

#[test]
fn text_snippets() {
    let ir = normalize_fixture_by_name("params-styles").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let s = codec.encode_text(cx, &TypeRef::Primitive(Primitive::Bool), "flag");
        assert_eq!(s.code, "crate::model_runtime::to_text(&flag)");
        let s = codec.decode_text(
            cx,
            &TypeRef::Primitive(Primitive::Integer {
                bits: 32,
                signed: true,
            }),
            "header",
        );
        assert_eq!(s.code, "crate::model_runtime::from_text::<i32>(&header)");
    });
}

#[test]
fn multipart_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    let upload = ir.operations.iter().find(|o| o.id == "upload").unwrap();
    let BodyKind::Multipart { id, parts } = &upload.body.as_ref().unwrap().contents[0].kind else {
        panic!()
    };
    let form = id.clone().unwrap();
    assert_eq!(form, TypeId::from("UploadForm"));
    with_ctx(&ir, "", |cx, codec| {
        let file = parts.iter().find(|p| p.wire_name == "file").unwrap();
        assert_eq!(codec.form_field(cx, &form, file, "form").code, "&form.file");
        let p = codec.form_part(cx, file, "value");
        assert_eq!(p.kind, PartKind::File);
        assert_eq!(p.value.code, "value");
        assert_eq!(p.content_type.as_deref(), Some("application/zip"));
        let name = parts.iter().find(|p| p.wire_name == "name").unwrap();
        let p = codec.form_part(cx, name, "value");
        assert_eq!(p.kind, PartKind::Text);
        assert_eq!(p.value.code, "crate::model_runtime::to_text(value)");
    });
    let inline = ir
        .operations
        .iter()
        .find(|o| o.id == "inline_upload")
        .unwrap();
    let BodyKind::Multipart { parts, .. } = &inline.body.as_ref().unwrap().contents[0].kind else {
        panic!()
    };
    with_ctx(&ir, "", |cx, codec| {
        let files = parts.iter().find(|p| p.wire_name == "files").unwrap();
        assert_eq!(codec.form_part(cx, files, "item").kind, PartKind::File);
        let meta = parts.iter().find(|p| p.wire_name == "meta").unwrap();
        let p = codec.form_part(cx, meta, "value");
        assert_eq!(p.kind, PartKind::Json);
        assert_eq!(p.value.code, "serde_json::to_vec(value)");
    });
}

#[test]
fn time_values_outside_structs_use_the_runtime_codec() {
    let ir = normalize_fixture_by_name("acme").unwrap();
    let dt = TypeRef::array(TypeRef::Primitive(Primitive::String {
        format: Some(geirs_core::StringFormat::DateTime),
    }));
    with_ctx(&ir, "datetime = \"time\"", |cx, codec| {
        assert_eq!(
            codec.encode_json(cx, &dt, "v").code,
            "serde_json::to_vec(&crate::model_runtime::timefmt::Ser(&v))"
        );
        assert_eq!(
            codec.decode_json(cx, &dt, "b").code,
            "serde_json::from_slice::<crate::model_runtime::timefmt::De<Vec<time::OffsetDateTime>>>(&b).map(|v| v.0)"
        );
    });
    // The same goes for scalar text (query parameters, headers): the `time`
    // crate's serde format is not RFC 3339.
    let one = TypeRef::Primitive(Primitive::String {
        format: Some(geirs_core::StringFormat::DateTime),
    });
    with_ctx(&ir, "datetime = \"time\"", |cx, codec| {
        assert_eq!(
            codec.encode_text(cx, &one, "v").code,
            "crate::model_runtime::to_text(&crate::model_runtime::timefmt::Ser(&v))"
        );
        assert_eq!(
            codec.decode_text(cx, &one, "h").code,
            "crate::model_runtime::from_text::<crate::model_runtime::timefmt::De<time::OffsetDateTime>>(&h).map(|v| v.0)"
        );
    });
    with_ctx(&ir, "", |cx, codec| {
        assert_eq!(
            codec.encode_text(cx, &one, "v").code,
            "crate::model_runtime::to_text(&v)"
        );
    });
}
