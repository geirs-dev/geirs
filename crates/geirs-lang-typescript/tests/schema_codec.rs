//! The `zod` / `valibot` `CodecContract`: the `plain` snippets, plus
//! `validate` when `validation = "on"`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

mod common;

use geirs_core::TypeRef;
use geirs_testkit::normalize_fixture_by_name;

#[test]
fn snippets_are_the_plain_ones_plus_validate() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    let cred = TypeRef::named("Credentials");
    let plain = common::ts_target("fetch", "gen", "");
    let (enc, dec) = common::with_ctx(&ir, &plain, |cx| {
        (
            cx.codec().encode_json(cx, &cred, "args.body"),
            cx.codec().decode_json(cx, &cred, "text"),
        )
    });
    for (models, ns) in [("zod", "z"), ("valibot", "v")] {
        let off = common::models_target(models, "fetch", "gen", "");
        common::with_ctx(&ir, &off, |cx| {
            let codec = cx.codec();
            assert_eq!(codec.encode_json(cx, &cred, "args.body"), enc);
            assert_eq!(codec.decode_json(cx, &cred, "text"), dec);
            assert!(
                codec.validate(cx, &cred, "v").is_none(),
                "validation is off"
            );
        });
        for (names, prefix) in [("unified", ""), ("prefixed", ns)] {
            let on = common::models_target(
                models,
                "fetch",
                "gen",
                &format!("validation = \"on\"\nschema_names = \"{names}\""),
            );
            common::with_ctx(&ir, &on, |cx| {
                let codec = cx.codec();
                let v = codec.validate(cx, &cred, "args.body").unwrap();
                assert_eq!(
                    v.code,
                    format!("validateBody({prefix}CredentialsModel, args.body)")
                );
                assert!(v.fallible);
                assert_eq!(
                    v.imports,
                    [
                        format!("{prefix}CredentialsModel from @schema:Credentials"),
                        format!("validateBody from @src:runtime/{models}"),
                    ]
                );
                let list = TypeRef::nullable(TypeRef::array(cred.clone()));
                let v = codec.validate(cx, &list, "b").unwrap();
                assert_eq!(
                    v.code,
                    format!("validateBody({ns}.nullable({ns}.array({prefix}CredentialsModel)), b)")
                );
                assert!(v.imports.contains(&format!("* as {ns} from {models}")));
            });
        }
    }
}
