//! The `encoding-json-v2` `CodecContract` snippets, exactly as a transport
//! receives them.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::{BodyKind, Ir, Primitive, TypeId, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind};
use geirs_testkit::generate::{target, with_codec};
use geirs_testkit::normalize_fixture_by_name;

fn with_ctx(ir: &Ir, options: &str, f: impl FnOnce(&EmitCtx, &dyn CodecContract)) {
    let lang = &geirs_lang_go::GO;
    let t = target(
        "go",
        "encoding-json-v2",
        "none",
        &format!("module = \"example.com/gen\"\n{options}"),
    );
    with_codec(lang, ir, &t, f);
}

#[test]
fn json_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let cred = TypeRef::named("Credentials");
        let e = codec.encode_json(cx, &cred, "body");
        assert_eq!(e.code, "encodeJSON(body)");
        assert!(e.imports.is_empty());
        assert!(e.fallible);
        let d = codec.decode_json(cx, &cred, "data");
        assert_eq!(d.code, "decodeJSON[Credentials](data)");
        assert!(d.fallible);
        assert!(d.imports.is_empty());
        let d = codec.decode_json(cx, &TypeRef::nullable(TypeRef::array(cred.clone())), "b");
        assert_eq!(d.code, "decodeJSON[*[]Credentials](b)");
        let any = codec.decode_json(cx, &TypeRef::json_value(), "b");
        assert_eq!(any.code, "decodeJSON[jsontext.Value](b)");
        assert_eq!(any.imports, ["encoding/json/jsontext"]);
        assert_eq!(cx.codec().json_media_type(), "application/json");
        // Validation is not implemented: never a check.
        assert!(codec.validate(cx, &cred, "body").is_none());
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
        let s = codec.encode_text(cx, &TypeRef::Primitive(Primitive::Bool), "flag");
        assert_eq!(s.code, "encodeText(flag)");
        assert!(s.fallible);
        let s = codec.decode_text(
            cx,
            &TypeRef::Primitive(Primitive::Integer {
                bits: 32,
                signed: true,
            }),
            "header",
        );
        assert_eq!(s.code, "decodeText[int32](header)");
        let dt = TypeRef::Primitive(Primitive::String {
            format: Some(geirs_core::StringFormat::DateTime),
        });
        let s = codec.decode_text(cx, &dt, "h");
        assert_eq!(s.code, "decodeText[time.Time](h)");
        assert_eq!(s.imports, ["time"]);
    });
    with_ctx(&ir, "uuid = \"google\"", |cx, codec| {
        let u = TypeRef::Primitive(Primitive::String {
            format: Some(geirs_core::StringFormat::Uuid),
        });
        let s = codec.decode_text(cx, &u, "h");
        assert_eq!(s.code, "decodeText[uuid.UUID](h)");
        assert_eq!(s.imports, ["github.com/google/uuid"]);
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
        assert_eq!(codec.form_field(cx, &form, file, "form").code, "form.File");
        let dry = parts.iter().find(|p| p.wire_name == "dry_run").unwrap();
        assert_eq!(codec.form_field(cx, &form, dry, "f").code, "f.DryRun");
        let p = codec.form_part(cx, file, "value");
        assert_eq!(p.kind, PartKind::File);
        assert_eq!(p.value.code, "value");
        assert_eq!(p.content_type.as_deref(), Some("application/zip"));
        let name = parts.iter().find(|p| p.wire_name == "name").unwrap();
        let p = codec.form_part(cx, name, "value");
        assert_eq!(p.kind, PartKind::Text);
        assert_eq!(p.value.code, "encodeText(value)");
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
        assert_eq!(p.value.code, "encodeJSON(value)");
        assert!(p.value.imports.is_empty());
    });
}
