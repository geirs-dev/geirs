//! Emission of the individual items: enums, structs (models and form
//! dataclasses), union variants and aliases.

use std::collections::BTreeSet;

use geirs_core::{
    EnumDef, EnumRepr, EnumValue, Field, Ir, Presence, Primitive, StructDef, TagStyle,
    TaggedUnionDef, TypeDef, TypeId, TypeKind, TypeRef, UntaggedUnionDef, UntaggedVariant,
    walk_type_ref,
};
use geirs_plugin::untagged::PlanOptions;
use geirs_plugin::{EmitCtx, Result};
use serde::Serialize;

use super::Gen;
use crate::docs;
use crate::model_plan::{Member, TagMember, VariantBody, field_names, indent};
use crate::naming;
use crate::shapes::{Container, shapes_literal};
use crate::units::layout;

const DEPRECATED_TYPE: &str = "this type is deprecated in the API description";
const DEPRECATED_FIELD: &str = "this field is deprecated in the API description";

#[derive(Serialize)]
struct ClassView {
    decorators: Vec<String>,
    name: String,
    bases: String,
    body: Vec<String>,
}

/// The view of `pydantic2/struct.py.jinja`.
#[derive(Serialize)]
struct StructView {
    name: String,
    base: &'static str,
    deprecated_message: String,
    doc: Vec<String>,
    extra: &'static str,
    revalidate: bool,
    bytes: bool,
    fields: Vec<FieldView>,
    methods: Vec<Vec<String>>,
}

/// One field of a [`StructView`].
#[derive(Serialize)]
struct FieldView {
    name: String,
    ty: String,
    optional: bool,
    nullable: bool,
    alias: String,
    constraint_args: Vec<String>,
    read_only: bool,
    deprecated_message: String,
    fixed: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct EnumView {
    decorators: Vec<String>,
    name: String,
    base: String,
    doc: Vec<String>,
    members: Vec<EnumMemberView>,
}

#[derive(Serialize)]
struct EnumMemberView {
    name: String,
    value: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct AliasView {
    name: String,
    expr: String,
    doc: Vec<String>,
    recursive: bool,
}

/// `true` for a group that is one field line (no docstring, no method).
fn is_plain_field(group: &[String]) -> bool {
    match group {
        [line] => {
            !line.starts_with("model_config")
                && !line.starts_with("def ")
                && !line.starts_with('@')
                && !line.starts_with("\"\"\"")
                && line.contains(": ")
        }
        _ => false,
    }
}

/// How the pieces of a model class are put together.
struct ModelSpec {
    name: String,
    bases: String,
    decorators: Vec<String>,
    doc: Vec<String>,
    /// `Some(allow_extra)` writes `model_config`; `None` inherits it.
    config: Option<Extra>,
    bytes: bool,
    /// Field groups (a field line and its docstring).
    members: Vec<Vec<String>>,
    /// Method groups.
    methods: Vec<Vec<String>>,
}

#[derive(Clone, Copy)]
enum Extra {
    Ignore,
    Allow,
}

impl Gen<'_> {
    // -- shared pieces -------------------------------------------------------

    fn class_view(
        &self,
        decorators: Vec<String>,
        name: &str,
        bases: &str,
        groups: Vec<Vec<String>>,
    ) -> Result<String> {
        let mut body = Vec::new();
        let mut previous_plain = false;
        for g in groups.into_iter().filter(|g| !g.is_empty()) {
            // Fields without a docstring sit together; everything else is
            // set apart by a blank line.
            let plain = is_plain_field(&g);
            if !body.is_empty() && !(plain && previous_plain) {
                body.push(String::new());
            }
            previous_plain = plain;
            body.extend(indent(&g));
        }
        if body.is_empty() {
            body.push("    pass".to_owned());
        }
        self.cx.render(
            "pydantic2/class.py.jinja",
            &ClassView {
                decorators,
                name: name.to_owned(),
                bases: bases.to_owned(),
                body,
            },
        )
    }

    fn deprecated_decorator(&self, deprecated: bool) -> Vec<String> {
        if deprecated {
            self.need("import typing_extensions");
            vec![format!(
                "typing_extensions.deprecated({})",
                self.lit(DEPRECATED_TYPE)
            )]
        } else {
            Vec::new()
        }
    }

    fn model_class(&self, spec: ModelSpec) -> Result<String> {
        self.need("import pydantic");
        let mut groups = vec![docs::docstring(&spec.doc)];
        if let Some(extra) = spec.config {
            let extra = match extra {
                Extra::Ignore => "ignore",
                Extra::Allow => "allow",
            };
            let mut args = vec![
                "populate_by_name=True".to_owned(),
                format!("extra=\"{extra}\""),
                "protected_namespaces=()".to_owned(),
            ];
            if self.validating() {
                args.push("revalidate_instances=\"always\"".to_owned());
            }
            if spec.bytes {
                args.push("ser_json_bytes=\"base64\"".to_owned());
                args.push("val_json_bytes=\"base64\"".to_owned());
            }
            groups.push(vec![format!(
                "model_config = pydantic.ConfigDict({})",
                args.join(", ")
            )]);
        }
        groups.extend(spec.members);
        groups.extend(spec.methods);
        self.rebuild(&spec.name);
        self.class_view(spec.decorators, &spec.name, &spec.bases, groups)
    }

    /// `name: ann = rhs` plus the attribute docstring.
    fn member(name: &str, ann: &str, rhs: Option<&str>, doc: &[String]) -> Vec<String> {
        let mut lines = vec![match rhs {
            Some(r) => format!("{name}: {ann} = {r}"),
            None => format!("{name}: {ann}"),
        }];
        lines.extend(docs::docstring(doc));
        lines
    }

    fn field_call(args: &[String]) -> String {
        format!("pydantic.Field({})", args.join(", "))
    }

    fn tag_member(&self, tag: &TagMember) -> Vec<String> {
        self.need("import typing");
        let value = self.lit(&tag.value);
        let ann = format!("typing.Literal[{value}]");
        let mut args = vec![value];
        if tag.member.renamed() {
            args.push(format!("alias={}", self.lit(&tag.member.wire)));
        }
        let rhs = if args.len() == 1 {
            args[0].clone()
        } else {
            self.need("import pydantic");
            Self::field_call(&args)
        };
        Self::member(
            &tag.member.py,
            &ann,
            Some(&rhs),
            &[format!("Always {}.", docs::code(&tag.value))],
        )
    }

    /// The tag always counts as set, so `exclude_unset` keeps it.
    fn tag_post_init(&self, py: &str) -> Vec<String> {
        vec![
            "def model_post_init(self, _context: object, /) -> None:".to_owned(),
            format!(
                "    self.model_fields_set.add({})  # the tag is never left out",
                self.lit(py)
            ),
        ]
    }

    // -- enums ---------------------------------------------------------------

    pub(super) fn enum_item(&self, def: &TypeDef, e: &EnumDef) -> Result<String> {
        let name = self.type_name_of(def);
        let base = match (&e.repr, e.open) {
            (EnumRepr::String, false) => {
                self.need("import enum");
                "enum.StrEnum"
            }
            (EnumRepr::String, true) => {
                self.runtime();
                self.flags().open_str = true;
                "_model_runtime.OpenStrEnum"
            }
            (EnumRepr::Integer { .. }, false) => {
                self.need("import enum");
                "enum.IntEnum"
            }
            (EnumRepr::Integer { .. }, true) => {
                self.runtime();
                self.flags().open_int = true;
                "_model_runtime.OpenIntEnum"
            }
        };
        let members = e
            .variants
            .iter()
            .map(|v| EnumMemberView {
                name: naming::enum_member(&v.name),
                value: match &v.value {
                    EnumValue::String(s) => self.lit(s),
                    EnumValue::Integer(i) => i.to_string(),
                },
                doc: indent(&docs::docstring(&docs::paragraphs(&v.doc, &[]))),
            })
            .collect();
        let doc = indent(&docs::docstring(&self.type_doc(def, &[])));
        self.cx.render(
            "pydantic2/enum.py.jinja",
            &EnumView {
                decorators: self.deprecated_decorator(def.deprecated),
                name,
                base: base.to_owned(),
                doc,
                members,
            },
        )
    }

    fn type_name_of(&self, def: &TypeDef) -> String {
        self.naming().type_name(&def.name)
    }

    fn type_doc(&self, def: &TypeDef, extra: &[String]) -> Vec<String> {
        let mut extra = extra.to_vec();
        if let Some(c) = docs::constraints_paragraph(&def.constraints) {
            extra.push(c);
        }
        docs::paragraphs(&def.doc, &extra)
    }

    // -- structs -------------------------------------------------------------

    pub(super) fn struct_item(&self, id: &TypeId, def: &TypeDef, s: &StructDef) -> Result<String> {
        let name = self.type_name(id);
        let form_only = def.usage.form
            && !def.usage.json
            && s.fields.iter().any(|f| geirs_core::contains_binary(&f.ty));
        if form_only {
            return self.form_class(def, &name, s);
        }
        let mut has_bytes_field = false;
        let names = field_names(self.naming(), s, &[]);
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        let mut fixed_names = Vec::new();
        for (f, name) in s.fields.iter().zip(&names) {
            has_bytes_field |= geirs_core::contains_binary(&f.ty);
            if let Some(v) = f.fixed.as_ref().and_then(|v| v.as_str()) {
                fields.push(self.fixed_field_view(f, name, v));
                methods.push(self.fixed_validator(name, v));
                fixed_names.push(name.clone());
            } else {
                fields.push(self.field_view(f, name));
            }
        }
        if !fixed_names.is_empty() {
            methods.push(self.fixed_post_init(&fixed_names));
        }
        self.need("import pydantic");
        let mut doc_extra = Vec::new();
        if s.additional.is_some() {
            doc_extra.push(
                "Properties the schema does not declare are kept in `model_extra`.".to_owned(),
            );
        }
        let deprecated_message = if def.deprecated {
            self.need("import typing_extensions");
            self.lit(DEPRECATED_TYPE)
        } else {
            String::new()
        };
        self.rebuild(&name);
        self.cx.render(
            "pydantic2/struct.py.jinja",
            &StructView {
                name,
                base: "pydantic.BaseModel",
                deprecated_message,
                doc: docs::docstring(&self.type_doc(def, &doc_extra)),
                extra: if s.additional.is_some() {
                    "allow"
                } else {
                    "ignore"
                },
                revalidate: self.validating(),
                bytes: has_bytes_field,
                fields,
                methods,
            },
        )
    }

    /// The view of one struct field.
    fn field_view(&self, f: &Field, name: &str) -> FieldView {
        self.need("import pydantic");
        let mut value = self.field_ty(f);
        let mut constraint_args = Vec::new();
        if self.validating() && !self.cx.has_pointer_override(&f.source) {
            value = self.nested_constrained(&f.ty, value, &f.constraints);
            let parts = self.constraint_parts(&f.ty, &f.constraints);
            if !parts.validators.is_empty() {
                self.need("import typing");
                value = format!("typing.Annotated[{value}, {}]", parts.validators.join(", "));
            }
            constraint_args = parts.args;
        }
        let notes = docs::field_notes(name, f);
        FieldView {
            name: name.to_owned(),
            ty: value,
            optional: f.presence == Presence::Optional,
            nullable: f.nullable,
            alias: if name == f.wire_name {
                String::new()
            } else {
                self.lit(&f.wire_name)
            },
            constraint_args,
            read_only: f.read_only,
            deprecated_message: if f.deprecated {
                self.lit(DEPRECATED_FIELD)
            } else {
                String::new()
            },
            fixed: String::new(),
            doc: docs::docstring(&docs::compact(&f.doc, &notes)),
        }
    }

    /// A fixed field (ADR `normalize-fixed-tag-fields`): a literal with its value as the default.
    fn fixed_field_view(&self, f: &Field, name: &str, value: &str) -> FieldView {
        self.need("import pydantic");
        self.need("import typing");
        let lit = self.lit(value);
        let mut notes = vec![format!("always {}, not an argument", docs::code(value))];
        if name != f.wire_name {
            notes.push(format!("sent as {}", docs::code(&f.wire_name)));
        }
        FieldView {
            name: name.to_owned(),
            ty: format!("typing.Literal[{lit}]"),
            optional: false,
            nullable: false,
            alias: if name == f.wire_name {
                String::new()
            } else {
                self.lit(&f.wire_name)
            },
            constraint_args: Vec::new(),
            read_only: false,
            deprecated_message: String::new(),
            fixed: lit,
            doc: docs::docstring(&docs::compact(&f.doc, &notes)),
        }
    }

    /// Whatever is decoded or passed, a fixed field holds its value.
    fn fixed_validator(&self, py: &str, value: &str) -> Vec<String> {
        vec![
            format!(
                "@pydantic.field_validator({}, mode=\"before\")",
                self.lit(py)
            ),
            "@classmethod".to_owned(),
            format!("def _fixed_{py}(cls, _value: object) -> str:"),
            format!("    return {}", self.lit(value)),
        ]
    }

    /// A fixed field always counts as set, so `exclude_unset` keeps it.
    fn fixed_post_init(&self, names: &[String]) -> Vec<String> {
        let mut lines = vec!["def model_post_init(self, _context: object, /) -> None:".to_owned()];
        for n in names {
            lines.push(format!("    self.model_fields_set.add({})", self.lit(n)));
        }
        lines
    }

    /// The type of a form dataclass field: bytes become `_model_runtime.FileInput`.
    fn form_ty(&self, ty: &TypeRef) -> String {
        match ty {
            TypeRef::Primitive(Primitive::Binary) => {
                self.runtime();
                self.flags().file = true;
                "_model_runtime.FileInput".to_owned()
            }
            TypeRef::Array { items } => format!("list[{}]", self.form_ty(items)),
            TypeRef::Nullable { inner } => format!("{} | None", self.form_ty(inner)),
            other => self.ty(other),
        }
    }

    /// A form-only type with a file: a plain dataclass without JSON codec.
    fn form_class(&self, def: &TypeDef, name: &str, s: &StructDef) -> Result<String> {
        self.need("import dataclasses");
        let mut members = Vec::new();
        let mut taken: BTreeSet<String> = BTreeSet::new();
        for f in &s.fields {
            let fname = self.naming().field_name(&f.name);
            taken.insert(fname.clone());
            let value = self.form_ty(&f.ty);
            let optional = f.presence == Presence::Optional;
            let ann = if optional || f.nullable {
                format!("{value} | None")
            } else {
                value
            };
            let mut extra = Vec::new();
            if fname != f.wire_name {
                extra.push(format!("sent as the {} part", docs::code(&f.wire_name)));
            }
            members.push(Self::member(
                &fname,
                &ann,
                optional.then_some("None"),
                &docs::compact(&f.doc, &extra),
            ));
        }
        if let Some(additional) = &s.additional {
            let mut fname = "additional_properties".to_owned();
            while taken.contains(&fname) {
                fname.push('_');
            }
            let value = self.form_ty(additional);
            members.push(Self::member(
                &fname,
                &format!("dict[str, {value}]"),
                Some("dataclasses.field(default_factory=dict)"),
                &["Properties not declared by the schema.".to_owned()],
            ));
        }
        let doc = self.type_doc(
            def,
            &[
                "Sent as a form body only (multipart or form-urlencoded); it has no JSON encoding."
                    .to_owned(),
            ],
        );
        let mut groups = vec![docs::docstring(&doc)];
        groups.extend(members);
        self.class_view(
            {
                let mut d = vec!["dataclasses.dataclass(kw_only=True)".to_owned()];
                d.extend(self.deprecated_decorator(def.deprecated));
                d
            },
            name,
            "",
            groups,
        )
    }

    // -- unions --------------------------------------------------------------

    /// The shared variant classes built on struct `id` (see
    /// [`crate::model_plan::SharedVariant`]).
    pub(super) fn shared_variant_classes(&self, id: &TypeId, def: &TypeDef) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for sv in self.plan.shared_variants(id) {
            let mut doc = docs::paragraphs(&def.doc, &[]);
            if doc.is_empty() {
                let unions: Vec<String> = sv
                    .unions
                    .iter()
                    .map(|u| docs::code(&self.type_name(u)))
                    .collect();
                doc.push(format!(
                    "The {} variant of {}.",
                    docs::code(&sv.tag.value),
                    unions.join(", ")
                ));
            }
            let tag = &sv.tag;
            out.push(self.model_class(ModelSpec {
                name: sv.class.clone(),
                bases: self.ty(&TypeRef::Named { id: id.clone() }),
                decorators: Vec::new(),
                doc,
                config: None,
                bytes: false,
                members: vec![self.tag_member(tag)],
                methods: vec![self.tag_post_init(&tag.member.py)],
            })?);
        }
        Ok(out)
    }

    pub(super) fn union_classes(&self, id: &TypeId, u: &TaggedUnionDef) -> Result<Vec<String>> {
        let Some(up) = self.plan.union(id) else {
            return Ok(Vec::new());
        };
        let union_name = self.type_name(id);
        let mut out = Vec::new();
        for (v, vp) in u.variants.iter().zip(&up.variants) {
            let Some(class) = vp.own_class() else {
                continue;
            };
            let summary = format!(
                "The {} variant of {}.",
                docs::code(&v.tag_value),
                docs::code(&union_name)
            );
            let mut doc = docs::paragraphs(&v.doc, &[]);
            if doc.is_empty() {
                doc.push(summary);
            }
            match &vp.body {
                VariantBody::Subclass { tag, base: pid } => {
                    let base = self.ty(&TypeRef::Named { id: pid.clone() });
                    out.push(self.model_class(ModelSpec {
                        name: class.clone(),
                        bases: base,
                        decorators: Vec::new(),
                        doc,
                        config: None,
                        bytes: false,
                        members: vec![self.tag_member(tag)],
                        methods: vec![self.tag_post_init(&tag.member.py)],
                    })?);
                }
                VariantBody::Tag(tag) => {
                    out.push(self.model_class(ModelSpec {
                        name: class.clone(),
                        bases: "pydantic.BaseModel".to_owned(),
                        decorators: Vec::new(),
                        doc,
                        config: Some(Extra::Ignore),
                        bytes: false,
                        members: vec![self.tag_member(tag)],
                        methods: vec![self.tag_post_init(&tag.member.py)],
                    })?);
                }
                VariantBody::Wrapper {
                    tag,
                    field,
                    inner,
                    inner_tag,
                } => {
                    out.push(self.nested_wrapper(
                        class,
                        tag,
                        field,
                        inner,
                        inner_tag.as_deref(),
                        doc,
                    )?);
                }
                VariantBody::Content { tag, content, ty } => {
                    let ty = self.ty(ty);
                    let rhs = content
                        .renamed()
                        .then(|| Self::field_call(&[format!("alias={}", self.lit(&content.wire))]));
                    out.push(self.model_class(ModelSpec {
                        name: class.clone(),
                        bases: "pydantic.BaseModel".to_owned(),
                        decorators: Vec::new(),
                        doc,
                        config: Some(Extra::Ignore),
                        bytes: false,
                        members: vec![
                            self.tag_member(tag),
                            Self::member(&content.py, &ty, rhs.as_deref(), &[]),
                        ],
                        methods: vec![self.tag_post_init(&tag.member.py)],
                    })?);
                }
                VariantBody::Keyed { member, ty } => {
                    let ty = self.ty(ty);
                    let rhs = member
                        .renamed()
                        .then(|| Self::field_call(&[format!("alias={}", self.lit(&member.wire))]));
                    out.push(self.model_class(ModelSpec {
                        name: class.clone(),
                        bases: "pydantic.BaseModel".to_owned(),
                        decorators: Vec::new(),
                        doc,
                        config: Some(Extra::Ignore),
                        bytes: false,
                        members: vec![Self::member(&member.py, &ty, rhs.as_deref(), &[])],
                        methods: Vec::new(),
                    })?);
                }
                VariantBody::Unit => {}
            }
        }
        if let Some(unknown) = &up.unknown {
            out.push(self.unknown_class(up.tag.as_ref(), unknown, &union_name)?);
        }
        Ok(out)
    }

    fn nested_wrapper(
        &self,
        class: &str,
        tag: &TagMember,
        field: &str,
        inner: &TypeId,
        inner_tag: Option<&str>,
        doc: Vec<String>,
    ) -> Result<String> {
        self.need("import typing");
        self.runtime();
        self.flags().nested = true;
        let outer = &tag.member.wire;
        let inner_ty = self.ty(&TypeRef::Named { id: inner.clone() });
        let mut doc = doc;
        doc.push(String::new());
        doc.push(format!(
            "On the wire the properties of the inner union sit beside {}; in Python they are in `{field}`.",
            docs::code(outer)
        ));
        let methods = vec![
            self.tag_post_init(&tag.member.py),
            vec![
                "@pydantic.model_validator(mode=\"before\")".to_owned(),
                "@classmethod".to_owned(),
                "def _nest(cls, data: object) -> object:".to_owned(),
                format!(
                    "    return _model_runtime.nest(data, {}, {}, {})",
                    self.lit(outer),
                    self.lit(inner_tag.unwrap_or_default()),
                    self.lit(field)
                ),
            ],
            vec![
                "@pydantic.model_serializer(mode=\"wrap\")".to_owned(),
                "def _flatten(self, handler: pydantic.SerializerFunctionWrapHandler) -> dict[str, typing.Any]:"
                    .to_owned(),
                format!("    return _model_runtime.flatten(handler(self), {})", self.lit(field)),
            ],
        ];
        self.model_class(ModelSpec {
            name: class.to_owned(),
            bases: "pydantic.BaseModel".to_owned(),
            decorators: Vec::new(),
            doc,
            config: Some(Extra::Ignore),
            bytes: false,
            members: vec![
                self.tag_member(tag),
                Self::member(field, &inner_ty, None, &[]),
            ],
            methods,
        })
    }

    fn unknown_class(&self, tag: Option<&Member>, class: &str, union_name: &str) -> Result<String> {
        self.need("import pydantic");
        let doc = vec![
            format!(
                "A value of {} with a tag this client does not know.",
                docs::code(union_name)
            ),
            String::new(),
            "The whole value is kept and written back unchanged.".to_owned(),
        ];
        match tag {
            None => {
                self.need("import typing");
                self.rebuild(class);
                let groups = vec![docs::docstring(&doc)];
                self.class_view(Vec::new(), class, "pydantic.RootModel[typing.Any]", groups)
            }
            Some(tag) => {
                let mut args = Vec::new();
                if tag.renamed() {
                    args.push(format!("alias={}", self.lit(&tag.wire)));
                }
                let rhs = (!args.is_empty()).then(|| Self::field_call(&args));
                self.model_class(ModelSpec {
                    name: class.to_owned(),
                    bases: "pydantic.BaseModel".to_owned(),
                    decorators: Vec::new(),
                    doc,
                    config: Some(Extra::Allow),
                    bytes: false,
                    members: vec![Self::member(
                        &tag.py,
                        "str",
                        rhs.as_deref(),
                        &["The tag as received.".to_owned()],
                    )],
                    methods: Vec::new(),
                })
            }
        }
    }

    // -- aliases -------------------------------------------------------------

    /// Aliases, untagged unions and union aliases, dependencies first.
    pub(super) fn alias_items(&self) -> Result<Vec<String>> {
        let (order, recursive) = alias_order(self.cx.ir, &|id| self.here(id));
        let mut out = Vec::new();
        for id in order.iter().chain(&recursive) {
            let is_rec = recursive.contains(id);
            if let Some(code) = self.alias_item(id, is_rec)? {
                out.push(code);
            }
        }
        Ok(out)
    }

    fn alias_item(&self, id: &TypeId, recursive: bool) -> Result<Option<String>> {
        let Some(def) = self.cx.ir.types.get(id) else {
            return Ok(None);
        };
        let name = self.type_name(id);
        self.need("import typing");
        let (expr, doc_extra) = match &def.kind {
            TypeKind::Alias(a) => (
                self.constrained(&a.target, self.ty(&a.target), &def.constraints),
                Vec::new(),
            ),
            TypeKind::UntaggedUnion(u) => self.untagged_expr(u),
            TypeKind::TaggedUnion(u) => (self.union_expr(id, u), self.union_doc(u)),
            TypeKind::Tuple(t) => {
                let members: Vec<String> = t
                    .items
                    .iter()
                    .map(|i| self.constrained(&i.ty, self.ty(&i.ty), &i.constraints))
                    .collect();
                let mut extra = vec![format!(
                    "A JSON array of exactly {} items; any other length fails to decode.",
                    t.items.len()
                )];
                for (i, item) in t.items.iter().enumerate() {
                    if let Some(text) = item
                        .doc
                        .summary
                        .as_deref()
                        .or(item.doc.description.as_deref())
                    {
                        extra.push(format!(
                            "Position {i}: {}",
                            text.lines().next().unwrap_or_default()
                        ));
                    }
                }
                (format!("tuple[{}]", members.join(", ")), extra)
            }
            _ => return Ok(None),
        };
        let doc = docs::docstring(&self.type_doc(def, &doc_extra));
        let expr = if recursive {
            // The alias refers to itself: a string holds the expression.
            self.need("import typing_extensions");
            let string = format!("{expr:?}");
            self.strings.borrow_mut().push(expr);
            string
        } else {
            expr
        };
        Ok(Some(self.cx.render(
            "pydantic2/alias.py.jinja",
            &AliasView {
                name,
                expr,
                doc,
                recursive,
            },
        )?))
    }

    /// The type expression and the doc paragraphs of an untagged union.
    fn untagged_expr(&self, u: &UntaggedUnionDef) -> (String, Vec<String>) {
        let members: Vec<String> = u.variants.iter().map(|v| self.ty(&v.ty)).collect();
        // A `|` union keeps one member per Python type, so object variants
        // of one type leave nothing to rank.
        let merged = |v: &UntaggedVariant| self.ty(&v.ty);
        let plan = self.cx.untagged_plan(
            u,
            &PlanOptions {
                merged: Some(&merged),
                ..PlanOptions::default()
            },
        );
        if !plan.best_fit {
            return (
                members.join(" | "),
                vec![
                    "Untagged: decoding keeps the member that fits best (pydantic's smart mode)."
                        .to_owned(),
                ],
            );
        }
        self.runtime();
        self.flags().best_fit = true;
        let members: Vec<String> = members
            .iter()
            .zip(&plan.variants)
            .map(|(ty, planned)| {
                format!(
                    "typing.Annotated[{ty}, _model_runtime.Member({}, {})]",
                    self.lit(ty),
                    shapes_literal(&planned.shapes, Container::Tuple, &|n| self.lit(n))
                )
            })
            .collect();
        (
            format!(
                "typing.Annotated[{}, _model_runtime.BestFit()]",
                members.join(" | ")
            ),
            vec![
                "Untagged: decoding keeps the member that fits and knows the most of the object's keys (pydantic's smart mode chooses between equal ones)."
                    .to_owned(),
            ],
        )
    }

    fn union_doc(&self, u: &TaggedUnionDef) -> Vec<String> {
        let mut out = vec![match &u.style {
            TagStyle::Internal { tag } => format!(
                "Tagged by the {} property, next to the variant's fields.",
                docs::code(tag)
            ),
            TagStyle::External => {
                "Tagged by the single key of an object (a bare string for variants without data)."
                    .to_owned()
            }
            TagStyle::Adjacent { tag, content } => format!(
                "Tagged by the {} property; the data is in {}.",
                docs::code(tag),
                docs::code(content)
            ),
        }];
        if u.open {
            out.push(
                "Open: a value with an unknown tag decodes into the `Unknown` model and is written back unchanged."
                    .to_owned(),
            );
        }
        out
    }

    /// The type expression of a union alias.
    fn union_expr(&self, id: &TypeId, u: &TaggedUnionDef) -> String {
        let Some(up) = self.plan.union(id) else {
            return "typing.Any".to_owned();
        };
        self.need("import typing");
        self.need("import pydantic");
        let tag_of = |i: usize| self.lit(&u.variants[i].tag_value);
        // Members, in variant order, then the unknown model.
        let mut members: Vec<(String, String)> = Vec::new(); // (type, tag literal)
        for (i, vp) in up.variants.iter().enumerate() {
            let ty = match vp.class_name() {
                Some(c) => c.clone(),
                None => format!("typing.Literal[{}]", tag_of(i)),
            };
            members.push((ty, tag_of(i)));
        }
        let unknown_tag = {
            self.runtime();
            "_model_runtime.UNKNOWN_TAG".to_owned()
        };
        if let Some(unk) = &up.unknown {
            members.push((unk.clone(), unknown_tag.clone()));
        }
        let plain = |m: &[(String, String)]| {
            m.iter()
                .map(|(t, _)| t.as_str())
                .collect::<Vec<_>>()
                .join(" | ")
        };
        let tagged = |m: &[(String, String)]| {
            m.iter()
                .map(|(t, tag)| format!("typing.Annotated[{t}, pydantic.Tag({tag})]"))
                .collect::<Vec<_>>()
                .join(" | ")
        };
        let known: Vec<String> = {
            let mut k: Vec<String> = u.variants.iter().map(|v| self.lit(&v.tag_value)).collect();
            k.sort();
            k
        };
        match &up.tag {
            Some(tag) => {
                if u.open {
                    self.runtime();
                    self.flags().tag = true;
                    format!(
                        "typing.Annotated[{}, pydantic.Discriminator(_model_runtime.TagDiscriminator({}, {}, frozenset({{{}}})))]",
                        tagged(&members),
                        self.lit(&tag.wire),
                        self.lit(&tag.py),
                        known.join(", ")
                    )
                } else if members.len() == 1 {
                    members[0].0.clone()
                } else {
                    format!(
                        "typing.Annotated[{}, pydantic.Field(discriminator={})]",
                        plain(&members),
                        self.lit(&tag.py)
                    )
                }
            }
            None => {
                if !u.open && members.len() == 1 {
                    return members[0].0.clone();
                }
                self.runtime();
                self.flags().external = true;
                let classes: Vec<String> = up
                    .variants
                    .iter()
                    .enumerate()
                    .filter_map(|(i, vp)| vp.class_name().map(|c| format!("({}, {c})", tag_of(i))))
                    .collect();
                let units: Vec<String> = up
                    .variants
                    .iter()
                    .enumerate()
                    .filter(|(_, vp)| vp.class.is_none())
                    .map(|(i, _)| tag_of(i))
                    .collect();
                let classes = if classes.len() == 1 {
                    format!("({},)", classes[0])
                } else {
                    format!("({})", classes.join(", "))
                };
                let units = if units.is_empty() {
                    "frozenset()".to_owned()
                } else {
                    format!("frozenset({{{}}})", units.join(", "))
                };
                format!(
                    "typing.Annotated[{}, pydantic.Discriminator(_model_runtime.ExternalDiscriminator({classes}, {units}, {}))]",
                    tagged(&members),
                    up.unknown.clone().unwrap_or_else(|| "None".to_owned())
                )
            }
        }
    }
}

/// The aliases, tuples and unions of one module: first those that can be
/// defined in order, then those written as strings because they refer to
/// themselves or to another of those.
fn alias_order(ir: &Ir, here: &dyn Fn(&TypeId) -> bool) -> (Vec<TypeId>, Vec<TypeId>) {
    let nodes: Vec<&TypeId> = ir
        .types
        .iter()
        .filter(|(id, d)| {
            here(id)
                && matches!(
                    d.kind,
                    TypeKind::Alias(_)
                        | TypeKind::Tuple(_)
                        | TypeKind::UntaggedUnion(_)
                        | TypeKind::TaggedUnion(_)
                )
        })
        .map(|(id, _)| id)
        .collect();
    let node_set: BTreeSet<&TypeId> = nodes.iter().copied().collect();
    let deps = |id: &TypeId| -> BTreeSet<TypeId> {
        let mut out = BTreeSet::new();
        let mut add = |t: &TypeRef| {
            walk_type_ref(t, &mut |r, _| {
                if let TypeRef::Named { id: d } = r
                    && node_set.contains(d)
                {
                    out.insert(d.clone());
                }
            });
        };
        match ir.types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Alias(a)) => add(&a.target),
            Some(TypeKind::UntaggedUnion(u)) => u.variants.iter().for_each(|v| add(&v.ty)),
            Some(TypeKind::Tuple(t)) => t.items.iter().for_each(|i| add(&i.ty)),
            _ => {}
        }
        out
    };
    let mut done: BTreeSet<TypeId> = BTreeSet::new();
    let mut order: Vec<TypeId> = Vec::new();
    while let Some(id) = nodes
        .iter()
        .find(|id| !done.contains(**id) && deps(id).iter().all(|d| done.contains(d) && d != **id))
    {
        done.insert((*id).clone());
        order.push((*id).clone());
    }
    let recursive = nodes
        .into_iter()
        .filter(|id| !done.contains(*id))
        .cloned()
        .collect();
    (order, recursive)
}

/// The types the models write as `typing_extensions.TypeAliasType` strings.
pub(crate) fn string_aliases(cx: &EmitCtx) -> BTreeSet<TypeId> {
    layout(cx)
        .units
        .iter()
        .flat_map(|unit| {
            let ids: BTreeSet<&TypeId> = unit.ids.iter().collect();
            alias_order(cx.ir, &|id| ids.contains(id)).1
        })
        .collect()
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use geirs_core::Diagnostics;
    use geirs_testkit::views::assert_view;

    fn field(name: &str) -> FieldView {
        FieldView {
            name: name.to_owned(),
            ty: "int".to_owned(),
            optional: false,
            nullable: false,
            alias: String::new(),
            constraint_args: Vec::new(),
            read_only: false,
            deprecated_message: String::new(),
            fixed: String::new(),
            doc: Vec::new(),
        }
    }

    #[test]
    fn struct_view_matches_its_template() {
        let set = geirs_plugin::TemplateSet::new(
            super::super::TEMPLATES,
            None,
            &mut Diagnostics::default(),
        )
        .unwrap();
        let view = StructView {
            name: "Pet".to_owned(),
            base: "pydantic.BaseModel",
            deprecated_message: "\"old\"".to_owned(),
            doc: vec!["\"\"\"A pet.\"\"\"".to_owned()],
            extra: "allow",
            revalidate: true,
            bytes: true,
            fields: vec![
                field("plain"),
                field("also_plain"),
                FieldView {
                    optional: true,
                    nullable: true,
                    alias: "\"alsoPlain\"".to_owned(),
                    constraint_args: vec!["ge=1".to_owned()],
                    read_only: true,
                    deprecated_message: "\"old\"".to_owned(),
                    doc: vec!["\"\"\"Docs.\"\"\"".to_owned()],
                    ..field("loaded")
                },
                FieldView {
                    optional: true,
                    ..field("only_default")
                },
            ],
            methods: Vec::new(),
        };
        let out = assert_view(&set, "pydantic2/struct.py.jinja", &view, &[]);
        let expected = "\
@typing_extensions.deprecated(\"old\")
class Pet(pydantic.BaseModel):
    \"\"\"A pet.\"\"\"

    model_config = pydantic.ConfigDict(populate_by_name=True, extra=\"allow\", protected_namespaces=(), revalidate_instances=\"always\", ser_json_bytes=\"base64\", val_json_bytes=\"base64\")

    plain: int
    also_plain: int

    loaded: int | None = pydantic.Field(default=None, alias=\"alsoPlain\", ge=1, exclude=True, deprecated=\"old\")
    \"\"\"Docs.\"\"\"

    only_default: int | None = None
";
        assert_eq!(out, expected);
    }
}
