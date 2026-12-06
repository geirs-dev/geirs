//! The `dataclasses` `CodecContract` snippets, exactly as a transport
//! receives them. `toolchain.rs` type-checks the same snippets in each
//! unit's `smoke.py`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::{BodyKind, Ir, Primitive, StringFormat, TypeId, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind};
use geirs_testkit::generate::{target, with_codec};
use geirs_testkit::normalize_fixture_by_name;

const RUNTIME: &str = "from . import _model_runtime";

fn with_ctx(ir: &Ir, options: &str, f: impl FnOnce(&EmitCtx, &dyn CodecContract)) {
    let lang = &geirs_lang_python::PYTHON;
    let t = target(
        "python",
        "dataclasses",
        "none",
        &format!("package = \"pkg\"\n{options}"),
    );
    with_codec(lang, ir, &t, f);
}

#[test]
fn json_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let ty = TypeRef::named("Credentials");
        let e = codec.encode_json(cx, &ty, "body");
        assert_eq!(e.code, "_model_runtime.encode_json(body)");
        assert!(e.fallible);
        assert_eq!(e.imports, [RUNTIME]);
        let d = codec.decode_json(cx, &ty, "data");
        assert_eq!(
            d.code,
            "_model_runtime.decode_json(data, Credentials.from_json_value)"
        );
        assert!(d.fallible);
        assert_eq!(d.imports, [RUNTIME]);
        assert_eq!(d.code.models().len(), 1);
        // Nullable lists, as a transport passes a nullable array body.
        let nested = TypeRef::nullable(TypeRef::array(ty.clone()));
        let d = codec.decode_json(cx, &nested, "b");
        assert_eq!(
            d.code,
            "_model_runtime.decode_json(b, _model_runtime.nullable(_model_runtime.list_of(Credentials.from_json_value)))"
        );
        assert_eq!(codec.json_media_type(), "application/json");
        assert!(!e.code.to_string().contains("httpx") && !d.code.to_string().contains("pydantic"));
        assert!(codec.validate(cx, &ty, "body").is_none());
    });
    with_ctx(&ir, "validation = \"on\"", |cx, codec| {
        let v = codec
            .validate(cx, &TypeRef::named("Credentials"), "body")
            .unwrap();
        assert_eq!(v.code, "_model_runtime.validate(body)");
        assert!(v.fallible);
    });
}

#[test]
fn decoders_of_every_kind() {
    let ir = normalize_fixture_by_name("enums").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let d = codec.decode_json(cx, &TypeRef::named("Priority"), "x");
        assert_eq!(
            d.code,
            "_model_runtime.decode_json(x, _model_runtime.int_enum(Priority))"
        );
        let d = codec.decode_json(cx, &TypeRef::named("Closed"), "x");
        assert_eq!(
            d.code,
            "_model_runtime.decode_json(x, _model_runtime.str_enum(Closed))"
        );
        let map = TypeRef::Map {
            values: Box::new(TypeRef::Primitive(Primitive::JsonValue)),
        };
        assert_eq!(
            codec.decode_json(cx, &map, "x").code,
            "_model_runtime.decode_json(x, _model_runtime.dict_of(_model_runtime.decode_any))"
        );
    });
    let ir = normalize_fixture_by_name("tagged-union-internal-inferred").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let d = codec.decode_json(cx, &TypeRef::named("Shape"), "x");
        assert_eq!(d.code, "_model_runtime.decode_json(x, decode_shape)");
        assert_eq!(d.imports, [RUNTIME]);
        assert_eq!(d.code.models().len(), 1);
    });
}

#[test]
fn text_snippets() {
    let ir = normalize_fixture_by_name("params-styles").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let s = codec.encode_text(cx, &TypeRef::Primitive(Primitive::Bool), "flag");
        assert_eq!(s.code, "_model_runtime.to_text(flag)");
        assert!(!s.fallible);
        assert_eq!(s.imports, [RUNTIME]);
        let int = TypeRef::Primitive(Primitive::Integer {
            bits: 32,
            signed: true,
        });
        let s = codec.decode_text(cx, &int, "header");
        assert_eq!(
            s.code,
            "_model_runtime.decode_text(header, _model_runtime.decode_int)"
        );
        assert!(s.fallible);
        let dt = TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::DateTime),
        });
        let s = codec.decode_text(cx, &dt, "h");
        assert_eq!(
            s.code,
            "_model_runtime.decode_text(h, _model_runtime.decode_datetime)"
        );
    });
    with_ctx(&ir, "datetime = \"string\"", |cx, codec| {
        let dt = TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::DateTime),
        });
        assert_eq!(
            codec.decode_text(cx, &dt, "h").code,
            "_model_runtime.decode_text(h, _model_runtime.decode_str)"
        );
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
        assert_eq!(codec.form_field(cx, &form, file, "form").code, "form.file");
        let p = codec.form_part(cx, file, "value");
        assert_eq!(p.kind, PartKind::File);
        assert_eq!(p.value.code, "_model_runtime.to_upload(value)");
        assert_eq!(p.value.imports, [RUNTIME]);
        assert_eq!(p.content_type.as_deref(), Some("application/zip"));
        let name = parts.iter().find(|p| p.wire_name == "name").unwrap();
        let p = codec.form_part(cx, name, "value");
        assert_eq!(p.kind, PartKind::Text);
        assert_eq!(p.value.code, "_model_runtime.to_text(value)");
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
        assert_eq!(p.value.code, "_model_runtime.encode_json(value)");
        assert!(p.value.fallible);
    });
}
