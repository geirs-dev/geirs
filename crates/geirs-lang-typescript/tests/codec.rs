//! The `plain` `CodecContract` snippets, exactly as a transport receives
//! them.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

mod common;

use geirs_core::{BodyKind, Primitive, StringFormat, TypeRef};
use geirs_plugin::PartKind;
use geirs_testkit::normalize_fixture_by_name;

#[test]
fn json_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    let t = common::ts_target("fetch", "gen", "");
    common::with_ctx(&ir, &t, |cx| {
        let codec = cx.codec();
        // `Credentials` is a runtime name: the model is `CredentialsModel`.
        let cred = TypeRef::named("Credentials");
        let e = codec.encode_json(cx, &cred, "args.body");
        assert_eq!(e.code, "JSON.stringify(encodeCredentialsModel(args.body))");
        assert_eq!(
            e.imports,
            ["encodeCredentialsModel from @model:Credentials"]
        );
        assert!(!e.fallible);
        let d = codec.decode_json(cx, &cred, "text");
        assert_eq!(d.code, "decodeCredentialsModel(parseJson(text), \"$\")");
        assert!(d.fallible);
        assert!(
            d.imports
                .contains(&"parseJson from @src:runtime/codec".to_owned())
        );
        let d = codec.decode_json(cx, &TypeRef::nullable(TypeRef::array(cred.clone())), "t");
        assert_eq!(
            d.code,
            "asNullable(parseJson(t), \"$\", arrayOf(decodeCredentialsModel))"
        );
        let any = codec.decode_json(cx, &TypeRef::json_value(), "t");
        assert_eq!(any.code, "asAny(parseJson(t), \"$\")");
        // Primitives encode as themselves.
        let s = codec.encode_json(cx, &TypeRef::string(), "v");
        assert_eq!(s.code, "JSON.stringify(v)");
        assert_eq!(cx.codec().json_media_type(), "application/json");
        assert!(codec.validate(cx, &cred, "v").is_none());
    });
}

#[test]
fn text_snippets() {
    let ir = normalize_fixture_by_name("params-styles").unwrap();
    let t = common::ts_target("fetch", "gen", "");
    common::with_ctx(&ir, &t, |cx| {
        let codec = cx.codec();
        let int = TypeRef::Primitive(Primitive::Integer {
            bits: 64,
            signed: true,
        });
        assert_eq!(codec.encode_text(cx, &int, "x").code, "String(x)");
        assert_eq!(codec.encode_text(cx, &TypeRef::string(), "x").code, "x");
        assert_eq!(
            codec
                .encode_text(cx, &TypeRef::Primitive(Primitive::Bool), "x")
                .code,
            "String(x)"
        );
        let d = codec.decode_text(cx, &int, "h");
        assert_eq!(d.code, "asInt64(Number(h), \"$\")");
        assert!(d.fallible);
        let b = codec.decode_text(cx, &TypeRef::Primitive(Primitive::Bool), "h");
        assert_eq!(b.code, "asBoolean(h === \"true\", \"$\")");
        // An enum parameter is its wire value.
        let op = ir.operations.iter().find(|o| o.id == "get_item").unwrap();
        let format = op.params.iter().find(|p| p.wire_name == "format").unwrap();
        assert_eq!(codec.encode_text(cx, &format.ty, "v").code, "v");
    });
    let dt = TypeRef::Primitive(Primitive::String {
        format: Some(StringFormat::DateTime),
    });
    let t = common::ts_target("fetch", "gen", "datetime = \"date\"");
    common::with_ctx(&ir, &t, |cx| {
        assert_eq!(cx.codec().encode_text(cx, &dt, "d").code, "fromDate(d)");
        assert_eq!(
            cx.codec().decode_text(cx, &dt, "h").code,
            "asDateTimeDate(h, \"$\")"
        );
    });
    let t = common::ts_target("fetch", "gen", "");
    common::with_ctx(&ir, &t, |cx| {
        assert_eq!(cx.codec().encode_text(cx, &dt, "d").code, "d");
        assert_eq!(
            cx.codec().decode_text(cx, &dt, "h").code,
            "asDateTime(h, \"$\")"
        );
    });
}

#[test]
fn form_snippets() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    let t = common::ts_target("fetch", "gen", "");
    common::with_ctx(&ir, &t, |cx| {
        let codec = cx.codec();
        let upload = ir.operations.iter().find(|o| o.id == "upload").unwrap();
        let BodyKind::Multipart {
            id: Some(id),
            parts,
        } = &upload.body.as_ref().unwrap().contents[0].kind
        else {
            panic!("multipart body");
        };
        let file = parts.iter().find(|p| p.wire_name == "file").unwrap();
        assert_eq!(codec.form_field(cx, id, file, "form").code, "form.file");
        let dry = parts.iter().find(|p| p.wire_name == "dry_run").unwrap();
        assert_eq!(codec.form_field(cx, id, dry, "form").code, "form.dryRun");
        let p = codec.form_part(cx, file, "v");
        assert_eq!(p.kind, PartKind::File);
        assert_eq!(p.value.code, "v");
        assert_eq!(p.content_type.as_deref(), Some("application/zip"));
        let p = codec.form_part(cx, dry, "v");
        assert_eq!(p.kind, PartKind::Text);
        assert_eq!(p.value.code, "String(v)");
        let inline = ir
            .operations
            .iter()
            .find(|o| o.id == "inline_upload")
            .unwrap();
        let BodyKind::Multipart { parts, .. } = &inline.body.as_ref().unwrap().contents[0].kind
        else {
            panic!("multipart body");
        };
        let files = parts.iter().find(|p| p.wire_name == "files").unwrap();
        assert_eq!(codec.form_part(cx, files, "item").kind, PartKind::File);
        let meta = parts.iter().find(|p| p.wire_name == "meta").unwrap();
        let p = codec.form_part(cx, meta, "m");
        assert_eq!(p.kind, PartKind::Json);
        assert_eq!(
            p.value.code,
            "JSON.stringify(encodeInlineUploadRequestMeta(m))"
        );
    });
}
