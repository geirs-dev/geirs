//! The `plain` model backend (`models = "plain"`): TypeScript declarations
//! plus one decoder and one encoder per type, with no runtime dependency.
//!
//! # Output
//!
//! `src/models/<unit>.ts` per unit of the split plan ([`crate::layout`]),
//! `src/models/index.ts` (a side-effect-free barrel), and the helpers in
//! `src/runtime/codec.ts` (always), `base64.ts` (raw bytes in JSON
//! models) and `files.ts` (form-only models with a file).
//!
//! Per type `X`: the declaration, `decodeX(value: unknown, path = "$"): X`
//! (throws `DecodeError` with the path of the offending value),
//! `encodeX(value: X)` (the JSON value; `Record<string, unknown>` for
//! structs and internally tagged unions), and when needed `isKnownX` (open
//! enums) and `isX` (shape guards of untagged-union variants).
//!
//! # Nullable matrix
//!
//! | presence | nullable | TypeScript | decode | encode |
//! |---|---|---|---|---|
//! | required | no | `x: T` | missing is an error | always written |
//! | required | yes | `x: T \| null` | missing → `null` | `null` written |
//! | optional | no | `x?: T` | missing or `null` → absent | absent → not written |
//! | optional | yes | `x?: T \| null` | absent, `null`, value kept apart | as decoded |
//!
//! # Shapes
//!
//! | IR | TypeScript |
//! |---|---|
//! | struct | `interface X { … }` (`readonly` for read-only fields, never encoded); `additionalProperties?: Record<string, V>` keeps extras; no fields: `Record<string, never>` |
//! | enum | literal union (`"a" \| "b"`, open: `\| (string & Record<never, never>)`) and `const X = { A: "a", … } as const` |
//! | internal union | `({ type: "a" } & A) \| { type: "b" } \| { type?: undefined; $unknown: Record<string, unknown> }` |
//! | adjacent union | `{ t: "a"; c: A } \| …` |
//! | external union | `{ tag: "A"; value: A } \| { tag: "B" } \| { tag?: undefined; $unknown: unknown }` |
//! | untagged union | `A \| B` (decode the best fit by JSON kind and known keys; encode by shape guard) |
//! | tuple | `type X = [item0: A, item1: B]` (decoded with its length checked, encoded as an array of every position) |
//! | alias | `type X = T` (index signatures for maps in recursive aliases and untagged unions) |
//! | form-only struct with a file | `interface X` with `FileUpload` fields, no codecs |

pub mod codec;
pub mod exprs;

use std::collections::{BTreeMap, BTreeSet};

use geirs_core::diag::codes;
use geirs_core::{
    EnumDef, EnumRepr, EnumValue, Feature, Field, KnownKeys, ObjectShape, Presence, Primitive,
    StructDef, TagStyle, TaggedUnionDef, TupleDef, TypeDef, TypeId, TypeKind, TypeRef,
    UntaggedUnionDef, VariantPayload,
};
use geirs_plugin::untagged::PlanOptions;
use geirs_plugin::{
    Code, CodecContract, EmitCtx, ModelBackend, ModelCap, Output, Result, Template, Validation,
};
use serde::Serialize;

pub use codec::PlainCodec;

use crate::docs;
use crate::fmt::{self, Expr, inline_object, member_texts};
use crate::imports::{self, Imports, prelude};
use crate::layout::{Layout, layout};
use crate::naming::{property_key, quote};
use crate::options::TsOptions;
use exprs::{BASE64, FILES, dec, dec_fn, enc, enc_fn, path_of, read_prop, rt, rt_type};

/// The `plain` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainBackend;

static CODEC_INSTANCE: PlainCodec = PlainCodec;

/// A template owned by the backend `$owner` whose body is shared by every
/// TypeScript model backend (`templates/<path>`, without a version line):
/// its source is the version line naming `<owner>/<name>`, then the body.
/// Each backend owns its copy (overridden and ejected on its own).
macro_rules! shared_template {
    ($owner:literal, $name:literal, $path:literal) => {
        $crate::plain::shared_template!($owner, $name, $path, "v1")
    };
    ($owner:literal, $name:literal, $path:literal, $version:literal) => {
        ::geirs_plugin::Template {
            name: concat!($owner, "/", $name),
            source: concat!(
                "{# geirs:template ",
                $owner,
                "/",
                $name,
                " ",
                $version,
                " #}\n",
                include_str!(concat!("../../templates/", $path))
            ),
        }
    };
}
pub(crate) use shared_template;

/// The templates of the models (declarations, codecs and their runtime)
/// as owned by `$owner`.
macro_rules! model_templates {
    ($owner:literal) => {
        [
            $crate::plain::shared_template!($owner, "model.ts.jinja", "models/model.ts.jinja"),
            $crate::plain::shared_template!($owner, "struct.ts.jinja", "models/struct.ts.jinja"),
            $crate::plain::shared_template!($owner, "index.ts.jinja", "models/index.ts.jinja"),
            $crate::plain::shared_template!(
                $owner,
                "runtime/codec.ts.jinja",
                "models/runtime/codec.ts.jinja",
                "v3 min v3"
            ),
            $crate::plain::shared_template!(
                $owner,
                "runtime/base64.ts.jinja",
                "models/runtime/base64.ts.jinja"
            ),
            $crate::plain::shared_template!(
                $owner,
                "runtime/files.ts.jinja",
                "models/runtime/files.ts.jinja"
            ),
        ]
    };
}
pub(crate) use model_templates;

static TEMPLATES: &[Template] = &model_templates!("plain");

/// Every type feature.
pub(crate) static SUPPORTS: &[Feature] = &[
    Feature::StringEnum,
    Feature::IntegerEnum,
    Feature::TaggedUnionInternal,
    Feature::TaggedUnionExternal,
    Feature::TaggedUnionAdjacent,
    Feature::NestedUnion,
    Feature::UntaggedUnion,
    Feature::Recursion,
    Feature::Maps,
    Feature::Tuples,
    Feature::AdditionalProperties,
    Feature::RequiredNullable,
    Feature::OptionalNullable,
    Feature::NestedNullable,
    Feature::Int64,
    Feature::UnsignedIntegers,
    Feature::SmallIntegers,
    Feature::Float32,
    Feature::DateTime,
    Feature::Date,
    Feature::Time,
    Feature::Duration,
    Feature::Uuid,
    Feature::Base64,
    Feature::BinaryInModels,
    Feature::AnyValue,
    Feature::Constraints,
    Feature::ReadOnlyFields,
    Feature::WriteOnlyFields,
    Feature::FormOnlyTypes,
];

impl ModelBackend for PlainBackend {
    fn id(&self) -> &'static str {
        "plain"
    }

    fn description(&self) -> &'static str {
        "TypeScript interfaces and types with decode and encode functions per type, one module per unit, no dependency"
    }

    fn provides(&self) -> &'static [ModelCap] {
        &[
            ModelCap::JsonCodec,
            ModelCap::TextCodec,
            ModelCap::FormModels,
            ModelCap::TriStateNull,
            ModelCap::OpenEnums,
        ]
    }

    fn supports(&self) -> &'static [Feature] {
        SUPPORTS
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn emit_models(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        emit(cx, out, "plain", false)
    }

    fn codec(&self) -> &dyn CodecContract {
        &CODEC_INSTANCE
    }
}

/// Writes the models (declarations and codecs) and their runtime with the
/// templates of backend `owner` ([`model_templates`]). `validates` is
/// `true` for a backend that implements `validation = "on"` itself
/// (otherwise `W-VALIDATION-UNSUPPORTED` when it is on).
pub(crate) fn emit(
    cx: &EmitCtx,
    out: &mut Output,
    owner: &'static str,
    validates: bool,
) -> Result<()> {
    Gen::new(cx, owner, validates)?.emit(out)
}

/// `true` for a form-only struct holding a file: it has no codecs.
pub fn is_file_form(def: &TypeDef) -> bool {
    def.usage.form
        && !def.usage.json
        && matches!(&def.kind, TypeKind::Struct(s) if s.fields.iter().any(|f| holds_bytes(&f.ty)))
}

fn holds_bytes(ty: &TypeRef) -> bool {
    let mut found = false;
    geirs_core::walk_type_ref(ty, &mut |r, _| {
        if matches!(r, TypeRef::Primitive(Primitive::Binary)) {
            found = true;
        }
    });
    found
}

#[derive(Serialize)]
struct ModelView {
    /// The file-level `no-deprecated` disable comment and the imports, each
    /// followed by a blank line.
    prelude: String,
    /// The items, separated by blank lines, without a final newline.
    body: String,
}

/// One struct, as `struct.ts.jinja` reads it.
#[derive(Serialize)]
struct StructView {
    /// The type's JSDoc block ("" for none).
    doc: String,
    name: String,
    /// No properties at all (`Record<string, never>`).
    empty: bool,
    /// The properties, the additional-properties one last.
    fields: Vec<PropertyView>,
}

/// One property of a struct, laid out by `fmt` (the layout is width-aware,
/// so the template gets finished text).
#[derive(Serialize)]
struct PropertyView {
    /// Its JSDoc block ("" for none).
    doc: String,
    /// `[readonly ]name[?]: T;`.
    decl: String,
}

#[derive(Serialize)]
struct IndexView {
    modules: Vec<String>,
}

struct Gen<'a, 'c> {
    cx: &'a EmitCtx<'c>,
    /// The backend whose templates are rendered.
    owner: &'static str,
    opts: TsOptions,
    layout: Layout,
    /// Types that need a shape guard (`isX`).
    guarded: BTreeSet<TypeId>,
}

/// What one type adds to its module.
struct Item {
    text: String,
    imports: Vec<String>,
    /// Uses a deprecated item (so the file needs the directive).
    deprecated_use: bool,
}

impl<'a, 'c> Gen<'a, 'c> {
    fn new(cx: &'a EmitCtx<'c>, owner: &'static str, validates: bool) -> Result<Self> {
        let opts: TsOptions = cx.options()?;
        if !validates && cx.common_options().validation == Validation::On {
            cx.warn(
                codes::W_VALIDATION_UNSUPPORTED,
                None,
                "the `plain` model backend does not generate validation; constraints stay in the doc comments",
            );
        }
        let layout = layout(cx);
        let guarded = guard_set(cx);
        Ok(Self {
            cx,
            owner,
            opts,
            layout,
            guarded,
        })
    }

    /// The name of one of the owner's model templates.
    fn template(&self, name: &str) -> String {
        format!("{}/{name}", self.owner)
    }

    fn emit(&self, out: &mut Output) -> Result<()> {
        self.check_names();
        let mut needs_base64 = false;
        let mut needs_files = false;
        let mut modules = Vec::new();
        for (stem, ids) in &self.layout.units {
            let path = format!("src/models/{stem}.ts");
            let mut imp = Imports::new();
            let mut items = Vec::new();
            let mut deprecated_use = false;
            for id in ids {
                let Some(def) = self.cx.ir.types.get(id) else {
                    continue;
                };
                let mut item = self.item(id, def)?;
                let after = self.cx.after_type(id, def)?;
                if !after.is_empty() {
                    item.text.push('\n');
                    item.text.push_str(&after);
                }
                deprecated_use |= item.deprecated_use;
                for i in &item.imports {
                    if let Some(p) = imports::parse(i) {
                        needs_base64 |= p.specifier == format!("@src:{BASE64}");
                        needs_files |= p.specifier == format!("@src:{FILES}");
                        if let Some(dep) = p.specifier.strip_prefix("@model:")
                            && self
                                .cx
                                .ir
                                .types
                                .get(&TypeId::new(dep))
                                .is_some_and(|d| d.deprecated)
                        {
                            deprecated_use = true;
                        }
                    }
                }
                imp.extend(&item.imports);
                items.push(item.text);
            }
            let layout = &self.layout;
            let view = ModelView {
                prelude: prelude(
                    deprecated_use,
                    &imp.render(&path, &|id| layout.module_of(id)),
                ),
                body: items.join("\n").trim_end_matches('\n').to_owned(),
            };
            out.add(
                path,
                self.cx.render(&self.template("model.ts.jinja"), &view)?,
            )?;
            modules.push(format!("./{stem}.js"));
        }
        // Transports send the file parts of form bodies as `FileUpload`.
        needs_files |= self.cx.ir.operations.iter().any(|op| {
            op.body.iter().flat_map(|b| &b.contents).any(|c| {
                matches!(
                    c.kind,
                    geirs_core::BodyKind::Multipart { .. }
                        | geirs_core::BodyKind::FormUrlEncoded { .. }
                )
            })
        });
        out.add(
            "src/models/index.ts",
            self.cx
                .render(&self.template("index.ts.jinja"), &IndexView { modules })?,
        )?;
        out.add(
            "src/runtime/codec.ts",
            self.cx
                .render(&self.template("runtime/codec.ts.jinja"), &())?,
        )?;
        if needs_base64 {
            out.add(
                "src/runtime/base64.ts",
                self.cx
                    .render(&self.template("runtime/base64.ts.jinja"), &())?,
            )?;
        }
        if needs_files {
            out.add(
                "src/runtime/files.ts",
                self.cx
                    .render(&self.template("runtime/files.ts.jinja"), &())?,
            )?;
        }
        Ok(())
    }

    /// `E-NAME-COLLISION` for TypeScript names that escaping made equal
    /// (types, and the values derived from them).
    fn check_names(&self) {
        let mut seen: BTreeMap<String, &TypeId> = BTreeMap::new();
        for (stem, ids) in &self.layout.units {
            let _ = stem;
            for id in ids {
                let name = exprs::type_name(self.cx, id);
                if let Some(other) = seen.insert(name.clone(), id) {
                    let pointer = self.cx.ir.types.get(id).map(|d| d.source.as_str());
                    self.cx.warn(
                        codes::E_NAME_COLLISION,
                        pointer,
                        format!(
                            "types `{other}` and `{id}` are both `{name}` in TypeScript (after escaping); rename one with `[targets.names]`"
                        ),
                    );
                }
            }
        }
    }

    fn item(&self, id: &TypeId, def: &TypeDef) -> Result<Item> {
        let mut imp = Vec::new();
        let name = exprs::type_name(self.cx, id);
        let mut text = String::new();
        let mut deprecated_use = def.deprecated;
        let doc = docs::lines(
            &def.doc,
            (!def.constraints.is_empty()).then_some(&def.constraints),
            None,
            def.deprecated,
        );
        match &def.kind {
            TypeKind::Struct(s) if is_file_form(def) => {
                text.push_str(&self.file_form(&name, s, &doc, &mut imp)?);
                // No codecs: a deprecated type is only declared here.
                deprecated_use = false;
            }
            TypeKind::Struct(s) => {
                deprecated_use |= s.fields.iter().any(|f| f.deprecated);
                text.push_str(&self.struct_decl(&name, s, &doc, &mut imp)?);
                text.push('\n');
                text.push_str(&self.struct_decoder(id, &name, s, &mut imp));
                text.push('\n');
                text.push_str(&self.struct_encoder(&name, s, &mut imp));
                if self.guarded.contains(id) {
                    text.push('\n');
                    text.push_str(&self.struct_guard(&name, s, &mut imp));
                }
            }
            TypeKind::Enum(e) => text.push_str(&self.enum_item(id, &name, def, e, &doc, &mut imp)),
            TypeKind::TaggedUnion(u) => {
                text.push_str(&self.tagged_union(id, &name, u, &doc, &mut imp));
            }
            TypeKind::UntaggedUnion(u) => {
                text.push_str(&self.untagged_union(id, &name, u, &doc, &mut imp));
            }
            TypeKind::Tuple(t) => {
                text.push_str(&self.tuple(id, &name, t, &doc, &mut imp));
            }
            TypeKind::Alias(a) => {
                text.push_str(&self.alias(id, &name, def, &a.target, &doc, &mut imp));
            }
        }
        Ok(Item {
            text,
            imports: imp,
            deprecated_use,
        })
    }

    // -- structs ------------------------------------------------------------

    fn field_type(&self, f: &Field, imp: &mut Vec<String>) -> Code {
        let t = self.cx.field_type_expr(f);
        imp.extend(t.imports);
        if f.nullable {
            crate::types::or_null(&t.code)
        } else {
            t.code
        }
    }

    /// The name of the property keeping additional properties (unique
    /// among the field names).
    fn rest_name(s: &StructDef) -> String {
        let names: BTreeSet<String> = s
            .fields
            .iter()
            .map(|f| crate::naming::camel(&f.name))
            .collect();
        let mut name = "additionalProperties".to_owned();
        let mut n = 2;
        while names.contains(&name) {
            name = format!("additionalProperties{n}");
            n += 1;
        }
        name
    }

    fn struct_decl(
        &self,
        name: &str,
        s: &StructDef,
        doc: &[String],
        imp: &mut Vec<String>,
    ) -> Result<String> {
        let mut fields = Vec::new();
        for f in &s.fields {
            let mut lines = docs::lines(
                &f.doc,
                (!f.constraints.is_empty()).then_some(&f.constraints),
                f.default.as_ref(),
                f.deprecated,
            );
            if f.read_only {
                if !lines.is_empty() {
                    lines.push(String::new());
                }
                lines.push("Read-only: sent by the server, never sent back.".to_owned());
            }
            if let Some(v) = &f.fixed {
                if !lines.is_empty() {
                    lines.push(String::new());
                }
                lines.push(format!(
                    "Always sent as `{}`: leave it out when building a value.",
                    fixed_literal(v)
                ));
            }
            let ty = self.field_type(f, imp);
            fields.push(PropertyView {
                doc: fmt::doc_block(1, &lines),
                decl: property_line(
                    1,
                    f.read_only,
                    &self.cx.naming().field_name(&f.name),
                    presence(f) == Presence::Optional,
                    &ty,
                ),
            });
        }
        if let Some(a) = &s.additional {
            let t = self.cx.type_expr(a);
            imp.extend(t.imports);
            fields.push(PropertyView {
                doc: fmt::doc_block(
                    1,
                    &["Properties the API description does not declare.".to_owned()],
                ),
                decl: property_line(
                    1,
                    false,
                    &Self::rest_name(s),
                    true,
                    &Code::wrap("Record<string, ", &t.code, ">"),
                ),
            });
        }
        self.render_struct(
            name,
            doc,
            s.fields.is_empty() && s.additional.is_none(),
            fields,
        )
    }

    fn render_struct(
        &self,
        name: &str,
        doc: &[String],
        empty: bool,
        fields: Vec<PropertyView>,
    ) -> Result<String> {
        let view = StructView {
            doc: fmt::doc_block(0, doc),
            name: name.to_owned(),
            empty,
            fields,
        };
        self.cx.render(&self.template("struct.ts.jinja"), &view)
    }

    fn struct_decoder(
        &self,
        _id: &TypeId,
        name: &str,
        s: &StructDef,
        imp: &mut Vec<String>,
    ) -> String {
        let mut out = decoder_signature(name);
        let cx = self.cx;
        if s.fields.is_empty() && s.additional.is_none() {
            out.push_str(&format!("  {}(value, path);\n", rt("asObject", imp)));
            out.push_str("  return {};\n}\n");
            return out;
        }
        out.push_str(&format!(
            "  const o = {}(value, path);\n",
            rt("asObject", imp)
        ));
        let mut required: Vec<(Option<String>, Expr)> = Vec::new();
        let mut later = String::new();
        let mut readonly_later = false;
        for f in &s.fields {
            let key = cx.naming().field_name(&f.name);
            let read = read_prop("o", &f.wire_name, imp);
            let p = path_of("path", &f.wire_name);
            let pointer = cx.has_pointer_override(&f.source);
            let decode = |ty: &TypeRef, v: Expr, imp: &mut Vec<String>| {
                if pointer {
                    let t = cx.field_type_expr(f);
                    imp.extend(t.imports);
                    Expr::atom(format!("{} as {}", v.flat(), t.code))
                } else {
                    dec(cx, &self.opts, ty, v, p.clone(), imp)
                }
            };
            match (presence(f), f.nullable) {
                (Presence::Required, false) => {
                    required.push((Some(key), decode(&f.ty, read, imp)));
                }
                (Presence::Required, true) => {
                    required.push((
                        Some(key),
                        decode(&TypeRef::nullable(f.ty.clone()), read, imp),
                    ));
                }
                (Presence::Optional, nullable) => {
                    readonly_later |= f.read_only;
                    let cond = if nullable {
                        format!("{} !== undefined", read.flat())
                    } else {
                        format!("{} != null", read.flat())
                    };
                    let ty = if nullable {
                        TypeRef::nullable(f.ty.clone())
                    } else {
                        f.ty.clone()
                    };
                    later.push_str(&format!("  if ({cond}) {{\n"));
                    later.push_str(&fmt::statement(
                        2,
                        &format!("out.{key} = "),
                        &decode(&ty, read, imp),
                        ";",
                    ));
                    later.push_str("  }\n");
                }
            }
        }
        if let Some(a) = &s.additional {
            let known: Vec<Expr> = s
                .fields
                .iter()
                .map(|f| Expr::atom(quote(&f.wire_name)))
                .collect();
            let f = dec_fn(cx, &self.opts, a, imp);
            later.push_str(&fmt::statement(
                1,
                "const rest = ",
                &Expr::call(
                    rt("asRest", imp),
                    vec![Expr::atom("o"), Expr::atom("path"), Expr::Array(known), f],
                ),
                ";",
            ));
            later.push_str("  if (Object.keys(rest).length > 0) {\n");
            later.push_str(&format!("    out.{} = rest;\n", Self::rest_name(s)));
            later.push_str("  }\n");
        }
        if later.is_empty() {
            out.push_str(&fmt::object(1, "return ", &required, ";"));
        } else {
            let ty = if readonly_later {
                format!("{}<{name}>", rt_type("Mutable", imp))
            } else {
                name.to_owned()
            };
            if required.is_empty() {
                out.push_str(&format!("  const out: {ty} = {{}};\n"));
            } else {
                out.push_str(&fmt::object(
                    1,
                    &format!("const out: {ty} = "),
                    &required,
                    ";",
                ));
            }
            out.push_str(&later);
            out.push_str("  return out;\n");
        }
        out.push_str("}\n");
        out
    }

    fn struct_encoder(&self, name: &str, s: &StructDef, imp: &mut Vec<String>) -> String {
        let cx = self.cx;
        let mut out = fmt::signature(
            0,
            &format!("export function encode{name}"),
            &[format!("value: {name}")],
            ": Record<string, unknown> {",
        );
        let written: Vec<&Field> = s.fields.iter().filter(|f| !f.read_only).collect();
        if written.is_empty() && s.additional.is_none() {
            // Nothing to send: the read-only properties are left out.
            let keys: Vec<Expr> = s
                .fields
                .iter()
                .map(|f| Expr::atom(quote(&cx.naming().field_name(&f.name))))
                .collect();
            out.push_str(&fmt::statement(
                1,
                "return ",
                &Expr::call(
                    rt("withoutKeys", imp),
                    vec![Expr::atom("value"), Expr::Array(keys)],
                ),
                ";",
            ));
            out.push_str("}\n");
            return out;
        }
        out.push_str("  const o: Record<string, unknown> = {};\n");
        for f in written {
            let key = cx.naming().field_name(&f.name);
            let v = Expr::atom(format!("value.{key}"));
            let e = if let Some(fixed) = &f.fixed {
                Expr::atom(fixed_literal(fixed))
            } else if cx.has_pointer_override(&f.source) {
                v
            } else {
                let ty = if f.nullable {
                    TypeRef::nullable(f.ty.clone())
                } else {
                    f.ty.clone()
                };
                enc(cx, &self.opts, &ty, v, imp)
            };
            let assign =
                |indent: usize, imp: &mut Vec<String>| match exprs::write_prop("o", &f.wire_name) {
                    Some(lhs) => fmt::statement(indent, &format!("{lhs} = "), &e, ";"),
                    None => fmt::statement(
                        indent,
                        "",
                        &Expr::call(
                            rt("setKey", imp),
                            vec![Expr::atom("o"), Expr::atom(quote(&f.wire_name)), e.clone()],
                        ),
                        ";",
                    ),
                };
            if presence(f) == Presence::Optional && f.fixed.is_none() {
                out.push_str(&format!("  if (value.{key} !== undefined) {{\n"));
                out.push_str(&assign(2, imp));
                out.push_str("  }\n");
            } else {
                out.push_str(&assign(1, imp));
            }
        }
        if let Some(a) = &s.additional {
            let rest = Self::rest_name(s);
            let mut args = vec![Expr::atom("o"), Expr::atom(format!("value.{rest}"))];
            args.extend(enc_fn(cx, &self.opts, a, imp));
            out.push_str(&format!("  if (value.{rest} !== undefined) {{\n"));
            out.push_str(&fmt::statement(
                2,
                "",
                &Expr::call(rt("putRest", imp), args),
                ";",
            ));
            out.push_str("  }\n");
        }
        out.push_str("  return o;\n}\n");
        out
    }

    fn struct_guard(&self, name: &str, s: &StructDef, imp: &mut Vec<String>) -> String {
        let required: Vec<Expr> = s
            .fields
            .iter()
            .filter(|f| presence(f) == Presence::Required)
            .map(|f| Expr::atom(quote(&self.cx.naming().field_name(&f.name))))
            .collect();
        let known = if s.additional.is_some() {
            Expr::atom("null")
        } else {
            Expr::Array(
                s.fields
                    .iter()
                    .map(|f| Expr::atom(quote(&self.cx.naming().field_name(&f.name))))
                    .collect(),
            )
        };
        let mut out = guard_signature(name);
        out.push_str(&fmt::statement(
            1,
            "return ",
            &Expr::call(
                rt("hasShape", imp),
                vec![Expr::atom("value"), Expr::Array(required), known],
            ),
            ";",
        ));
        out.push_str("}\n");
        out
    }

    fn file_form(
        &self,
        name: &str,
        s: &StructDef,
        doc: &[String],
        imp: &mut Vec<String>,
    ) -> Result<String> {
        let mut fields = Vec::new();
        for f in &s.fields {
            let lines = docs::lines(
                &f.doc,
                (!f.constraints.is_empty()).then_some(&f.constraints),
                f.default.as_ref(),
                f.deprecated,
            );
            let mut ty = self.form_type(&f.ty, imp);
            if f.nullable {
                ty = crate::types::or_null(&ty);
            }
            fields.push(PropertyView {
                doc: fmt::doc_block(1, &lines),
                decl: property_line(
                    1,
                    f.read_only,
                    &self.cx.naming().field_name(&f.name),
                    f.presence == Presence::Optional,
                    &ty,
                ),
            });
        }
        self.render_struct(name, doc, false, fields)
    }

    fn form_type(&self, ty: &TypeRef, imp: &mut Vec<String>) -> Code {
        match ty {
            TypeRef::Primitive(Primitive::Binary) => {
                imp.push(imports::src_type("FileUpload", FILES));
                Code::new("FileUpload")
            }
            TypeRef::Array { items } => {
                let inner = self.form_type(items, imp);
                if crate::types::needs_parens(&inner) {
                    Code::wrap("(", &inner, ")[]")
                } else {
                    Code::wrap("", &inner, "[]")
                }
            }
            TypeRef::Nullable { inner } => crate::types::or_null(&self.form_type(inner, imp)),
            other => {
                let t = self.cx.type_expr(other);
                imp.extend(t.imports);
                t.code
            }
        }
    }

    // -- enums ----------------------------------------------------------------

    fn enum_item(
        &self,
        _id: &TypeId,
        name: &str,
        def: &TypeDef,
        e: &EnumDef,
        doc: &[String],
        imp: &mut Vec<String>,
    ) -> String {
        let literal = |v: &EnumValue| match v {
            EnumValue::String(s) => quote(s),
            EnumValue::Integer(i) => i.to_string(),
        };
        let mut members: Vec<String> = e.variants.iter().map(|v| literal(&v.value)).collect();
        let base = match e.repr {
            EnumRepr::String => "string",
            EnumRepr::Integer { .. } => "number",
        };
        if e.open {
            members.push(format!("({base} & Record<never, never>)"));
        }
        let mut out = String::new();
        let mut tdoc = doc.to_vec();
        if e.open {
            if !tdoc.is_empty() {
                tdoc.push(String::new());
            }
            tdoc.push(format!(
                "Open: values the API description does not list are kept as they are (`isKnown{name}`)."
            ));
        }
        out.push_str(&fmt::doc_block(0, &tdoc));
        out.push_str(&fmt::union_type(
            0,
            &format!("export type {name} ="),
            &members,
            ";",
        ));
        out.push('\n');
        let mut cdoc = vec![format!(
            "The values of {{@link {name}}} the API description lists."
        )];
        if def.deprecated {
            cdoc.push(String::new());
            cdoc.push("@deprecated The API description marks this as deprecated.".to_owned());
        }
        out.push_str(&fmt::doc_block(0, &cdoc));
        out.push_str(&format!("export const {name} = {{\n"));
        for v in &e.variants {
            let mut vdoc = Vec::new();
            if let Some(d) = v.doc.description.as_ref().or(v.doc.summary.as_ref()) {
                vdoc.extend(d.lines().map(|l| fmt::sanitize_doc_line(l.trim_end())));
            }
            out.push_str(&fmt::doc_block(1, &vdoc));
            out.push_str(&fmt::statement(
                1,
                &format!("{}: ", self.cx.naming().variant_name(&v.name)),
                &Expr::atom(literal(&v.value)),
                ",",
            ));
        }
        out.push_str("} as const;\n");
        let cases = |out: &mut String| {
            for v in &e.variants {
                out.push_str(&format!("    case {}:\n", literal(&v.value)));
            }
        };
        if e.open {
            out.push('\n');
            out.push_str(&format!(
                "/** `true` when `value` is one of the values of {{@link {name}}} the API description lists. */\n"
            ));
            out.push_str(&format!(
                "export function isKnown{name}(value: {name}): boolean {{\n  switch (value) {{\n"
            ));
            cases(&mut out);
            out.push_str("      return true;\n    default:\n      return false;\n  }\n}\n");
        }
        out.push('\n');
        out.push_str(&decoder_signature(name));
        if e.open {
            let helper = match e.repr {
                EnumRepr::String => "asString".to_owned(),
                EnumRepr::Integer { bits, signed } => match (bits, signed) {
                    (8, true) => "asInt8",
                    (16, true) => "asInt16",
                    (32, true) => "asInt32",
                    (8, false) => "asUint8",
                    (16, false) => "asUint16",
                    (32, false) => "asUint32",
                    (_, false) => "asUint64",
                    _ => "asInt64",
                }
                .to_owned(),
            };
            out.push_str(&format!(
                "  return {}(value, path);\n}}\n",
                rt(&helper, imp)
            ));
        } else {
            out.push_str("  switch (value) {\n");
            cases(&mut out);
            out.push_str("      return value;\n    default:\n");
            let expected = format!(
                "one of {}",
                e.variants
                    .iter()
                    .map(|v| literal(&v.value))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            out.push_str(&fmt::statement(
                3,
                "return ",
                &Expr::call(
                    rt("unexpected", imp),
                    vec![
                        Expr::atom("value"),
                        Expr::atom("path"),
                        Expr::atom(quote(&expected)),
                    ],
                ),
                ";",
            ));
            out.push_str("  }\n}\n");
        }
        out.push('\n');
        out.push_str(&encoder_signature(name, "unknown"));
        out.push_str("  return value;\n}\n");
        if self.guarded.contains(_id) {
            out.push('\n');
            out.push_str(&guard_signature(name));
            if e.open {
                out.push_str(&format!("  return typeof value === \"{base}\";\n}}\n"));
            } else {
                let values: Vec<Expr> = e
                    .variants
                    .iter()
                    .map(|v| Expr::atom(literal(&v.value)))
                    .collect();
                out.push_str(&fmt::statement(
                    1,
                    "return ",
                    &Expr::call(
                        rt("oneOf", imp),
                        vec![Expr::atom("value"), Expr::Array(values)],
                    ),
                    ";",
                ));
                out.push_str("}\n");
            }
        }
        out
    }

    // -- tagged unions --------------------------------------------------------

    /// `true` for a struct payload with no field and no extras (written as
    /// a unit variant in TypeScript).
    fn empty_struct(&self, id: &TypeId) -> bool {
        matches!(
            self.cx.ir.types.get(id).map(|d| &d.kind),
            Some(TypeKind::Struct(s)) if s.fields.is_empty() && s.additional.is_none()
        )
    }

    fn tagged_union(
        &self,
        id: &TypeId,
        name: &str,
        u: &TaggedUnionDef,
        doc: &[String],
        imp: &mut Vec<String>,
    ) -> String {
        let cx = self.cx;
        let naming = cx.naming();
        let ts_key = |wire: &str| naming.field_name(&geirs_core::Name::for_value(wire));
        // The TypeScript discriminant and content keys.
        let (tag_key, content_key) = match &u.style {
            TagStyle::Internal { tag } => (ts_key(tag), None),
            TagStyle::Adjacent { tag, content } => (ts_key(tag), Some(ts_key(content))),
            TagStyle::External => ("tag".to_owned(), Some("value".to_owned())),
        };
        if let TagStyle::Internal { .. } = &u.style {
            for v in &u.variants {
                if let VariantPayload::Struct { id: pid } = &v.payload
                    && let Some(TypeKind::Struct(ps)) = cx.ir.types.get(pid).map(|d| &d.kind)
                    && ps
                        .fields
                        .iter()
                        .any(|f| naming.field_name(&f.name) == tag_key)
                {
                    cx.warn(
                        codes::E_NAME_COLLISION,
                        cx.ir.types.get(id).map(|d| d.source.as_str()),
                        format!(
                            "the tag of `{id}` and a property of its variant `{}` are both `{tag_key}` in TypeScript; rename the property with `[targets.names]`",
                            v.tag_value
                        ),
                    );
                }
            }
        }
        if let (TagStyle::Adjacent { .. }, Some(c)) = (&u.style, &content_key)
            && c == &tag_key
        {
            cx.warn(
                codes::E_NAME_COLLISION,
                cx.ir.types.get(id).map(|d| d.source.as_str()),
                format!("the tag and content keys of `{id}` are both `{tag_key}` in TypeScript"),
            );
        }
        let internal = matches!(u.style, TagStyle::Internal { .. });
        let payload_type = |p: &VariantPayload, imp: &mut Vec<String>| -> Option<String> {
            match p {
                VariantPayload::Unit => None,
                VariantPayload::Struct { id } if internal && self.empty_struct(id) => None,
                VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                    let t = cx.type_expr(&TypeRef::Named { id: id.clone() });
                    imp.extend(t.imports);
                    Some(t.code.to_string())
                }
                VariantPayload::Value { ty } => {
                    let t = cx.type_expr(ty);
                    imp.extend(t.imports);
                    Some(t.code.to_string())
                }
            }
        };

        // The type.
        let mut members = Vec::new();
        for v in &u.variants {
            let tag = format!("{tag_key}: {}", quote(&v.tag_value));
            let payload = payload_type(&v.payload, imp);
            members.push(match (&u.style, payload) {
                (_, None) => format!("{{ {tag} }}"),
                (TagStyle::Internal { .. }, Some(p)) => format!("({{ {tag} }} & {p})"),
                (_, Some(p)) => format!(
                    "{{ {tag}; {}: {p} }}",
                    content_key.as_deref().unwrap_or("value")
                ),
            });
        }
        let raw_type = match &u.style {
            TagStyle::External => "unknown",
            _ => "Record<string, unknown>",
        };
        if u.open {
            members.push(format!("{{ {tag_key}?: undefined; $unknown: {raw_type} }}"));
        }
        let mut out = String::new();
        let mut tdoc = doc.to_vec();
        if u.open {
            if !tdoc.is_empty() {
                tdoc.push(String::new());
            }
            tdoc.push(
                "Open: a variant the API description does not list decodes to `{ $unknown: <the JSON value> }` and encodes back unchanged."
                    .to_owned(),
            );
        }
        out.push_str(&fmt::doc_block(0, &tdoc));
        out.push_str(&fmt::union_type(
            0,
            &format!("export type {name} ="),
            &members,
            ";",
        ));
        out.push('\n');

        // The decoder.
        out.push_str(&decoder_signature(name));
        let encoder_returns = match &u.style {
            TagStyle::Internal { .. } => "Record<string, unknown>",
            _ => "unknown",
        };
        match &u.style {
            TagStyle::Internal { tag } | TagStyle::Adjacent { tag, .. } => {
                out.push_str(&format!(
                    "  const o = {}(value, path);\n",
                    rt("asObject", imp)
                ));
                let read = read_prop("o", tag, imp);
                out.push_str(&format!("  switch ({}) {{\n", read.flat()));
                for v in &u.variants {
                    out.push_str(&format!("    case {}:\n", quote(&v.tag_value)));
                    let tag_entry = (Some(tag_key.clone()), Expr::atom(quote(&v.tag_value)));
                    let mut entries = vec![tag_entry];
                    match (&u.style, &v.payload) {
                        (_, VariantPayload::Unit) => {}
                        (TagStyle::Internal { .. }, VariantPayload::Struct { id: pid })
                            if self.empty_struct(pid) => {}
                        (
                            TagStyle::Internal { .. },
                            VariantPayload::Struct { id: pid } | VariantPayload::Union { id: pid },
                        ) => {
                            let d = exprs::decoder_name(cx, pid);
                            imp.push(imports::model_value(&d, pid));
                            entries.push((
                                None,
                                Expr::call(
                                    d,
                                    vec![
                                        Expr::call(
                                            rt("omit", imp),
                                            vec![Expr::atom("o"), Expr::atom(quote(tag))],
                                        ),
                                        Expr::atom("path"),
                                    ],
                                ),
                            ));
                        }
                        (TagStyle::Adjacent { content, .. }, p) => {
                            let ty = match p {
                                VariantPayload::Value { ty } => ty.clone(),
                                VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                                    TypeRef::Named { id: id.clone() }
                                }
                                VariantPayload::Unit => continue,
                            };
                            let read = read_prop("o", content, imp);
                            entries.push((
                                content_key.clone(),
                                dec(cx, &self.opts, &ty, read, path_of("path", content), imp),
                            ));
                        }
                        _ => {}
                    }
                    out.push_str(&inline_object(3, "return ", &entries, ";"));
                }
                out.push_str("    default:\n");
                if u.open {
                    out.push_str(&fmt::statement(
                        3,
                        "",
                        &Expr::call(
                            rt("unknownTag", imp),
                            vec![read.clone(), path_of("path", tag)],
                        ),
                        ";",
                    ));
                    out.push_str("      return { $unknown: o };\n");
                } else {
                    out.push_str(&fmt::statement(
                        3,
                        "return ",
                        &Expr::call(
                            rt("unexpected", imp),
                            vec![
                                read.clone(),
                                path_of("path", tag),
                                Expr::atom(quote(&expected_tags(u))),
                            ],
                        ),
                        ";",
                    ));
                }
                out.push_str("  }\n}\n");
            }
            TagStyle::External => {
                // Unit variants are bare strings.
                let units: Vec<&geirs_core::UnionVariant> = u
                    .variants
                    .iter()
                    .filter(|v| matches!(&v.payload, VariantPayload::Unit))
                    .collect();
                out.push_str("  if (typeof value === \"string\") {\n");
                let indent = if units.is_empty() { 2 } else { 4 };
                if !units.is_empty() {
                    out.push_str("    switch (value) {\n");
                    for v in &units {
                        out.push_str(&format!("      case {}:\n", quote(&v.tag_value)));
                        out.push_str(&format!(
                            "        return {{ tag: {} }};\n",
                            quote(&v.tag_value)
                        ));
                    }
                    out.push_str("      default:\n");
                }
                if u.open {
                    out.push_str(&format!(
                        "{}return {{ $unknown: value }};\n",
                        fmt::pad(indent)
                    ));
                } else {
                    out.push_str(&fmt::statement(
                        indent,
                        "return ",
                        &Expr::call(
                            rt("unexpected", imp),
                            vec![
                                Expr::atom("value"),
                                Expr::atom("path"),
                                Expr::atom(quote(&expected_tags(u))),
                            ],
                        ),
                        ";",
                    ));
                }
                if !units.is_empty() {
                    out.push_str("    }\n");
                }
                out.push_str("  }\n");
                out.push_str(&format!(
                    "  const [key, inner] = {}(value, path);\n",
                    rt("singleKey", imp)
                ));
                out.push_str("  switch (key) {\n");
                for v in &u.variants {
                    let ty = match &v.payload {
                        VariantPayload::Unit => continue,
                        VariantPayload::Value { ty } => ty.clone(),
                        VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                            TypeRef::Named { id: id.clone() }
                        }
                    };
                    out.push_str(&format!("    case {}:\n", quote(&v.tag_value)));
                    let entries = vec![
                        (Some("tag".to_owned()), Expr::atom(quote(&v.tag_value))),
                        (
                            Some("value".to_owned()),
                            dec(
                                cx,
                                &self.opts,
                                &ty,
                                Expr::atom("inner"),
                                path_of("path", &v.tag_value),
                                imp,
                            ),
                        ),
                    ];
                    out.push_str(&inline_object(3, "return ", &entries, ";"));
                }
                out.push_str("    default:\n");
                if u.open {
                    out.push_str("      return { $unknown: value };\n");
                } else {
                    out.push_str(&fmt::statement(
                        3,
                        "return ",
                        &Expr::call(
                            rt("unexpected", imp),
                            vec![
                                Expr::atom("key"),
                                Expr::atom("path"),
                                Expr::atom(quote(&expected_tags(u))),
                            ],
                        ),
                        ";",
                    ));
                }
                out.push_str("  }\n}\n");
            }
        }

        // The encoder.
        out.push('\n');
        out.push_str(&encoder_signature(name, encoder_returns));
        out.push_str(&format!("  switch (value.{tag_key}) {{\n"));
        for v in &u.variants {
            out.push_str(&format!("    case {}:\n", quote(&v.tag_value)));
            match &u.style {
                TagStyle::Internal { tag } => {
                    let mut entries =
                        vec![(Some(property_key(tag)), Expr::atom(quote(&v.tag_value)))];
                    match &v.payload {
                        VariantPayload::Struct { id: pid } if self.empty_struct(pid) => {}
                        VariantPayload::Struct { id: pid } | VariantPayload::Union { id: pid } => {
                            let e = exprs::encoder_name(cx, pid);
                            imp.push(imports::model_value(&e, pid));
                            entries.push((None, Expr::call(e, vec![Expr::atom("value")])));
                        }
                        _ => {}
                    }
                    out.push_str(&inline_object(3, "return ", &entries, ";"));
                }
                TagStyle::Adjacent { tag, content } => {
                    let mut entries =
                        vec![(Some(property_key(tag)), Expr::atom(quote(&v.tag_value)))];
                    let ty = match &v.payload {
                        VariantPayload::Unit => None,
                        VariantPayload::Value { ty } => Some(ty.clone()),
                        VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                            Some(TypeRef::Named { id: id.clone() })
                        }
                    };
                    if let Some(ty) = ty {
                        let c = content_key.clone().unwrap_or_default();
                        entries.push((
                            Some(property_key(content)),
                            enc(cx, &self.opts, &ty, Expr::atom(format!("value.{c}")), imp),
                        ));
                    }
                    out.push_str(&inline_object(3, "return ", &entries, ";"));
                }
                TagStyle::External => {
                    let ty = match &v.payload {
                        VariantPayload::Unit => None,
                        VariantPayload::Value { ty } => Some(ty.clone()),
                        VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                            Some(TypeRef::Named { id: id.clone() })
                        }
                    };
                    match ty {
                        None => out.push_str(&format!("      return {};\n", quote(&v.tag_value))),
                        Some(ty) => {
                            let entries = vec![(
                                Some(property_key(&v.tag_value)),
                                enc(cx, &self.opts, &ty, Expr::atom("value.value"), imp),
                            )];
                            out.push_str(&inline_object(3, "return ", &entries, ";"));
                        }
                    }
                }
            }
        }
        if u.open {
            out.push_str("    case undefined:\n      return value.$unknown;\n");
        }
        out.push_str("  }\n}\n");

        if self.guarded.contains(id) {
            out.push('\n');
            out.push_str(&guard_signature(name));
            out.push_str(&format!(
                "  return {}(value, {});\n}}\n",
                rt("hasTag", imp),
                quote(&tag_key)
            ));
        }
        out
    }

    // -- untagged unions ------------------------------------------------------

    fn untagged_union(
        &self,
        id: &TypeId,
        name: &str,
        u: &UntaggedUnionDef,
        doc: &[String],
        imp: &mut Vec<String>,
    ) -> String {
        let cx = self.cx;
        let recursive = cx
            .ir
            .types
            .get(id)
            .is_some_and(|def| !def.recursive_via.is_empty());
        let mut members = Vec::new();
        for v in &u.variants {
            let code = if recursive {
                self.lazy_type(&v.ty, imp)
            } else {
                let t = cx.type_expr(&v.ty);
                imp.extend(t.imports);
                t.code
            };
            for m in member_texts(&code) {
                if !members.contains(&m) {
                    members.push(m);
                }
            }
        }
        let mut tdoc = doc.to_vec();
        if !tdoc.is_empty() {
            tdoc.push(String::new());
        }
        let plan = cx.untagged_plan(u, &PlanOptions::default());
        tdoc.push(
            if plan.best_fit {
                "Untagged: decoding keeps the variant that fits and knows the most of the object's keys, the first of equal ones; encoding uses the first variant whose shape matches."
            } else {
                "Untagged: decoding tries the variants in order (each only on the JSON kinds it accepts); encoding uses the first variant whose shape matches."
            }
            .to_owned(),
        );
        let mut out = fmt::doc_block(0, &tdoc);
        out.push_str(&fmt::union_type(
            0,
            &format!("export type {name} ="),
            &members,
            ";",
        ));
        out.push('\n');
        out.push_str(&decoder_signature(name));
        let attempts: Vec<Expr> = u
            .variants
            .iter()
            .enumerate()
            .map(|(index, v)| {
                let planned = &plan.variants[index];
                let kinds = exprs::kinds_expr(exprs::kind_bits(planned.kinds), imp);
                let mut attempt = vec![Expr::atom(kinds), dec_fn(cx, &self.opts, &v.ty, imp)];
                if !planned.shapes.is_empty() {
                    attempt.push(shapes_expr(&planned.shapes));
                }
                Expr::Array(attempt)
            })
            .collect();
        out.push_str(&fmt::statement(
            1,
            "return ",
            &Expr::call(
                format!("{}<{name}>", rt("untagged", imp)),
                vec![
                    Expr::atom("value"),
                    Expr::atom("path"),
                    Expr::Array(attempts),
                    Expr::atom(quote(&format!("a value of one of the variants of {name}"))),
                ],
            ),
            ";",
        ));
        out.push_str("}\n\n");
        out.push_str(&encoder_signature(name, "unknown"));
        let mut exhausted = false;
        let guards: Vec<Option<String>> = u
            .variants
            .iter()
            .map(|v| self.guard_call(&v.ty, &mut Vec::new()).map(|g| g.flat()))
            .collect();
        for (i, v) in u.variants.iter().enumerate() {
            let Some(g) = &guards[i] else {
                let e = enc(cx, &self.opts, &v.ty, Expr::atom("value"), imp);
                out.push_str(&fmt::statement(1, "return ", &e, ";"));
                exhausted = true;
                break;
            };
            // A guard that does not look inside (two arrays) takes every
            // value the earlier one took, so the later branch is dead.
            if guards[..i].contains(&Some(g.clone())) {
                continue;
            }
            let shared = guards[i + 1..].contains(&Some(g.clone()));
            let operand = if shared {
                let t = cx.type_expr(&v.ty);
                imp.extend(t.imports);
                Expr::atom(format!("value as {}", t.code))
            } else {
                Expr::atom("value")
            };
            let e = enc(cx, &self.opts, &v.ty, operand, imp);
            self.guard_call(&v.ty, imp);
            out.push_str(&format!("  if ({g}) {{\n"));
            out.push_str(&fmt::statement(2, "return ", &e, ";"));
            out.push_str("  }\n");
        }
        if !exhausted {
            out.push_str(&format!(
                "  return {}({});\n",
                rt("noVariant", imp),
                quote(name)
            ));
        }
        out.push_str("}\n");
        if self.guarded.contains(id) {
            out.push('\n');
            out.push_str(&guard_signature(name));
            let guards: Vec<Expr> = u
                .variants
                .iter()
                .map(|v| self.guard_fn(&v.ty, imp))
                .collect();
            if guards.iter().any(|g| g.flat() == "true") {
                out.push_str("  void value;\n  return true;\n}\n");
            } else {
                out.push_str(&fmt::statement(
                    1,
                    "return ",
                    &Expr::call(
                        rt("anyOf", imp),
                        vec![Expr::atom("value"), Expr::Array(guards)],
                    ),
                    ";",
                ));
                out.push_str("}\n");
            }
        }
        out
    }

    /// A function value guarding `ty` (`"true"` atom for any value).
    fn guard_fn(&self, ty: &TypeRef, imp: &mut Vec<String>) -> Expr {
        match ty {
            TypeRef::Named { id }
                if self.cx.type_override(id).is_none() && !self.cx.is_overridden(ty) =>
            {
                let g = exprs::guard_name(self.cx, id);
                imp.push(imports::model_value(&g, id));
                Expr::atom(g)
            }
            TypeRef::Primitive(p) if !self.cx.is_overridden(ty) => match self.primitive_guard(p) {
                Some(g) => Expr::atom(rt(g, imp)),
                None => Expr::atom("true"),
            },
            TypeRef::Array { .. } => Expr::atom(rt("guardArray", imp)),
            TypeRef::Map { .. } => Expr::atom(rt("isPlainObject", imp)),
            TypeRef::Nullable { inner } => {
                let g = self.guard_fn(inner, imp);
                if g.flat() == "true" {
                    g
                } else {
                    Expr::call(rt("guardNullable", imp), vec![g])
                }
            }
            _ => Expr::atom("true"),
        }
    }

    /// The condition of an encoder branch, `None` when any value matches.
    fn guard_call(&self, ty: &TypeRef, imp: &mut Vec<String>) -> Option<Expr> {
        match self.guard_fn(ty, imp) {
            Expr::Atom(a) if a == "true" => None,
            Expr::Atom(a) => Some(Expr::call(a, vec![Expr::atom("value")])),
            other => Some(Expr::Atom(format!("{}(value)", other.flat()))),
        }
    }

    fn primitive_guard(&self, p: &Primitive) -> Option<&'static str> {
        Some(match p {
            Primitive::String {
                format: Some(geirs_core::StringFormat::DateTime),
            } if self.opts.datetime == crate::options::DateTimeMode::Date => "guardDate",
            Primitive::String { .. } => "guardString",
            Primitive::Integer { .. } | Primitive::Float { .. } => "guardNumber",
            Primitive::Bool => "guardBoolean",
            Primitive::Binary => "guardBytes",
            Primitive::JsonValue => return None,
        })
    }

    // -- tuples ---------------------------------------------------------------

    /// `export type X = [item0: A, item1: B];` with a decoder that checks
    /// the length, an encoder writing every position, and (when a union
    /// needs one) a shape guard.
    fn tuple(
        &self,
        id: &TypeId,
        name: &str,
        t: &TupleDef,
        doc: &[String],
        imp: &mut Vec<String>,
    ) -> String {
        let cx = self.cx;
        let mut tdoc = doc.to_vec();
        for (i, item) in t.items.iter().enumerate() {
            if let Some(line) = item
                .doc
                .summary
                .as_deref()
                .or(item.doc.description.as_deref())
            {
                if tdoc.is_empty() {
                    tdoc.push(format!("A tuple of {} items.", t.items.len()));
                }
                tdoc.push(String::new());
                tdoc.push(format!(
                    "Position {i} (`{}`): {}",
                    crate::naming::camel(&item.name),
                    line.lines().next().unwrap_or_default()
                ));
            }
        }
        let elements: Vec<String> = t
            .items
            .iter()
            .map(|item| {
                let ty = cx.type_expr(&item.ty);
                imp.extend(ty.imports);
                format!("{}: {}", crate::naming::camel(&item.name), ty.code)
            })
            .collect();
        let mut out = fmt::doc_block(0, &tdoc);
        out.push_str(&fmt::tuple_type(
            0,
            &format!("export type {name} ="),
            &elements,
            ";",
        ));
        out.push('\n');
        out.push_str(&decoder_signature(name));
        let decoders: Vec<Expr> = t
            .items
            .iter()
            .map(|item| dec_fn(cx, &self.opts, &item.ty, imp))
            .collect();
        out.push_str(&fmt::statement(
            1,
            "return ",
            &Expr::call(
                format!("{}<{name}>", rt("asTuple", imp)),
                vec![
                    Expr::atom("value"),
                    Expr::atom("path"),
                    Expr::Array(decoders),
                ],
            ),
            ";",
        ));
        out.push_str("}\n\n");
        out.push_str(&encoder_signature(name, "unknown"));
        let encoded: Vec<Expr> = t
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                enc(
                    cx,
                    &self.opts,
                    &item.ty,
                    Expr::atom(format!("value[{i}]")),
                    imp,
                )
            })
            .collect();
        out.push_str(&fmt::statement(1, "return ", &Expr::Array(encoded), ";"));
        out.push_str("}\n");
        if self.guarded.contains(id) {
            out.push('\n');
            out.push_str(&guard_signature(name));
            let guards: Vec<Expr> = t
                .items
                .iter()
                .map(|item| {
                    let g = self.guard_fn(&item.ty, imp);
                    if g.flat() == "true" {
                        Expr::atom("() => true")
                    } else {
                        g
                    }
                })
                .collect();
            out.push_str(&fmt::statement(
                1,
                "return ",
                &Expr::call(
                    rt("guardTuple", imp),
                    vec![Expr::atom("value"), Expr::Array(guards)],
                ),
                ";",
            ));
            out.push_str("}\n");
        }
        out
    }

    // -- aliases --------------------------------------------------------------

    fn alias(
        &self,
        id: &TypeId,
        name: &str,
        def: &TypeDef,
        target: &TypeRef,
        doc: &[String],
        imp: &mut Vec<String>,
    ) -> String {
        let cx = self.cx;
        let recursive = !def.recursive_via.is_empty();
        let code = if recursive {
            self.lazy_type(target, imp)
        } else {
            let t = cx.type_expr(target);
            imp.extend(t.imports);
            t.code
        };
        let mut out = fmt::doc_block(0, doc);
        match target {
            // An object type alone must be an interface
            // (`@typescript-eslint/consistent-type-definitions`).
            TypeRef::Map { values } if recursive => {
                let values = self.lazy_type(values, imp);
                out.push_str(&format!("export interface {name} {{\n"));
                out.push_str(&fmt::union_type(
                    1,
                    "[key: string]:",
                    &member_texts(&values),
                    ";",
                ));
                out.push_str("}\n");
            }
            _ => out.push_str(&fmt::union_type(
                0,
                &format!("export type {name} ="),
                &member_texts(&code),
                ";",
            )),
        }
        out.push('\n');
        out.push_str(&decoder_signature(name));
        out.push_str(&fmt::statement(
            1,
            "return ",
            &dec(
                cx,
                &self.opts,
                target,
                Expr::atom("value"),
                Expr::atom("path"),
                imp,
            ),
            ";",
        ));
        out.push_str("}\n\n");
        out.push_str(&encoder_signature(name, "unknown"));
        out.push_str(&fmt::statement(
            1,
            "return ",
            &enc(cx, &self.opts, target, Expr::atom("value"), imp),
            ";",
        ));
        out.push_str("}\n");
        if self.guarded.contains(id) {
            out.push('\n');
            out.push_str(&guard_signature(name));
            match self.guard_call(target, imp) {
                None => out.push_str("  void value;\n  return true;\n"),
                Some(g) => out.push_str(&fmt::statement(1, "return ", &g, ";")),
            }
            out.push_str("}\n");
        }
        out
    }

    /// The type of a recursive alias's or untagged union's target: maps as index signatures
    /// (`Record<string, X>` cannot refer to the alias it defines).
    fn lazy_type(&self, ty: &TypeRef, imp: &mut Vec<String>) -> Code {
        match ty {
            TypeRef::Map { values } => {
                Code::wrap("{ [key: string]: ", &self.lazy_type(values, imp), " }")
            }
            TypeRef::Array { items } => {
                let inner = self.lazy_type(items, imp);
                if crate::types::needs_parens(&inner) {
                    Code::wrap("(", &inner, ")[]")
                } else {
                    Code::wrap("", &inner, "[]")
                }
            }
            TypeRef::Nullable { inner } => crate::types::or_null(&self.lazy_type(inner, imp)),
            other => {
                let t = self.cx.type_expr(other);
                imp.extend(t.imports);
                t.code
            }
        }
    }
}

/// The property of struct `s` that keeps additional properties.
pub(crate) fn rest_name(s: &StructDef) -> String {
    Gen::rest_name(s)
}

fn expected_tags(u: &TaggedUnionDef) -> String {
    format!(
        "one of the tags {}",
        u.variants
            .iter()
            .map(|v| quote(&v.tag_value))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// The `readonly ObjectShape[]` literal of the shapes of one variant.
pub(crate) fn shapes_expr(shapes: &[ObjectShape]) -> Expr {
    let shape = |s: &ObjectShape| {
        let known = match &s.known {
            KnownKeys::All => Expr::atom("null"),
            KnownKeys::Only(names) => string_array(names),
        };
        Expr::Array(vec![string_array(&s.required), known])
    };
    Expr::Array(shapes.iter().map(shape).collect())
}

fn string_array<'n>(names: impl IntoIterator<Item = &'n String>) -> Expr {
    Expr::Array(names.into_iter().map(|n| Expr::atom(quote(n))).collect())
}

/// The types that need a shape guard: the variants of untagged unions,
/// through aliases, nested untagged unions and nullable wrappers.
pub(crate) fn guard_set(cx: &EmitCtx) -> BTreeSet<TypeId> {
    let mut out = BTreeSet::new();
    let mut work: Vec<TypeRef> = Vec::new();
    for def in cx.ir.types.values() {
        if let TypeKind::UntaggedUnion(u) = &def.kind {
            work.extend(u.variants.iter().map(|v| v.ty.clone()));
        }
    }
    while let Some(t) = work.pop() {
        match t {
            TypeRef::Nullable { inner } => work.push(*inner),
            TypeRef::Named { id } => {
                if cx.type_override(&id).is_some() || !out.insert(id.clone()) {
                    continue;
                }
                match cx.ir.types.get(&id).map(|d| &d.kind) {
                    Some(TypeKind::Alias(a)) => work.push(a.target.clone()),
                    Some(TypeKind::UntaggedUnion(u)) => {
                        work.extend(u.variants.iter().map(|v| v.ty.clone()));
                    }
                    Some(TypeKind::Tuple(t)) => {
                        work.extend(t.items.iter().map(|i| i.ty.clone()));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out
}

/// `  [readonly ]name[?]: T;`, wrapping a long union.
fn property_line(indent: usize, readonly: bool, name: &str, optional: bool, ty: &Code) -> String {
    let head = format!(
        "{}{name}{}:",
        if readonly { "readonly " } else { "" },
        if optional { "?" } else { "" }
    );
    fmt::union_type(indent, &head, &member_texts(ty), ";")
}

fn decoder_signature(name: &str) -> String {
    fmt::signature(
        0,
        &format!("export function decode{name}"),
        &["value: unknown".to_owned(), "path = \"$\"".to_owned()],
        &format!(": {name} {{"),
    )
}

fn encoder_signature(name: &str, returns: &str) -> String {
    fmt::signature(
        0,
        &format!("export function encode{name}"),
        &[format!("value: {name}")],
        &format!(": {returns} {{"),
    )
}

fn guard_signature(name: &str) -> String {
    fmt::signature(
        0,
        &format!("export function is{name}"),
        &["value: unknown".to_owned()],
        &format!(": value is {name} {{"),
    )
}

/// Fixed fields are optional in the type, the decoder and the guard: callers
/// leave them out and a wire value of another kind is not an error.
pub(crate) fn presence(f: &Field) -> Presence {
    if f.fixed.is_some() {
        Presence::Optional
    } else {
        f.presence
    }
}

fn fixed_literal(v: &serde_json::Value) -> String {
    match v.as_str() {
        Some(s) => quote(s),
        None => v.to_string(),
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use geirs_core::Diagnostics;
    use geirs_testkit::views::assert_view;

    fn property(doc: &str, decl: &str) -> PropertyView {
        PropertyView {
            doc: doc.to_owned(),
            decl: decl.to_owned(),
        }
    }

    #[test]
    fn struct_view_matches_its_template() {
        let set =
            geirs_plugin::TemplateSet::new(TEMPLATES, None, &mut Diagnostics::default()).unwrap();
        let view = StructView {
            doc: "/** A pet. */\n".to_owned(),
            name: "Pet".to_owned(),
            empty: false,
            fields: vec![
                property("  /** The id. */\n", "  readonly id: string;\n"),
                property("", "  kind?: string | null;\n"),
                property(
                    "  /**\n   * Docs.\n   *\n   * Read-only: sent by the server, never sent back.\n   */\n",
                    "  tag:\n    | A\n    | B;\n",
                ),
            ],
        };
        let out = assert_view(&set, "plain/struct.ts.jinja", &view, &[]);
        assert_eq!(
            out,
            "/** A pet. */\nexport interface Pet {\n  /** The id. */\n  readonly id: string;\n  kind?: string | null;\n  /**\n   * Docs.\n   *\n   * Read-only: sent by the server, never sent back.\n   */\n  tag:\n    | A\n    | B;\n}\n"
        );
        let empty = assert_view(
            &set,
            "plain/struct.ts.jinja",
            &StructView {
                doc: String::new(),
                name: "Nothing".to_owned(),
                empty: true,
                fields: Vec::new(),
            },
            &[],
        );
        assert_eq!(empty, "export type Nothing = Record<string, never>;\n");
    }
}
