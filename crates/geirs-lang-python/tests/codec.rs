//! The pydantic `CodecContract` snippets, exactly as a transport receives
//! them. `toolchain.rs` type-checks the same snippets in each unit's
//! `smoke.py`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::{BodyKind, Ir, Primitive, StringFormat, TypeId, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind};
use geirs_testkit::generate::{spec_ir, target, with_codec};
use geirs_testkit::normalize_fixture_by_name;

fn with_ctx(ir: &Ir, options: &str, f: impl FnOnce(&EmitCtx, &dyn CodecContract)) {
    let lang = &geirs_lang_python::PYTHON;
    let t = target(
        "python",
        "pydantic2",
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
        assert_eq!(
            e.code,
            "TypeAdapter[Credentials](Credentials).dump_json(body, by_alias=True, exclude_unset=True)"
        );
        assert!(e.fallible);
        assert_eq!(e.imports, ["from pydantic import TypeAdapter"]);
        assert_eq!(e.code.models().len(), 2);
        let d = codec.decode_json(cx, &ty, "data");
        assert_eq!(
            d.code,
            "TypeAdapter[Credentials](Credentials).validate_json(data)"
        );
        assert!(d.fallible);
        // Nullable lists, as a transport passes a nullable array body.
        let nested = TypeRef::nullable(TypeRef::array(ty.clone()));
        let d = codec.decode_json(cx, &nested, "b");
        assert_eq!(
            d.code,
            "TypeAdapter[list[Credentials] | None](list[Credentials] | None).validate_json(b)"
        );
        assert_eq!(codec.json_media_type(), "application/json");
        // Nothing here mentions an HTTP library.
        assert!(!e.code.to_string().contains("httpx") && !d.code.to_string().contains("aiohttp"));
        // Validation is off by default.
        assert!(codec.validate(cx, &ty, "body").is_none());
    });
    with_ctx(&ir, "validation = \"on\"", |cx, codec| {
        let v = codec
            .validate(cx, &TypeRef::named("Credentials"), "body")
            .unwrap();
        assert_eq!(
            v.code,
            "TypeAdapter[Credentials](Credentials).validate_python(body)"
        );
        assert!(v.fallible);
    });
}

#[test]
fn nullable_string_aliases_are_annotated() {
    let ir = spec_ir(include_str!("recursive_aliases.yaml"));
    with_ctx(&ir, "", |cx, codec| {
        let decode = |ty: TypeRef| codec.decode_json(cx, &ty, "b").code.to_string();
        assert_eq!(
            decode(TypeRef::nullable(TypeRef::named("Dates"))),
            "TypeAdapter[Dates | None](typing.Annotated[Dates | None, None]).validate_json(b)"
        );
        let e = codec.encode_json(cx, &TypeRef::nullable(TypeRef::named("Outline")), "x");
        assert!(
            e.imports.contains(&"import typing".to_owned()),
            "{:?}",
            e.imports
        );
        assert_eq!(
            decode(TypeRef::named("Dates")),
            "TypeAdapter[Dates](Dates).validate_json(b)"
        );
        assert_eq!(
            decode(TypeRef::nullable(TypeRef::array(TypeRef::named("Dates")))),
            "TypeAdapter[list[Dates] | None](list[Dates] | None).validate_json(b)"
        );
        assert_eq!(
            decode(TypeRef::nullable(TypeRef::named("Summary"))),
            "TypeAdapter[Summary | None](Summary | None).validate_json(b)"
        );
    });
}

#[test]
fn text_snippets() {
    let ir = normalize_fixture_by_name("params-styles").unwrap();
    with_ctx(&ir, "", |cx, codec| {
        let s = codec.encode_text(cx, &TypeRef::Primitive(Primitive::Bool), "flag");
        assert_eq!(s.code, "to_text(flag)");
        assert!(!s.fallible);
        assert_eq!(s.imports, ["from ._model_runtime import to_text"]);
        let int = TypeRef::Primitive(Primitive::Integer {
            bits: 32,
            signed: true,
        });
        let s = codec.decode_text(cx, &int, "header");
        assert_eq!(s.code, "TypeAdapter[int](int).validate_strings(header)");
        assert!(s.fallible);
        let dt = TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::DateTime),
        });
        let s = codec.decode_text(cx, &dt, "h");
        assert_eq!(
            s.code,
            "TypeAdapter[pydantic.AwareDatetime](pydantic.AwareDatetime).validate_strings(h)"
        );
        assert!(s.imports.contains(&"import pydantic".to_owned()));
    });
    // `datetime = "string"` keeps plain strings.
    with_ctx(&ir, "datetime = \"string\"", |cx, codec| {
        let dt = TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::DateTime),
        });
        assert_eq!(
            codec.decode_text(cx, &dt, "h").code,
            "TypeAdapter[str](str).validate_strings(h)"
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
        assert_eq!(p.value.code, "to_upload(value)");
        assert_eq!(p.value.imports, ["from ._model_runtime import to_upload"]);
        assert_eq!(p.content_type.as_deref(), Some("application/zip"));
        let name = parts.iter().find(|p| p.wire_name == "name").unwrap();
        let p = codec.form_part(cx, name, "value");
        assert_eq!(p.kind, PartKind::Text);
        assert_eq!(p.value.code, "to_text(value)");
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
        assert!(
            p.value
                .code
                .to_string()
                .ends_with(".dump_json(value, by_alias=True, exclude_unset=True)"),
            "{}",
            p.value.code
        );
        assert!(p.value.fallible);
    });
}
