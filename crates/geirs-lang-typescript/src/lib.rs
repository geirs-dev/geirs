//! The TypeScript language plugin (`language = "typescript"`), its model
//! backends `plain` (declarations and per-type codecs, no dependency),
//! `zod` and `valibot` (the same models plus a schema per type) and its
//! `fetch` transport (`transport = "fetch"`).
//!
//! | Module | Role |
//! |---|---|
//! | [`naming`] | [`TsNaming`]: `PascalCase` types, `camelCase` members and functions, escapes |
//! | [`types`] | [`TsTypes`]: `TypeRef` → TypeScript type |
//! | [`options`] | [`TsOptions`]: `package`, `version`, `module`, `target`, `datetime` |
//! | [`imports`] | the import syntax of `TypeExpr`/`Snippet` imports and how a file writes them |
//! | [`layout`] | the split plan: which types share a model module (language-neutral) |
//! | [`fmt`] | width-aware layout, so the output is already what Biome writes |
//! | [`plain`] | [`PlainBackend`] and [`PlainCodec`] |
//! | [`schema`] | [`ZodBackend`], [`ValibotBackend`] and [`SchemaCodec`]: the plain models plus a schema per type (`Pet`, or `zPet` / `vPet` with `schema_names = "prefixed"`) |
//! | [`fetch`] | [`FetchBackend`]: one module per operation, a tiny client config, an opt-in aggregate |
//! | [`queries`] | TanStack Query and Pinia Colada helpers over the `fetch` operations |
//! | [`project`] | `package.json`, `tsconfig.json`, `eslint.config.js`, `biome.json`, `src/index.ts` |
//! | [`roundtrip`], [`conformance`] | generators of the test runners |
//!
//! # Generated package
//!
//! ```text
//! package.json            ESM only, "sideEffects": false, exports: . ./client ./models ./models/* ./operations ./operations/*
//! tsconfig.json           strict, noUncheckedIndexedAccess, exactOptionalPropertyTypes, verbatimModuleSyntax, …
//! eslint.config.js        typescript-eslint strictTypeChecked + stylisticTypeChecked
//! biome.json              the formatter settings
//! src/index.ts            models (zod / valibot: the schemas, with their types and codecs) + runtime API (no operations)
//! src/models/<unit>.ts    types and codecs; src/models/index.ts re-exports them
//! src/schemas/<unit>.ts   zod / valibot models: one schema per type; src/schemas/index.ts re-exports them
//! src/runtime/*.ts        codec.ts, base64.ts, files.ts (models); validation.ts, zod.ts or valibot.ts (schemas);
//!                         http.ts, errors.ts, auth.ts, params.ts, form.ts (client)
//! src/security.ts         Credentials and the security schemes (client)
//! src/operations/<op>.ts  one function per operation; src/operations/index.ts re-exports them
//! src/client.ts           createApiClient: every operation bound to one client (the non-lazy path)
//! ```

#![forbid(unsafe_code)]

#[cfg(feature = "test-support")]
pub mod conformance;
pub mod docs;
pub mod fetch;
pub mod fmt;
pub mod imports;
pub mod layout;
pub mod naming;
pub mod options;
pub mod plain;
pub mod project;
pub mod queries;
#[cfg(feature = "test-support")]
pub mod roundtrip;
pub mod schema;
pub mod types;

use geirs_plugin::{
    CommentStyle, EmitCtx, Formatter, LanguagePlugin, ModelBackend, Naming, Output, Result,
    Template, TransportBackend, TypeMapper, format_with,
};

pub use fetch::FetchBackend;
pub use naming::TsNaming;
pub use options::TsOptions;
pub use plain::{PlainBackend, PlainCodec};
pub use queries::{PINIA_COLADA, PiniaColada, TANSTACK_QUERY, TanstackQuery};
pub use schema::{SchemaCodec, ValibotBackend, ZodBackend};
pub use types::TsTypes;

/// The TypeScript language plugin.
#[derive(Debug, Clone, Copy, Default)]
pub struct TypeScriptLanguage;

/// The registered instance.
pub static TYPESCRIPT: TypeScriptLanguage = TypeScriptLanguage;

static MODEL_BACKENDS: &[&dyn ModelBackend] = &[&PlainBackend, &ZodBackend, &ValibotBackend];
static TRANSPORT_BACKENDS: &[&dyn TransportBackend] = &[&FetchBackend];

static TEMPLATES: &[Template] = &[
    Template {
        name: "typescript/eslint.config.js.jinja",
        source: include_str!("../templates/typescript/eslint.config.js.jinja"),
    },
    Template {
        name: "typescript/index.ts.jinja",
        source: include_str!("../templates/typescript/index.ts.jinja"),
    },
];

impl LanguagePlugin for TypeScriptLanguage {
    fn id(&self) -> &'static str {
        "typescript"
    }

    fn description(&self) -> &'static str {
        "TypeScript npm package with ESM, tree-shakeable modules, a strict tsconfig, and ESLint and Biome configs, formatted with Biome"
    }

    fn naming(&self) -> &dyn Naming {
        &TsNaming
    }

    fn type_mapper(&self) -> &dyn TypeMapper {
        &TsTypes
    }

    fn model_backends(&self) -> &[&'static dyn ModelBackend] {
        MODEL_BACKENDS
    }

    fn transport_backends(&self) -> &[&'static dyn TransportBackend] {
        TRANSPORT_BACKENDS
    }

    fn options_schema(&self) -> schemars::Schema {
        schemars::schema_for!(TsOptions)
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn comment_style(&self, path: &str) -> Option<CommentStyle> {
        if path.ends_with(".ts") || path.ends_with(".js") {
            Some(CommentStyle::Line("//"))
        } else {
            None
        }
    }

    fn emit_project(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        project::emit(cx, out)
    }

    fn format(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        // The generator writes Biome's layout already (the compile test
        // checks it), so this pass changes nothing; it keeps hand-edited
        // templates formatted. The flags repeat `biome.json`.
        let biome = Formatter {
            program: "biome",
            in_place: BIOME_WRITE_ARGS,
            stdin: BIOME_ARGS,
            keep_paths: false,
        };
        format_with(cx, out, &biome, |p| p.ends_with(".ts"));
        Ok(())
    }
}

/// `biome format` reading stdin, with the settings of the generated
/// `biome.json`.
pub const BIOME_ARGS: &[&str] = &[
    "format",
    "--stdin-file-path=index.ts",
    "--indent-style=space",
    "--indent-width=2",
    "--line-width=100",
    "--javascript-formatter-quote-style=double",
    "--trailing-commas=all",
    "--semicolons=always",
];

/// `biome format` rewriting the files it is given, with the same settings.
pub const BIOME_WRITE_ARGS: &[&str] = &[
    "format",
    "--write",
    "--indent-style=space",
    "--indent-width=2",
    "--line-width=100",
    "--javascript-formatter-quote-style=double",
    "--trailing-commas=all",
    "--semicolons=always",
];
