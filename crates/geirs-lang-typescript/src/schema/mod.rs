//! The schema model backends: `models = "zod"` (Zod 4) and
//! `models = "valibot"` (Valibot 1).
//!
//! Both write exactly the `plain` models (declarations and codecs: the
//! wire format stays in one place) and, next to them, one **schema** per
//! type that describes the TypeScript value, so an application can check a
//! value (a form, a message, a request body) before it is sent:
//!
//! ```ts
//! import { CreatePagePayload, createClient } from "acme-client";
//!
//! const payload: CreatePagePayload = CreatePagePayload.parse(form);
//! ```
//!
//! # Output
//!
//! `src/schemas/<unit>.ts` per unit of the split plan (the same units and
//! stems as `src/models/`), `src/schemas/index.ts` (a barrel; the package
//! exports it as `./schemas` and `./schemas/*`), `src/runtime/zod.ts` or
//! `src/runtime/valibot.ts` (helpers) and `src/runtime/validation.ts`
//! (`ValidationError`, re-exported by the root). The package depends on
//! `zod` / `valibot`; the models and (with validation off) the operations
//! never import it, so a bundle only holds the library when the
//! application uses a schema (the bundle test checks it).
//!
//! # Names (`schema_names`)
//!
//! | | `unified` (default) | `prefixed` |
//! |---|---|---|
//! | schema of `Pet` | `Pet` | `zPet` / `vPet` (hey-api's names) |
//! | a schema module exports | `type Pet` (= the model), `const Pet` (the schema), `decodePet`, `encodePet` (and `isPet`, `isKnownPet`) | `zPet` |
//! | enum `Color` | `Color` is the schema **and** carries the members (`Color.Red`) | `zColor`; the members stay on the models' `Color` |
//! | the package root exports | the schemas (with the types and codecs) | the models |
//! | `./models` | not exported (one `Pet` per program) | exported |
//!
//! Either way a schema is checked against its type by the compiler:
//! `satisfies z.ZodType<X>` (`v.GenericSchema<X>`), which keeps the
//! precise schema type (`Pet.shape`, `Pet.extend(…)`), or an annotation for
//! the types of a recursion cycle (whose schema refers to itself through
//! `z.lazy`). Unified modules reach the model types through `import type *
//! as m` (`m.Pet`); an operation that validates its body imports `Pet` once,
//! from the schema module, for the type and the schema.
//!
//! | IR | Zod | Valibot |
//! |---|---|---|
//! | struct | `z.object({ … })` (TypeScript property names; optional: `z.exactOptional`; extras: `additionalProperties`) | `v.object({ … })`, `v.exactOptional` |
//! | closed enum | `z.enum([…])` (strings), `z.literal([…])` (integers); unified: `Object.assign(…, { Red: "red" } as const)` | `v.picklist([…])`, the same |
//! | open enum | the base schema (`z.string()`, an integer) | the same |
//! | internal union | `z.union([z.intersection(z.object({ type: z.literal("a") }), A), …])` | `v.union([v.intersect([…]), …])` |
//! | adjacent / external union | `z.union([z.object({ t: z.literal("a"), c: … }), …])` | the same with `v` |
//! | open union | `+ z.object({ type: z.exactOptional(z.undefined()), $unknown: … })` | the same |
//! | untagged union | `z.union([…])`; several object variants: `bestFit([…], shapes)` ([`shapes`]) | `v.union([…])`, the same |
//! | tuple | `z.tuple([…])` | `v.strictTuple([…])` |
//! | alias | the target's schema | the same |
//! | string / `date-time` | `z.string()` / `checked(z.string(), z.regex(DATE_TIME))` or `z.date()` | `v.string()` / `v.pipe(v.string(), v.regex(DATE_TIME))` or `v.date()` |
//! | integers | `z.int()` (safe), `z.int32()`, `z.uint32()`, 8/16-bit and unsigned ranges with `z.gte`/`z.lte` | `v.pipe(v.number(), v.integer() / v.safeInteger(), v.minValue, v.maxValue)` |
//! | number / boolean / any | `z.number()` / `z.boolean()` / `z.unknown()` | `v.pipe(v.number(), v.finite())` / `v.boolean()` / `v.unknown()` |
//! | bytes / file | `z.instanceof(Uint8Array)` / `z.custom<FileUpload>(isFileUpload)` | `v.instance(Uint8Array)` / `v.custom<FileUpload>(isFileUpload)` |
//! | array / map / nullable | `z.array` / `z.record(z.string(), …)` / `z.nullable` | `v.array` / `v.record(v.string(), …)` / `v.nullable` |
//! | `[targets.types]` override | `z.custom<T>()` | `v.custom<T>(isAny)` |
//!
//! With `validation = "off"` (the default) a schema accepts exactly what
//! the decoders produce (the round-trip runner checks every decoded value
//! against its schema). With `validation = "on"` the schemas also carry the
//! spec's constraints (`minimum`, `maxLength`, `pattern`, `minItems`,
//! `uniqueItems`, `minProperties`, …) and the `fetch` transport checks
//! every JSON and form request body with them before sending
//! (`ValidationError`).

pub mod codec;
mod shapes;

use std::collections::BTreeSet;

use geirs_core::{
    Constraints, EnumDef, EnumRepr, EnumValue, Field, Presence, Primitive, StringFormat, StructDef,
    TagStyle, TaggedUnionDef, TupleDef, TypeDef, TypeId, TypeKind, TypeRef, UntaggedUnionDef,
    VariantPayload,
};
use geirs_plugin::untagged::PlanOptions;
use geirs_plugin::{
    CodecContract, EmitCtx, ModelBackend, ModelCap, Output, Result, Template, Validation,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use codec::SchemaCodec;

use crate::docs;
use crate::fmt::{self, Expr};
use crate::imports::{self, Imports};
use crate::layout::Layout;
use crate::naming::{property_key, quote};
use crate::options::{DateTimeMode, TsOptions};
use crate::plain::{self, exprs};

/// The schema library a backend writes for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Zod,
    Valibot,
}

impl Dialect {
    /// The backend id and npm package.
    pub fn package(self) -> &'static str {
        match self {
            Self::Zod => "zod",
            Self::Valibot => "valibot",
        }
    }

    /// The version the generated code is tested with (the lower bound of
    /// the dependency range).
    pub fn version(self) -> &'static str {
        match self {
            Self::Zod => "4.6.7",
            Self::Valibot => "1.5.0",
        }
    }

    /// The backend id, as a `'static` template owner.
    fn owner(self) -> &'static str {
        self.package()
    }

    /// The namespace import (`import * as z from "zod"`) and the prefix of
    /// schema names (`zPet`).
    pub fn ns(self) -> &'static str {
        match self {
            Self::Zod => "z",
            Self::Valibot => "v",
        }
    }

    /// The `src`-relative path of the dialect's runtime helpers.
    pub fn runtime(self) -> &'static str {
        match self {
            Self::Zod => "runtime/zod",
            Self::Valibot => "runtime/valibot",
        }
    }

    /// The schema type of values of TypeScript type `ty`.
    pub fn schema_type(self, ty: &str) -> String {
        match self {
            Self::Zod => format!("z.ZodType<{ty}>"),
            Self::Valibot => format!("v.GenericSchema<{ty}>"),
        }
    }

    /// The name of one of the backend's templates.
    fn template(self, name: &str) -> String {
        format!("{}/{name}", self.package())
    }
}

/// `src/runtime/validation.ts`: `ValidationError` (no dependency).
pub const VALIDATION: &str = "runtime/validation";

/// Options of `models = "zod"` and `models = "valibot"`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SchemaOptions {
    /// How schemas are named.
    ///
    /// `unified` (default): the schema of `Pet` is also named `Pet`.
    /// `src/schemas/` re-exports each type and its codecs next to its
    /// schema, and enum schemas carry the enum's members (`Color.Red`). The
    /// package root re-exports the schemas, so one import gives the type,
    /// the schema and the codecs. `./models` is not exported.
    ///
    /// `prefixed`: the schemas are named `zPet` or `vPet` (hey-api's names)
    /// and sit next to the models. The root and `./models` export them as
    /// they do with the `plain` models.
    #[serde(default)]
    pub schema_names: SchemaNames,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SchemaNames {
    /// `Pet`: one name for the type, its schema and, for enums, its members.
    #[default]
    Unified,
    /// `zPet` / `vPet`.
    Prefixed,
}

/// The `schema_names` of the target (`unified` unless it is set).
pub fn schema_names(cx: &EmitCtx) -> SchemaNames {
    cx.options::<SchemaOptions>()
        .map(|o| o.schema_names)
        .unwrap_or_default()
}

/// `true` when the target's models are `zod` or `valibot` with unified
/// names: the package root re-exports `src/schemas/` instead of
/// `src/models/`.
pub fn unified(cx: &EmitCtx) -> bool {
    matches!(cx.target.models.as_str(), "zod" | "valibot")
        && schema_names(cx) == SchemaNames::Unified
}

/// The schema constant of type `id` (`Pet`; `zPet`, `vPet` when prefixed).
pub fn schema_name(cx: &EmitCtx, dialect: Dialect, id: &TypeId) -> String {
    schema_name_in(dialect, schema_names(cx), &exprs::type_name(cx, id))
}

/// The schema constant of the TypeScript type `type_name`.
pub fn schema_name_in(dialect: Dialect, names: SchemaNames, type_name: &str) -> String {
    match names {
        SchemaNames::Unified => type_name.to_owned(),
        SchemaNames::Prefixed => format!("{}{type_name}", dialect.ns()),
    }
}

fn options_schema() -> Option<schemars::Schema> {
    Some(schemars::schema_for!(SchemaOptions))
}

/// The `zod` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct ZodBackend;

/// The `valibot` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct ValibotBackend;

static ZOD_CODEC: SchemaCodec = SchemaCodec(Dialect::Zod);
static VALIBOT_CODEC: SchemaCodec = SchemaCodec(Dialect::Valibot);

/// The models' templates, the schema modules' and the dialect's runtime,
/// as owned by `$owner`.
macro_rules! schema_templates {
    ($owner:literal, $runtime:literal) => {{
        let [m, st, i, c, b, f] = plain::model_templates!($owner);
        [
            m,
            st,
            i,
            c,
            b,
            f,
            plain::shared_template!($owner, "schemas/module.ts.jinja", "schema/module.ts.jinja"),
            plain::shared_template!($owner, "schemas/index.ts.jinja", "schema/index.ts.jinja"),
            plain::shared_template!(
                $owner,
                "runtime/validation.ts.jinja",
                "schema/runtime/validation.ts.jinja",
                "v2 min v2"
            ),
            Template {
                name: concat!($owner, "/runtime/", $runtime),
                source: include_str!(concat!("../../templates/", $owner, "/runtime/", $runtime)),
            },
        ]
    }};
}

static ZOD_TEMPLATES: &[Template] = &schema_templates!("zod", "zod.ts.jinja");

static VALIBOT_TEMPLATES: &[Template] = &schema_templates!("valibot", "valibot.ts.jinja");

const PROVIDES: &[ModelCap] = &[
    ModelCap::JsonCodec,
    ModelCap::TextCodec,
    ModelCap::FormModels,
    ModelCap::TriStateNull,
    ModelCap::OpenEnums,
    ModelCap::Validation,
];

impl ModelBackend for ZodBackend {
    fn id(&self) -> &'static str {
        "zod"
    }

    fn description(&self) -> &'static str {
        "The plain models plus a Zod 4 schema per type, in ./schemas. Set validation = \"on\" to add the spec's constraints and check request bodies"
    }

    fn provides(&self) -> &'static [ModelCap] {
        PROVIDES
    }

    fn supports(&self) -> &'static [geirs_core::Feature] {
        plain::SUPPORTS
    }

    fn options_schema(&self) -> Option<schemars::Schema> {
        options_schema()
    }

    fn templates(&self) -> &'static [Template] {
        ZOD_TEMPLATES
    }

    fn emit_models(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        emit(cx, out, Dialect::Zod)
    }

    fn codec(&self) -> &dyn CodecContract {
        &ZOD_CODEC
    }
}

impl ModelBackend for ValibotBackend {
    fn id(&self) -> &'static str {
        "valibot"
    }

    fn description(&self) -> &'static str {
        "The plain models plus a Valibot 1 schema per type, in ./schemas. Set validation = \"on\" to add the spec's constraints and check request bodies"
    }

    fn provides(&self) -> &'static [ModelCap] {
        PROVIDES
    }

    fn supports(&self) -> &'static [geirs_core::Feature] {
        plain::SUPPORTS
    }

    fn options_schema(&self) -> Option<schemars::Schema> {
        options_schema()
    }

    fn templates(&self) -> &'static [Template] {
        VALIBOT_TEMPLATES
    }

    fn emit_models(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        emit(cx, out, Dialect::Valibot)
    }

    fn codec(&self) -> &dyn CodecContract {
        &VALIBOT_CODEC
    }
}

fn emit(cx: &EmitCtx, out: &mut Output, dialect: Dialect) -> Result<()> {
    plain::emit(cx, out, dialect.owner(), true)?;
    Gen::new(cx, dialect)?.emit(out)?;
    out.require_dependency(dialect.package(), format!("^{}", dialect.version()))
}

#[derive(Serialize)]
struct ModuleView {
    /// The deprecation comment and the import statements, each group
    /// followed by a blank line.
    prelude: String,
    /// The schemas, separated by blank lines, without a final newline.
    body: String,
}

#[derive(Serialize)]
struct IndexView {
    modules: Vec<String>,
}

#[derive(Serialize)]
struct RuntimeView {
    /// `src/runtime/files.ts` exists (form models with files).
    files: bool,
}

/// What a value of a type is in TypeScript, for the constraints that
/// apply to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    String,
    Number,
    Array,
    Object,
    Other,
}

/// The schema generator of one target.
pub(crate) struct Gen<'a, 'c> {
    cx: &'a EmitCtx<'c>,
    d: Dialect,
    opts: TsOptions,
    /// `validation = "on"`: schemas carry the spec's constraints.
    constraints: bool,
    /// `schema_names = "unified"`.
    unified: bool,
    /// The types that have a shape guard (`isX`) in the models.
    guarded: BTreeSet<TypeId>,
}

/// Where a schema expression is written: the unit's types, and those
/// already defined above it (later or cyclic references go through
/// `lazy`).
#[derive(Default)]
pub(crate) struct Scope {
    unit: BTreeSet<TypeId>,
    defined: BTreeSet<TypeId>,
}

impl<'a, 'c> Gen<'a, 'c> {
    pub(crate) fn new(cx: &'a EmitCtx<'c>, d: Dialect) -> Result<Self> {
        Ok(Self {
            cx,
            d,
            opts: cx.options()?,
            constraints: cx.common_options().validation == Validation::On,
            unified: schema_names(cx) == SchemaNames::Unified,
            guarded: plain::guard_set(cx),
        })
    }

    fn emit(&self, out: &mut Output) -> Result<()> {
        let mut modules = Vec::new();
        let layout: Layout = crate::layout::layout(self.cx);
        for (stem, ids) in &layout.units {
            let path = format!("src/schemas/{stem}.ts");
            let (order, cyclic) = self.order(ids);
            let mut scope = Scope {
                unit: ids.iter().cloned().collect(),
                defined: BTreeSet::new(),
            };
            let mut imp = Vec::new();
            let mut items = Vec::new();
            let mut deprecated = false;
            for id in &order {
                let Some(def) = self.cx.ir.types.get(id) else {
                    continue;
                };
                deprecated |= def.deprecated;
                items.push(self.item(id, def, cyclic.contains(id), &scope, &mut imp));
                scope.defined.insert(id.clone());
            }
            for i in &imp {
                if let Some(p) = imports::parse(i) {
                    let dep = p
                        .specifier
                        .strip_prefix("@model:")
                        .or_else(|| p.specifier.strip_prefix("@schema:"));
                    if let Some(dep) = dep
                        && self
                            .cx
                            .ir
                            .types
                            .get(&TypeId::new(dep))
                            .is_some_and(|d| d.deprecated)
                    {
                        deprecated = true;
                    }
                }
            }
            let mut all = Imports::new();
            all.extend(&imp);
            let layout = &layout;
            let mut imports = all.render(&path, &|id| layout.module_of(id));
            if self.unified {
                imports.push_str(&self.reexports(&path, stem, &order));
            }
            let view = ModuleView {
                prelude: crate::imports::prelude(deprecated, &imports),
                body: items.join("\n").trim_end_matches('\n').to_owned(),
            };
            out.add(
                path,
                self.cx
                    .render(&self.d.template("schemas/module.ts.jinja"), &view)?,
            )?;
            modules.push(format!("./{stem}.js"));
        }
        out.add(
            "src/schemas/index.ts",
            self.cx.render(
                &self.d.template("schemas/index.ts.jinja"),
                &IndexView { modules },
            )?,
        )?;
        out.add(
            "src/runtime/validation.ts",
            self.cx
                .render(&self.d.template("runtime/validation.ts.jinja"), &())?,
        )?;
        let files = out.contains("src/runtime/files.ts");
        out.add(
            format!("src/{}.ts", self.d.runtime()),
            self.cx.render(
                &self
                    .d
                    .template(&format!("runtime/{}.ts.jinja", self.d.package())),
                &RuntimeView { files },
            )?,
        )?;
        Ok(())
    }

    /// `export { decodeX, encodeX, … } from "../models/<stem>.js";`: the
    /// codecs of the unit's types, next to their schemas (unified names).
    fn reexports(&self, path: &str, stem: &str, ids: &[TypeId]) -> String {
        let cx = self.cx;
        let mut names = BTreeSet::new();
        for id in ids {
            let Some(def) = cx.ir.types.get(id) else {
                continue;
            };
            if plain::is_file_form(def) {
                continue;
            }
            let name = exprs::type_name(cx, id);
            names.insert(format!("decode{name}"));
            names.insert(format!("encode{name}"));
            if matches!(&def.kind, TypeKind::Enum(e) if e.open) {
                names.insert(format!("isKnown{name}"));
            }
            if self.guarded.contains(id) {
                names.insert(format!("is{name}"));
            }
        }
        if names.is_empty() {
            return String::new();
        }
        let items: Vec<String> = names.into_iter().collect();
        let module = imports::relative(path, &format!("src/models/{stem}.ts"));
        fmt::import_statement("export", &items, &quote(&module))
    }

    /// The unit's types in definition order (what a schema refers to
    /// first, when it can), and the types on a cycle.
    fn order(&self, ids: &[TypeId]) -> (Vec<TypeId>, BTreeSet<TypeId>) {
        let unit: BTreeSet<&TypeId> = ids.iter().collect();
        let deps = |id: &TypeId| -> Vec<TypeId> {
            let mut out: Vec<TypeId> = Vec::new();
            if let Some(def) = self.cx.ir.types.get(id) {
                for e in geirs_core::edges_of_type(&def.kind) {
                    if unit.contains(&e.target) && !out.contains(&e.target) {
                        out.push(e.target);
                    }
                }
            }
            out
        };
        let mut order = Vec::new();
        let mut seen = BTreeSet::new();
        fn visit(
            id: &TypeId,
            deps: &dyn Fn(&TypeId) -> Vec<TypeId>,
            seen: &mut BTreeSet<TypeId>,
            order: &mut Vec<TypeId>,
        ) {
            if !seen.insert(id.clone()) {
                return;
            }
            for d in deps(id) {
                visit(&d, deps, seen, order);
            }
            order.push(id.clone());
        }
        for id in ids {
            visit(id, &deps, &mut seen, &mut order);
        }
        let mut cyclic = BTreeSet::new();
        for id in ids {
            // Reachable from itself?
            let mut stack = deps(id);
            let mut reached = BTreeSet::new();
            while let Some(n) = stack.pop() {
                if &n == id {
                    cyclic.insert(id.clone());
                    break;
                }
                if reached.insert(n.clone()) {
                    stack.extend(deps(&n));
                }
            }
        }
        (order, cyclic)
    }

    // -- items --------------------------------------------------------------

    fn item(
        &self,
        id: &TypeId,
        def: &TypeDef,
        cyclic: bool,
        scope: &Scope,
        imp: &mut Vec<String>,
    ) -> String {
        let cx = self.cx;
        let type_name = exprs::type_name(cx, id);
        let name = schema_name(cx, self.d, id);
        self.ns(imp); // the schema type below
        let expr = match &def.kind {
            TypeKind::Struct(s) => self.struct_schema(def, s, plain::is_file_form(def), scope, imp),
            TypeKind::Enum(e) => self.enum_schema(e, imp),
            TypeKind::TaggedUnion(u) => self.tagged_union(u, scope, imp),
            TypeKind::UntaggedUnion(u) => self.untagged_union(u, scope, imp),
            TypeKind::Alias(a) => self.schema(&a.target, Some(&def.constraints), scope, imp),
            TypeKind::Tuple(t) => self.tuple_schema(t, scope, imp),
        };
        let mut doc = vec![format!("The schema of {{@link {type_name}}}.")];
        if def.deprecated {
            doc.push(String::new());
            doc.push("@deprecated The API description marks this as deprecated.".to_owned());
        }
        let mut out = String::new();
        // The model type: imported by name, or (unified names, where the
        // schema takes the name) through the namespace `m`, re-exported
        // under its own name.
        let model_ty = if self.unified {
            imp.push(imports::type_namespace(
                "m",
                &format!("@model:{}", id.as_str()),
            ));
            let lines = docs::lines(&def.doc, None, None, def.deprecated);
            out.push_str(&fmt::doc_block(0, &lines));
            out.push_str(&fmt::statement(
                0,
                &format!("export type {type_name} = "),
                &Expr::atom(format!("m.{type_name}")),
                ";",
            ));
            out.push('\n');
            format!("m.{type_name}")
        } else {
            type_name.clone()
        };
        out.push_str(&fmt::doc_block(0, &doc));
        // `unknown` is the schema types' default argument (an alias of
        // `unknown` would trip `no-unnecessary-type-arguments`).
        let ty = match &def.kind {
            TypeKind::Alias(a) if cx.type_expr(&a.target).code == "unknown" => {
                self.d.schema_type("unknown").replace("<unknown>", "")
            }
            _ => {
                if !self.unified {
                    imp.push(imports::model_type(&type_name, id));
                }
                self.d.schema_type(&model_ty)
            }
        };
        // Unified names: the enum's members ride on its schema
        // (`Color.Red`), as on the models' `as const` object.
        let expr = match &def.kind {
            TypeKind::Enum(e) if self.unified => {
                let members = e
                    .variants
                    .iter()
                    .map(|v| {
                        (
                            Some(cx.naming().variant_name(&v.name)),
                            Expr::atom(match &v.value {
                                EnumValue::String(s) => quote(s),
                                EnumValue::Integer(i) => i.to_string(),
                            }),
                        )
                    })
                    .collect();
                Expr::call(
                    "Object.assign",
                    vec![expr, Expr::as_const(Expr::object(members, true))],
                )
            }
            _ => expr,
        };
        if cyclic {
            out.push_str(&fmt::statement(
                0,
                &format!("export const {name}: {ty} = "),
                &expr,
                ";",
            ));
        } else {
            out.push_str(&fmt::statement(
                0,
                &format!("export const {name} = "),
                &expr,
                &format!(" satisfies {ty};"),
            ));
        }
        out
    }

    fn struct_schema(
        &self,
        def: &TypeDef,
        s: &StructDef,
        file_form: bool,
        scope: &Scope,
        imp: &mut Vec<String>,
    ) -> Expr {
        let cx = self.cx;
        let mut entries = Vec::new();
        for f in &s.fields {
            let key = property_key(&cx.naming().field_name(&f.name));
            entries.push((Some(key), self.field_schema(f, file_form, scope, imp)));
        }
        if let Some(a) = &s.additional {
            let values = self.schema(a, None, scope, imp);
            let rest = self.record(values, imp);
            entries.push((
                Some(property_key(&plain::rest_name(s))),
                self.call("exactOptional", vec![rest], imp),
            ));
        }
        let object = self.call("object", vec![Expr::object(entries, true)], imp);
        let checks = self.checks(Kind::Object, Some(&def.constraints), imp);
        self.with_checks(object, checks, imp)
    }

    fn field_schema(
        &self,
        f: &Field,
        file_form: bool,
        scope: &Scope,
        imp: &mut Vec<String>,
    ) -> Expr {
        let cx = self.cx;
        let mut s = if cx.has_pointer_override(&f.source) {
            let t = cx.field_type_expr(f);
            imp.extend(t.imports);
            self.custom(&t.code.to_string(), imp)
        } else if file_form {
            self.form_schema(&f.ty, Some(&f.constraints), scope, imp)
        } else {
            self.schema(&f.ty, Some(&f.constraints), scope, imp)
        };
        if f.nullable {
            s = self.nullable(s, imp);
        }
        if plain::presence(f) == Presence::Optional {
            s = self.call("exactOptional", vec![s], imp);
        }
        s
    }

    /// A field schema of a form-only model: bytes are files.
    fn form_schema(
        &self,
        ty: &TypeRef,
        c: Option<&Constraints>,
        scope: &Scope,
        imp: &mut Vec<String>,
    ) -> Expr {
        match ty {
            TypeRef::Primitive(Primitive::Binary) if !self.cx.is_overridden(ty) => {
                imp.push(imports::src_type("FileUpload", exprs::FILES));
                let guard = self.rt("isFileUpload", imp);
                let ns = self.ns(imp);
                Expr::call(format!("{ns}.custom<FileUpload>"), vec![Expr::atom(guard)])
            }
            TypeRef::Array { items } => {
                let item = self.form_schema(items, c.and_then(|c| c.items.as_deref()), scope, imp);
                let array = self.call("array", vec![item], imp);
                let checks = self.checks(Kind::Array, c, imp);
                self.with_checks(array, checks, imp)
            }
            TypeRef::Nullable { inner } => {
                let s = self.form_schema(inner, c, scope, imp);
                self.nullable(s, imp)
            }
            other => self.schema(other, c, scope, imp),
        }
    }

    fn enum_schema(&self, e: &EnumDef, imp: &mut Vec<String>) -> Expr {
        if e.open {
            let p = match e.repr {
                EnumRepr::String => Primitive::String { format: None },
                EnumRepr::Integer { bits, signed } => Primitive::Integer { bits, signed },
            };
            let (base, checks) = self.primitive(&p, imp);
            return self.with_checks(base, checks, imp);
        }
        let values: Vec<Expr> = e
            .variants
            .iter()
            .map(|v| {
                Expr::atom(match &v.value {
                    EnumValue::String(s) => quote(s),
                    EnumValue::Integer(i) => i.to_string(),
                })
            })
            .collect();
        let f = match (self.d, e.repr) {
            (Dialect::Zod, EnumRepr::String) => "enum",
            (Dialect::Zod, EnumRepr::Integer { .. }) => "literal",
            (Dialect::Valibot, _) => "picklist",
        };
        self.call(f, vec![Expr::Array(values)], imp)
    }

    fn tagged_union(&self, u: &TaggedUnionDef, scope: &Scope, imp: &mut Vec<String>) -> Expr {
        let cx = self.cx;
        let (tag_key, content_key) = tag_keys(cx, u);
        let empty_struct = |pid: &TypeId| {
            matches!(
                cx.ir.types.get(pid).map(|d| &d.kind),
                Some(TypeKind::Struct(s)) if s.fields.is_empty() && s.additional.is_none()
            )
        };
        let mut variants = Vec::new();
        for v in &u.variants {
            let tag = (
                Some(property_key(&tag_key)),
                self.call("literal", vec![Expr::atom(quote(&v.tag_value))], imp),
            );
            let internal = matches!(u.style, TagStyle::Internal { .. });
            let payload = match &v.payload {
                VariantPayload::Unit => None,
                VariantPayload::Struct { id } if internal && empty_struct(id) => None,
                VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                    Some(self.schema(&TypeRef::Named { id: id.clone() }, None, scope, imp))
                }
                VariantPayload::Value { ty } => Some(self.schema(ty, None, scope, imp)),
            };
            let tag_object = |entries, imp: &mut Vec<String>| {
                self.call("object", vec![Expr::object(entries, false)], imp)
            };
            variants.push(match (internal, payload) {
                (_, None) => tag_object(vec![tag], imp),
                (true, Some(p)) => {
                    let o = tag_object(vec![tag], imp);
                    self.intersection(o, p, imp)
                }
                (false, Some(p)) => {
                    let key = property_key(content_key.as_deref().unwrap_or("value"));
                    tag_object(vec![tag, (Some(key), p)], imp)
                }
            });
        }
        if u.open {
            let undefined = self.call("undefined", Vec::new(), imp);
            let tag = (
                Some(property_key(&tag_key)),
                self.call("exactOptional", vec![undefined], imp),
            );
            let raw = match &u.style {
                TagStyle::External => self.call("unknown", Vec::new(), imp),
                _ => {
                    let unknown = self.call("unknown", Vec::new(), imp);
                    self.record(unknown, imp)
                }
            };
            variants.push(self.call(
                "object",
                vec![Expr::object(
                    vec![tag, (Some("$unknown".to_owned()), raw)],
                    false,
                )],
                imp,
            ));
        }
        self.call("union", vec![Expr::Array(variants)], imp)
    }

    fn untagged_union(&self, u: &UntaggedUnionDef, scope: &Scope, imp: &mut Vec<String>) -> Expr {
        let variants = u
            .variants
            .iter()
            .map(|v| self.schema(&v.ty, None, scope, imp))
            .collect();
        let keys = shapes::ValueKeys { cx: self.cx };
        let plan = self.cx.untagged_plan(
            u,
            &PlanOptions {
                keys: &keys,
                ..PlanOptions::default()
            },
        );
        if plan.best_fit {
            let shapes = plan
                .variants
                .iter()
                .map(|v| plain::shapes_expr(&v.shapes))
                .collect();
            Expr::call(
                self.rt("bestFit", imp),
                vec![Expr::Array(variants), Expr::Array(shapes)],
            )
        } else {
            self.call("union", vec![Expr::Array(variants)], imp)
        }
    }

    /// `z.tuple([…])` / `v.strictTuple([…])`: both reject an array of any
    /// other length.
    fn tuple_schema(&self, t: &TupleDef, scope: &Scope, imp: &mut Vec<String>) -> Expr {
        let items = t
            .items
            .iter()
            .map(|i| self.schema(&i.ty, Some(&i.constraints), scope, imp))
            .collect();
        let f = match self.d {
            Dialect::Zod => "tuple",
            Dialect::Valibot => "strictTuple",
        };
        self.call(f, vec![Expr::Array(items)], imp)
    }

    // -- schema expressions -------------------------------------------------

    /// The schema of a value of `ty`, with the constraints `c` (when the
    /// target validates) applied where they mean something.
    pub(crate) fn schema(
        &self,
        ty: &TypeRef,
        c: Option<&Constraints>,
        scope: &Scope,
        imp: &mut Vec<String>,
    ) -> Expr {
        let cx = self.cx;
        if overridden(cx, ty) {
            let t = cx.type_expr(ty);
            imp.extend(t.imports);
            return self.custom(&t.code.to_string(), imp);
        }
        match ty {
            TypeRef::Primitive(p) => {
                let (base, mut checks) = self.primitive(p, imp);
                checks.extend(self.checks(self.kind(ty), c, imp));
                self.with_checks(base, checks, imp)
            }
            TypeRef::Named { id } => {
                let base = self.reference(id, scope, imp);
                let checks = self.checks(self.kind(ty), c, imp);
                self.with_checks(base, checks, imp)
            }
            TypeRef::Array { items } => {
                let item = self.schema(items, c.and_then(|c| c.items.as_deref()), scope, imp);
                let array = self.call("array", vec![item], imp);
                let checks = self.checks(Kind::Array, c, imp);
                self.with_checks(array, checks, imp)
            }
            TypeRef::Map { values } => {
                let v = self.schema(values, c.and_then(|c| c.values.as_deref()), scope, imp);
                let record = self.record(v, imp);
                let checks = self.checks(Kind::Object, c, imp);
                self.with_checks(record, checks, imp)
            }
            TypeRef::Nullable { inner } => {
                let s = self.schema(inner, c, scope, imp);
                if matches!(inner.as_ref(), TypeRef::Primitive(Primitive::JsonValue)) {
                    s
                } else {
                    self.nullable(s, imp)
                }
            }
        }
    }

    /// The schema constant of `id`: imported, defined above, or (defined
    /// below, or this very type) through `lazy`.
    fn reference(&self, id: &TypeId, scope: &Scope, imp: &mut Vec<String>) -> Expr {
        let name = schema_name(self.cx, self.d, id);
        if !scope.unit.contains(id) {
            imp.push(imports::schema_value(&name, id));
            return Expr::atom(name);
        }
        if scope.defined.contains(id) {
            return Expr::atom(name);
        }
        self.call("lazy", vec![Expr::atom(format!("() => {name}"))], imp)
    }

    /// The base schema of a primitive and the checks every value has
    /// (what the decoders guarantee: widths, finite numbers, RFC 3339).
    fn primitive(&self, p: &Primitive, imp: &mut Vec<String>) -> (Expr, Vec<Expr>) {
        let num = |n: i64| Expr::atom(n.to_string());
        match p {
            Primitive::String {
                format: Some(StringFormat::DateTime),
            } => match self.opts.datetime {
                DateTimeMode::Date => (self.call("date", Vec::new(), imp), Vec::new()),
                DateTimeMode::String => {
                    let re = Expr::atom(self.rt("DATE_TIME", imp));
                    (
                        self.call("string", Vec::new(), imp),
                        vec![self.call("regex", vec![re], imp)],
                    )
                }
            },
            Primitive::String { .. } => (self.call("string", Vec::new(), imp), Vec::new()),
            Primitive::Bool => (self.call("boolean", Vec::new(), imp), Vec::new()),
            Primitive::JsonValue => (self.call("unknown", Vec::new(), imp), Vec::new()),
            Primitive::Binary => {
                let f = match self.d {
                    Dialect::Zod => "instanceof",
                    Dialect::Valibot => "instance",
                };
                (
                    self.call(f, vec![Expr::atom("Uint8Array")], imp),
                    Vec::new(),
                )
            }
            Primitive::Float { .. } => match self.d {
                Dialect::Zod => (self.call("number", Vec::new(), imp), Vec::new()),
                Dialect::Valibot => (
                    self.call("number", Vec::new(), imp),
                    vec![self.call("finite", Vec::new(), imp)],
                ),
            },
            Primitive::Integer { bits, signed } => {
                let range: Option<(i64, i64)> = match (bits, signed) {
                    (8, true) => Some((-128, 127)),
                    (16, true) => Some((-32768, 32767)),
                    (32, true) => Some((-2_147_483_648, 2_147_483_647)),
                    (8, false) => Some((0, 255)),
                    (16, false) => Some((0, 65535)),
                    (32, false) => Some((0, 4_294_967_295)),
                    _ => None,
                };
                match self.d {
                    Dialect::Zod => match (bits, signed, range) {
                        (32, true, _) => (self.call("int32", Vec::new(), imp), Vec::new()),
                        (32, false, _) => (self.call("uint32", Vec::new(), imp), Vec::new()),
                        (_, _, Some((lo, hi))) => (
                            self.call("int", Vec::new(), imp),
                            vec![
                                self.call("gte", vec![num(lo)], imp),
                                self.call("lte", vec![num(hi)], imp),
                            ],
                        ),
                        (_, false, None) => (
                            self.call("int", Vec::new(), imp),
                            vec![self.call("gte", vec![num(0)], imp)],
                        ),
                        (_, true, None) => (self.call("int", Vec::new(), imp), Vec::new()),
                    },
                    Dialect::Valibot => {
                        let base = self.call("number", Vec::new(), imp);
                        let checks = match range {
                            Some((lo, hi)) => vec![
                                self.call("integer", Vec::new(), imp),
                                self.call("minValue", vec![num(lo)], imp),
                                self.call("maxValue", vec![num(hi)], imp),
                            ],
                            None if !signed => vec![
                                self.call("safeInteger", Vec::new(), imp),
                                self.call("minValue", vec![num(0)], imp),
                            ],
                            None => vec![self.call("safeInteger", Vec::new(), imp)],
                        };
                        (base, checks)
                    }
                }
            }
        }
    }

    /// What a value of `ty` is (aliases followed), for constraints.
    fn kind(&self, ty: &TypeRef) -> Kind {
        let mut t = ty;
        for _ in 0..=self.cx.ir.types.len() {
            if overridden(self.cx, t) {
                return Kind::Other;
            }
            match t {
                TypeRef::Primitive(Primitive::String {
                    format: Some(StringFormat::DateTime),
                }) if self.opts.datetime == DateTimeMode::Date => return Kind::Other,
                TypeRef::Primitive(Primitive::String { .. }) => return Kind::String,
                TypeRef::Primitive(Primitive::Integer { .. } | Primitive::Float { .. }) => {
                    return Kind::Number;
                }
                TypeRef::Primitive(_) => return Kind::Other,
                TypeRef::Array { .. } => return Kind::Array,
                TypeRef::Map { .. } => return Kind::Object,
                TypeRef::Nullable { .. } => return Kind::Other,
                TypeRef::Named { id } => match self.cx.ir.types.get(id).map(|d| &d.kind) {
                    Some(TypeKind::Alias(a)) => t = &a.target,
                    Some(TypeKind::Struct(_)) => return Kind::Object,
                    _ => return Kind::Other,
                },
            }
        }
        Kind::Other
    }

    /// The checks of the spec's constraints `c` that apply to a `kind`
    /// value (none when the target does not validate).
    fn checks(&self, kind: Kind, c: Option<&Constraints>, imp: &mut Vec<String>) -> Vec<Expr> {
        let Some(c) = c.filter(|_| self.constraints) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let z = self.d == Dialect::Zod;
        let n = |v: &serde_json::Number| Expr::atom(v.to_string());
        let u = |v: u64| Expr::atom(v.to_string());
        match kind {
            Kind::String => {
                if let Some(v) = c.min_length {
                    out.push(self.call("minLength", vec![u(v)], imp));
                }
                if let Some(v) = c.max_length {
                    out.push(self.call("maxLength", vec![u(v)], imp));
                }
                if let Some(p) = &c.pattern {
                    let re = Expr::call(self.rt("pattern", imp), vec![Expr::atom(quote(p))]);
                    out.push(self.call("regex", vec![re], imp));
                }
            }
            Kind::Number => {
                let names = if z {
                    ["gte", "lte", "gt", "lt"]
                } else {
                    ["minValue", "maxValue", "gtValue", "ltValue"]
                };
                let bounds = [
                    &c.minimum,
                    &c.maximum,
                    &c.exclusive_minimum,
                    &c.exclusive_maximum,
                ];
                for (f, b) in names.iter().zip(bounds) {
                    if let Some(v) = b {
                        out.push(self.call(f, vec![n(v)], imp));
                    }
                }
                if let Some(v) = &c.multiple_of {
                    out.push(self.call("multipleOf", vec![n(v)], imp));
                }
            }
            Kind::Array => {
                if let Some(v) = c.min_items {
                    out.push(self.call("minLength", vec![u(v)], imp));
                }
                if let Some(v) = c.max_items {
                    out.push(self.call("maxLength", vec![u(v)], imp));
                }
                if c.unique_items {
                    out.push(Expr::call(self.rt("uniqueItems", imp), Vec::new()));
                }
            }
            Kind::Object => {
                if let Some(v) = c.min_properties {
                    out.push(Expr::call(self.rt("minProperties", imp), vec![u(v)]));
                }
                if let Some(v) = c.max_properties {
                    out.push(Expr::call(self.rt("maxProperties", imp), vec![u(v)]));
                }
            }
            Kind::Other => {}
        }
        out
    }

    // -- dialect ------------------------------------------------------------

    /// The library namespace (`z`), recorded as an import.
    fn ns(&self, imp: &mut Vec<String>) -> &'static str {
        imp.push(imports::namespace(self.d.ns(), self.d.package()));
        self.d.ns()
    }

    /// `z.<f>(args)`.
    fn call(&self, f: &str, args: Vec<Expr>, imp: &mut Vec<String>) -> Expr {
        let ns = self.ns(imp);
        Expr::call(format!("{ns}.{f}"), args)
    }

    /// A helper of the dialect's runtime (recorded as an import).
    fn rt(&self, name: &str, imp: &mut Vec<String>) -> String {
        imp.push(imports::src_value(name, self.d.runtime()));
        name.to_owned()
    }

    /// `base` with `checks`: `checked(base, …)` (Zod), `v.pipe(base, …)`.
    fn with_checks(&self, base: Expr, checks: Vec<Expr>, imp: &mut Vec<String>) -> Expr {
        if checks.is_empty() {
            return base;
        }
        let mut args = vec![base];
        args.extend(checks);
        match self.d {
            Dialect::Zod => Expr::call(self.rt("checked", imp), args),
            Dialect::Valibot => self.call("pipe", args, imp),
        }
    }

    fn nullable(&self, s: Expr, imp: &mut Vec<String>) -> Expr {
        self.call("nullable", vec![s], imp)
    }

    fn record(&self, values: Expr, imp: &mut Vec<String>) -> Expr {
        let key = self.call("string", Vec::new(), imp);
        self.call("record", vec![key, values], imp)
    }

    fn intersection(&self, a: Expr, b: Expr, imp: &mut Vec<String>) -> Expr {
        match self.d {
            Dialect::Zod => self.call("intersection", vec![a, b], imp),
            Dialect::Valibot => self.call("intersect", vec![Expr::Array(vec![a, b])], imp),
        }
    }

    /// Any value, typed `ty` (a `[targets.types]` override).
    fn custom(&self, ty: &str, imp: &mut Vec<String>) -> Expr {
        let ns = self.ns(imp);
        match self.d {
            Dialect::Zod => Expr::call(format!("{ns}.custom<{ty}>"), Vec::new()),
            Dialect::Valibot => {
                let any = self.rt("isAny", imp);
                Expr::call(format!("{ns}.custom<{ty}>"), vec![Expr::atom(any)])
            }
        }
    }
}

/// The TypeScript properties of a tagged union that hold the tag and, for
/// adjacent and external unions, the payload.
fn tag_keys(cx: &EmitCtx, u: &TaggedUnionDef) -> (String, Option<String>) {
    let key = |wire: &str| cx.naming().field_name(&geirs_core::Name::for_value(wire));
    match &u.style {
        TagStyle::Internal { tag } => (key(tag), None),
        TagStyle::Adjacent { tag, content } => (key(tag), Some(key(content))),
        TagStyle::External => ("tag".to_owned(), Some("value".to_owned())),
    }
}

/// `true` when `ty` (this node) is replaced by a `[targets.types]` override.
fn overridden(cx: &EmitCtx, ty: &TypeRef) -> bool {
    cx.replaces(ty)
}

/// The schema expression of `ty` for code outside the schema modules (the
/// codec's `validate` snippet), with its imports.
pub(crate) fn schema_expr(cx: &EmitCtx, d: Dialect, ty: &TypeRef) -> (String, Vec<String>) {
    let mut imp = Vec::new();
    let code = match Gen::new(cx, d) {
        Ok(g) => g.schema(ty, None, &Scope::default(), &mut imp).flat(),
        Err(_) => "undefined".to_owned(),
    };
    (code, imp)
}
