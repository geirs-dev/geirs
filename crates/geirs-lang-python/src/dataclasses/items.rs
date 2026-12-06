//! Emission of the individual items: enums, structs (models and form
//! dataclasses), union variants, aliases and `decode_*` functions.

use std::collections::BTreeSet;

use geirs_core::{
    EnumDef, EnumRepr, EnumValue, Field, Presence, Primitive, StructDef, TagStyle, TaggedUnionDef,
    TypeDef, TypeId, TypeKind, TypeRef, walk_type_ref,
};
use geirs_plugin::Result;
use serde::Serialize;

use super::Gen;
use super::codec::kind_words;
use super::plan::{field_names, is_form_only};
use crate::docs;
use crate::model_plan::{Member, TagMember, VariantBody, free_name, indent};
use crate::naming;
use crate::options::PythonVersion;
use crate::shapes::{Container, shapes_literal};

const DEPRECATED_TYPE: &str = "this type is deprecated in the API description";
const DATACLASS: &str = "dataclasses.dataclass(slots=True, kw_only=True)";

#[derive(Serialize)]
struct ClassView {
    decorators: Vec<String>,
    name: String,
    bases: String,
    body: Vec<String>,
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
}

#[derive(Serialize)]
struct FunctionView {
    name: String,
    ret: String,
    doc: Vec<String>,
    body: Vec<String>,
}

/// The view of `dataclasses/struct.py.jinja`.
#[derive(Serialize)]
struct StructView {
    name: String,
    deprecation: String,
    doc: Vec<String>,
    fields: Vec<FieldView>,
    methods: Vec<Vec<String>>,
}

/// One field of a [`StructView`].
#[derive(Serialize)]
struct FieldView {
    name: String,
    ty: String,
    default: String,
    doc: Vec<String>,
}

/// `true` for a group that is one field line (no docstring, no method).
fn is_plain_field(group: &[String]) -> bool {
    match group {
        [line] => !line.starts_with('@') && !line.starts_with("\"\"\"") && line.contains(": "),
        _ => false,
    }
}

/// A field line and its docstring.
fn member(name: &str, ann: &str, rhs: Option<&str>, doc: &[String]) -> Vec<String> {
    let mut lines = vec![match rhs {
        Some(r) => format!("{name}: {ann} = {r}"),
        None => format!("{name}: {ann}"),
    }];
    lines.extend(docs::docstring(doc));
    lines
}

/// One struct field as the codec sees it.
pub(super) struct FieldPlan<'f> {
    pub f: &'f Field,
    pub name: String,
    pub decoder: String,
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
            "dataclasses/class.py.jinja",
            &ClassView {
                decorators,
                name: name.to_owned(),
                bases: bases.to_owned(),
                body,
            },
        )
    }

    /// The decorators of a dataclass: deprecation outside, then the
    /// dataclass.
    fn dataclass_decorators(&self, deprecated: bool) -> Vec<String> {
        self.need("import dataclasses");
        let mut d = self.deprecated_decorator(deprecated);
        d.push(DATACLASS.to_owned());
        d
    }

    fn deprecated_decorator(&self, deprecated: bool) -> Vec<String> {
        if !deprecated {
            return Vec::new();
        }
        let message = self.lit(DEPRECATED_TYPE);
        if self.opts.python >= PythonVersion::V313 {
            self.need("import warnings");
            vec![format!("warnings.deprecated({message})")]
        } else {
            self.flags.borrow_mut().deprecated = true;
            self.checking
                .borrow_mut()
                .insert("from typing_extensions import deprecated".to_owned());
            vec![format!("deprecated({message})")]
        }
    }

    fn type_doc(&self, def: &TypeDef, extra: &[String]) -> Vec<String> {
        let mut extra = extra.to_vec();
        if let Some(c) = docs::constraints_paragraph(&def.constraints) {
            extra.push(c);
        }
        docs::paragraphs(&def.doc, &extra)
    }

    /// `from_json_value`: `prelude` lines, then `return <ret>`.
    fn decode_method(&self, prelude: &[String], ret: &str) -> Vec<String> {
        let mut lines = vec![
            "@classmethod".to_owned(),
            format!(
                "def from_json_value(cls, value: object, path: str = \"$\") -> {}:",
                self.self_type()
            ),
            "    \"\"\"Decodes a JSON value (`json.loads` output); raises `codec.DecodeError`.\"\"\""
                .to_owned(),
        ];
        lines.extend(prelude.iter().map(|l| format!("    {l}")));
        lines.push(format!("    return {ret}"));
        lines
    }

    /// `to_json_value` returning `ret`.
    fn encode_method(ret_ty: &str, ret: &str) -> Vec<String> {
        vec![
            format!("def to_json_value(self) -> {ret_ty}:"),
            "    \"\"\"The JSON value (`json.dumps` input).\"\"\"".to_owned(),
            format!("    return {ret}"),
        ]
    }

    /// `{"k": v, ...}` from `(wire, expression)` pairs, `spread` first.
    fn dict_literal(&self, spread: Option<&str>, entries: &[(String, String)]) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(s) = spread {
            parts.push(format!("**{s}"));
        }
        parts.extend(entries.iter().map(|(k, v)| format!("{}: {v}", self.lit(k))));
        format!("{{{}}}", parts.join(", "))
    }

    fn tag_member(&self, tag: &TagMember) -> Vec<String> {
        self.need("import dataclasses");
        let value = self.lit(&tag.value);
        let mut doc = vec![format!("Always {}.", docs::code(&tag.value))];
        if tag.member.renamed() {
            doc.push(String::new());
            doc.push(format!("Sent as {}.", docs::code(&tag.member.wire)));
        }
        member(
            &tag.member.py,
            &format!("typing.Literal[{value}]"),
            Some(&format!("dataclasses.field(default={value}, init=False)")),
            &doc,
        )
    }

    // -- enums ---------------------------------------------------------------

    pub(super) fn enum_item(&self, def: &TypeDef, e: &EnumDef) -> Result<String> {
        let name = self.naming().type_name(&def.name);
        let base = match (&e.repr, e.open) {
            (EnumRepr::String, false) => {
                self.need("import enum");
                "enum.StrEnum"
            }
            (EnumRepr::String, true) => {
                self.flags.borrow_mut().open_str = true;
                "_model_runtime.OpenStrEnum"
            }
            (EnumRepr::Integer { .. }, false) => {
                self.need("import enum");
                "enum.IntEnum"
            }
            (EnumRepr::Integer { .. }, true) => {
                self.flags.borrow_mut().open_int = true;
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
        let extra = if e.open {
            vec!["Open: a value it does not list decodes into a member named `UNKNOWN` that keeps the value.".to_owned()]
        } else {
            Vec::new()
        };
        let doc = indent(&docs::docstring(&self.type_doc(def, &extra)));
        self.cx.render(
            "dataclasses/enum.py.jinja",
            &EnumView {
                decorators: self.deprecated_decorator(def.deprecated),
                name,
                base: base.to_owned(),
                doc,
                members,
            },
        )
    }

    // -- structs -------------------------------------------------------------

    pub(super) fn struct_item(&self, id: &TypeId, def: &TypeDef, s: &StructDef) -> Result<String> {
        let name = self.plan.name_of(id);
        if is_form_only(def) {
            return self.form_class(def, &name, s);
        }
        let fields: Vec<FieldPlan> = field_names(self.naming(), s)
            .into_iter()
            .zip(&s.fields)
            .map(|(name, f)| FieldPlan {
                decoder: self.field_decoder(f),
                f,
                name,
            })
            .collect();
        let mut members: Vec<FieldView> = fields.iter().map(|fp| self.field_view(fp)).collect();
        let extra = s.additional.as_ref().map(|ty| {
            let mut fname = "additional_properties".to_owned();
            while fields.iter().any(|f| f.name == fname) || super::plan::METHODS.contains(&&*fname)
            {
                fname.push('_');
            }
            (fname, ty)
        });
        let mut doc_extra = Vec::new();
        if let Some((fname, ty)) = &extra {
            let value = self.ty(ty);
            members.push(FieldView {
                name: fname.clone(),
                ty: format!("dict[str, {value}]"),
                default: "dataclasses.field(default_factory=_model_runtime.empty_object)"
                    .to_owned(),
                doc: docs::docstring(&["Properties the schema does not declare.".to_owned()]),
            });
            doc_extra.push(format!(
                "Properties the schema does not declare are kept in `{fname}`."
            ));
        }

        // from_json_value
        let mut args: Vec<String> = fields
            .iter()
            .filter(|fp| fp.f.fixed.is_none())
            .map(|fp| {
                // Required nullable: present, possibly `null` (absent is an error).
                let (getter, decoder) = match (fp.f.presence, fp.f.nullable) {
                    (Presence::Required, false) => ("required", fp.decoder.clone()),
                    (Presence::Required, true) => (
                        "required",
                        format!("_model_runtime.nullable({})", fp.decoder),
                    ),
                    (Presence::Optional, true) => ("tri_state", fp.decoder.clone()),
                    (Presence::Optional, false) => ("optional", fp.decoder.clone()),
                };
                format!(
                    "{}=data.{getter}({}, {decoder})",
                    fp.name,
                    self.lit(&fp.f.wire_name),
                )
            })
            .collect();
        if let Some((fname, ty)) = &extra {
            let known: Vec<String> = fields.iter().map(|f| self.lit(&f.f.wire_name)).collect();
            let known = match known.as_slice() {
                [one] => format!("({one},)"),
                _ => format!("({})", known.join(", ")),
            };
            args.push(format!(
                "{fname}=data.extras({known}, {})",
                self.decoder(ty)
            ));
        }
        let from = if args.is_empty() {
            self.decode_method(
                &["_model_runtime.expect_object(value, path)".to_owned()],
                "cls()",
            )
        } else {
            self.decode_method(
                &["data = _model_runtime.Object(value, path)".to_owned()],
                &format!("cls({})", args.join(", ")),
            )
        };

        // to_json_value
        let entries: Vec<(String, String)> = fields
            .iter()
            .filter(|fp| !fp.f.read_only)
            .map(|fp| {
                if let Some(v) = fp.f.fixed.as_ref().and_then(|v| v.as_str()) {
                    return (fp.f.wire_name.clone(), self.lit(v));
                }
                let v = format!("self.{}", fp.name);
                let v = if fp.f.presence == Presence::Optional && !fp.f.nullable {
                    format!("_model_runtime.absent_if_none({v})")
                } else {
                    v
                };
                (fp.f.wire_name.clone(), v)
            })
            .collect();
        let spread = extra.as_ref().map(|(f, _)| format!("self.{f}"));
        let to = if entries.is_empty() && spread.is_none() {
            Self::encode_method("dict[str, object]", "{}")
        } else {
            Self::encode_method(
                "dict[str, object]",
                &format!(
                    "_model_runtime.json_object({})",
                    self.dict_literal(spread.as_deref(), &entries)
                ),
            )
        };
        let mut methods = vec![from, to];
        if let Some(v) =
            self.validate_method(&fields, extra.as_ref().map(|(f, t)| (f.as_str(), *t)))
        {
            methods.push(v);
        }

        self.need("import dataclasses");
        let deprecation = self
            .deprecated_decorator(def.deprecated)
            .pop()
            .unwrap_or_default();
        self.cx.render(
            "dataclasses/struct.py.jinja",
            &StructView {
                name,
                deprecation,
                doc: docs::docstring(&self.type_doc(def, &doc_extra)),
                fields: members,
                methods,
            },
        )
    }

    /// The view of one struct field.
    fn field_view(&self, fp: &FieldPlan) -> FieldView {
        let f = fp.f;
        if let Some(v) = f.fixed.as_ref().and_then(|v| v.as_str()) {
            let lit = self.lit(v);
            self.need("import dataclasses");
            self.need("import typing");
            let mut extra = vec![format!("always {}, not an argument", docs::code(v))];
            if fp.name != f.wire_name {
                extra.push(format!("sent as {}", docs::code(&f.wire_name)));
            }
            return FieldView {
                name: fp.name.clone(),
                ty: format!("typing.Literal[{lit}]"),
                default: format!("dataclasses.field(default={lit}, init=False)"),
                doc: docs::docstring(&docs::compact(&f.doc, &extra)),
            };
        }
        let value = self.field_ty(f);
        let (ann, rhs) = match (f.presence, f.nullable) {
            (Presence::Required, false) => (value, None),
            (Presence::Required, true) => (format!("{value} | None"), None),
            (Presence::Optional, false) => (format!("{value} | None"), Some("None")),
            (Presence::Optional, true) => (
                format!("{value} | _model_runtime.Unset | None"),
                Some("_model_runtime.UNSET"),
            ),
        };
        let mut extra = Vec::new();
        if fp.name != f.wire_name {
            extra.push(format!("sent as {}", docs::code(&f.wire_name)));
        }
        if f.presence == Presence::Optional && f.nullable {
            extra.push("`UNSET` (the default) leaves it out, `None` sends `null`".to_owned());
        }
        extra.extend(docs::field_notes(&fp.name, f));
        if f.deprecated {
            extra.push("deprecated in the API description".to_owned());
        }
        FieldView {
            name: fp.name.clone(),
            ty: ann,
            default: rhs.unwrap_or_default().to_owned(),
            doc: docs::docstring(&docs::compact(&f.doc, &extra)),
        }
    }

    /// The type of a form dataclass field: bytes become `_model_runtime.FileInput`.
    fn form_ty(&self, ty: &TypeRef) -> String {
        match ty {
            TypeRef::Primitive(Primitive::Binary) => {
                self.flags.borrow_mut().file = true;
                "_model_runtime.FileInput".to_owned()
            }
            TypeRef::Array { items } => format!("list[{}]", self.form_ty(items)),
            TypeRef::Nullable { inner } => format!("{} | None", self.form_ty(inner)),
            other => self.ty(other),
        }
    }

    /// A form-only type with a file: a plain dataclass without JSON codec.
    fn form_class(&self, def: &TypeDef, name: &str, s: &StructDef) -> Result<String> {
        let mut members = Vec::new();
        let names = field_names(self.naming(), s);
        for (f, fname) in s.fields.iter().zip(&names) {
            let value = self.form_ty(&f.ty);
            let optional = f.presence == Presence::Optional;
            let ann = if optional || f.nullable {
                format!("{value} | None")
            } else {
                value
            };
            let mut extra = Vec::new();
            if *fname != f.wire_name {
                extra.push(format!("sent as the {} part", docs::code(&f.wire_name)));
            }
            members.push(member(
                fname,
                &ann,
                optional.then_some("None"),
                &docs::compact(&f.doc, &extra),
            ));
        }
        if let Some(additional) = &s.additional {
            let mut fname = "additional_properties".to_owned();
            while names.contains(&fname) {
                fname.push('_');
            }
            let value = self.form_ty(additional);
            members.push(member(
                &fname,
                &format!("dict[str, {value}]"),
                Some("dataclasses.field(default_factory=_model_runtime.empty_object)"),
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
        self.class_view(self.dataclass_decorators(def.deprecated), name, "", groups)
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
                    .map(|u| docs::code(&self.plan.name_of(u)))
                    .collect();
                doc.push(format!(
                    "The {} variant of {}.",
                    docs::code(&sv.tag.value),
                    unions.join(", ")
                ));
            }
            let tag = &sv.tag;
            let tag_lit = self.lit(&tag.member.wire);
            let base = self.plan.name_of(id);
            let to = Self::encode_method(
                "dict[str, object]",
                &format!(
                    "_model_runtime.with_tag({tag_lit}, self.{}, {base}.to_json_value(self))",
                    tag.member.py
                ),
            );
            let mut groups = vec![docs::docstring(&doc)];
            groups.push(self.tag_member(tag));
            groups.push(to);
            out.push(self.class_view(
                self.dataclass_decorators(false),
                &sv.class,
                &base,
                groups,
            )?);
        }
        Ok(out)
    }

    pub(super) fn union_classes(&self, id: &TypeId, u: &TaggedUnionDef) -> Result<Vec<String>> {
        let Some(up) = self.plan.union(id) else {
            return Ok(Vec::new());
        };
        let union_name = self.plan.name_of(id);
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
            let (bases, members, methods) = match &vp.body {
                VariantBody::Subclass { tag, base: pid } => {
                    let tag_lit = self.lit(&tag.member.wire);
                    // A subclass of the payload: its fields and decoder, plus the tag.
                    let base = self.plan.name_of(pid);
                    let to = Self::encode_method(
                        "dict[str, object]",
                        &format!(
                            "_model_runtime.with_tag({tag_lit}, self.{}, {base}.to_json_value(self))",
                            tag.member.py
                        ),
                    );
                    (base, vec![self.tag_member(tag)], vec![to])
                }
                VariantBody::Tag(tag) => {
                    let tag_lit = self.lit(&tag.member.wire);
                    let from = self.decode_method(
                        &["_model_runtime.expect_object(value, path)".to_owned()],
                        "cls()",
                    );
                    let to = Self::encode_method(
                        "dict[str, object]",
                        &format!("{{{tag_lit}: self.{}}}", tag.member.py),
                    );
                    (String::new(), vec![self.tag_member(tag)], vec![from, to])
                }
                VariantBody::Wrapper {
                    tag, field, inner, ..
                } => {
                    let tag_lit = self.lit(&tag.member.wire);
                    let inner = TypeRef::Named { id: inner.clone() };
                    let inner_ty = self.ty(&inner);
                    doc.push(String::new());
                    doc.push(format!(
                        "On the wire the properties of the inner union sit beside {}; here they are in `{field}`.",
                        docs::code(&tag.member.wire)
                    ));
                    let d = self.decoder(&inner);
                    let from = self.decode_method(
                        &[],
                        &format!(
                            "cls({field}={d}(_model_runtime.without(value, {tag_lit}, path), path))"
                        ),
                    );
                    let to = Self::encode_method(
                        "dict[str, object]",
                        &format!(
                            "_model_runtime.with_tag({tag_lit}, self.{}, _model_runtime.to_json(self.{field}))",
                            tag.member.py
                        ),
                    );
                    (
                        String::new(),
                        vec![self.tag_member(tag), member(field, &inner_ty, None, &[])],
                        vec![from, to],
                    )
                }
                VariantBody::Content { tag, content, ty } => {
                    let tag_lit = self.lit(&tag.member.wire);
                    let ann = self.ty(ty);
                    let d = self.decoder(ty);
                    let content_lit = self.lit(&content.wire);
                    let mut cdoc = Vec::new();
                    if content.renamed() {
                        cdoc.push(format!("Sent as {}.", docs::code(&content.wire)));
                    }
                    let from = self.decode_method(
                        &["data = _model_runtime.expect_object(value, path)".to_owned()],
                        &format!(
                            "cls({}=_model_runtime.required(data, {content_lit}, path, {d}))",
                            content.py
                        ),
                    );
                    let to = Self::encode_method(
                        "dict[str, object]",
                        &format!(
                            "_model_runtime.json_object({{{tag_lit}: self.{}, {content_lit}: self.{}}})",
                            tag.member.py, content.py
                        ),
                    );
                    (
                        String::new(),
                        vec![self.tag_member(tag), member(&content.py, &ann, None, &cdoc)],
                        vec![from, to],
                    )
                }
                VariantBody::Keyed { member: field, ty } => {
                    let ann = self.ty(ty);
                    let d = self.decoder(ty);
                    let fname = &field.py;
                    let key = self.lit(&field.wire);
                    let mut fdoc = Vec::new();
                    if field.renamed() {
                        fdoc.push(format!("Sent as {}.", docs::code(&field.wire)));
                    }
                    let from = self.decode_method(
                        &["data = _model_runtime.expect_object(value, path)".to_owned()],
                        &format!("cls({fname}=_model_runtime.required(data, {key}, path, {d}))"),
                    );
                    let to = Self::encode_method(
                        "dict[str, object]",
                        &format!("_model_runtime.json_object({{{key}: self.{fname}}})"),
                    );
                    (
                        String::new(),
                        vec![member(fname, &ann, None, &fdoc)],
                        vec![from, to],
                    )
                }
                VariantBody::Unit => continue,
            };
            let mut groups = vec![docs::docstring(&doc)];
            groups.extend(members);
            groups.extend(methods);
            out.push(self.class_view(self.dataclass_decorators(false), class, &bases, groups)?);
        }
        if let Some(unknown) = &up.unknown {
            out.push(self.unknown_class(up.tag.as_ref(), unknown, &union_name)?);
        }
        Ok(out)
    }

    fn unknown_class(&self, tag: Option<&Member>, class: &str, union_name: &str) -> Result<String> {
        let doc = vec![
            format!(
                "A value of {} with a tag this client does not know.",
                docs::code(union_name)
            ),
            String::new(),
            "It is kept as received and written back unchanged.".to_owned(),
        ];
        let (members, methods) = match tag {
            None => {
                let from =
                    self.decode_method(&[], "cls(value=_model_runtime.decode_any(value, path))");
                let to = Self::encode_method("object", "_model_runtime.to_json(self.value)");
                (
                    vec![member(
                        "value",
                        "typing.Any",
                        None,
                        &["The value as received.".to_owned()],
                    )],
                    vec![from, to],
                )
            }
            Some(tag) => {
                let rest = free_name("properties".to_owned(), |n| n == tag.py);
                let tag_lit = self.lit(&tag.wire);
                let from = self.decode_method(
                    &["data = _model_runtime.expect_object(value, path)".to_owned()],
                    &format!(
                        "cls({}=_model_runtime.required(data, {tag_lit}, path, _model_runtime.decode_str), {rest}=_model_runtime.extras(data, ({tag_lit},), path, _model_runtime.decode_any))",
                        tag.py
                    ),
                );
                let to = Self::encode_method(
                    "dict[str, object]",
                    &format!(
                        "_model_runtime.json_object({{**self.{rest}, {tag_lit}: self.{}}})",
                        tag.py
                    ),
                );
                let mut tdoc = vec!["The tag as received.".to_owned()];
                if tag.renamed() {
                    tdoc.push(String::new());
                    tdoc.push(format!("Sent as {}.", docs::code(&tag.wire)));
                }
                (
                    vec![
                        member(&tag.py, "str", None, &tdoc),
                        member(
                            &rest,
                            "dict[str, typing.Any]",
                            Some("dataclasses.field(default_factory=_model_runtime.empty_object)"),
                            &["The other properties, as received.".to_owned()],
                        ),
                    ],
                    vec![from, to],
                )
            }
        };
        let mut groups = vec![docs::docstring(&doc)];
        groups.extend(members);
        groups.extend(methods);
        self.class_view(self.dataclass_decorators(false), class, "", groups)
    }

    // -- aliases -------------------------------------------------------------

    /// Aliases, untagged unions and union aliases, dependencies first.
    pub(super) fn alias_items(&self) -> Result<Vec<String>> {
        let cx = self.cx;
        let nodes: Vec<&TypeId> = cx
            .ir
            .types
            .iter()
            .filter(|(id, d)| {
                self.here(id)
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
            match cx.ir.types.get(id).map(|d| &d.kind) {
                Some(TypeKind::Alias(a)) => add(&a.target),
                Some(TypeKind::UntaggedUnion(u)) => u.variants.iter().for_each(|v| add(&v.ty)),
                Some(TypeKind::Tuple(t)) => t.items.iter().for_each(|i| add(&i.ty)),
                _ => {}
            }
            out
        };
        let mut done: BTreeSet<TypeId> = BTreeSet::new();
        let mut order: Vec<TypeId> = Vec::new();
        while let Some(id) = nodes.iter().find(|id| {
            !done.contains(**id) && deps(id).iter().all(|d| done.contains(d) && d != **id)
        }) {
            done.insert((*id).clone());
            order.push((*id).clone());
        }
        let recursive: Vec<TypeId> = nodes
            .iter()
            .filter(|id| !done.contains(**id))
            .map(|id| (*id).clone())
            .collect();
        let mut out = Vec::new();
        for id in order.iter().chain(&recursive) {
            if let Some(code) = self.alias_item(id, recursive.contains(id))? {
                out.push(code);
            }
        }
        Ok(out)
    }

    fn alias_item(&self, id: &TypeId, recursive: bool) -> Result<Option<String>> {
        let Some(def) = self.cx.ir.types.get(id) else {
            return Ok(None);
        };
        let name = self.plan.name_of(id);
        let function = self.plan.function(id).unwrap_or_default();
        let (expr, doc_extra) = match &def.kind {
            TypeKind::Alias(a) => (
                self.ty(&a.target),
                vec![format!("Decoded by `{function}`.")],
            ),
            TypeKind::UntaggedUnion(u) => {
                let members: Vec<String> = u.variants.iter().map(|v| self.ty(&v.ty)).collect();
                let order = if self.untagged_plan(id, u).best_fit {
                    "by how many of the object's keys they know, equal ones in the order above (the spec's)"
                } else {
                    "in the order above (the spec's)"
                };
                (
                    union_none_last(&members),
                    vec![format!(
                        "Untagged: `{function}` tries the members {order}, each only on the JSON types it accepts, and keeps the first that decodes (a struct fits when its required fields do)."
                    )],
                )
            }
            TypeKind::TaggedUnion(u) => (self.union_expr(id, u), self.union_doc(u, &function)),
            TypeKind::Tuple(t) => {
                let members: Vec<String> = t.items.iter().map(|i| self.ty(&i.ty)).collect();
                let mut extra = vec![format!(
                    "A JSON array of exactly {} items; `{function}` rejects any other length.",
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
        // An alias that refers to itself: the expression is a string.
        let expr = if recursive {
            let string = format!("{expr:?}");
            self.strings.borrow_mut().push(expr);
            string
        } else {
            expr
        };
        Ok(Some(self.cx.render(
            "dataclasses/alias.py.jinja",
            &AliasView { name, expr, doc },
        )?))
    }

    fn union_doc(&self, u: &TaggedUnionDef, function: &str) -> Vec<String> {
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
                "Open: a value with an unknown tag decodes into the `Unknown` class and is written back unchanged."
                    .to_owned(),
            );
        }
        out.push(format!("Decoded by `{function}`."));
        out
    }

    /// The members of a tagged union alias: variant classes in order
    /// (`typing.Literal["Key"]` for unit variants of an external union),
    /// then the unknown class.
    fn union_expr(&self, id: &TypeId, u: &TaggedUnionDef) -> String {
        let Some(up) = self.plan.union(id) else {
            return "typing.Any".to_owned();
        };
        let mut members: Vec<String> = up
            .variants
            .iter()
            .zip(&u.variants)
            .map(|(vp, v)| match vp.class_name() {
                Some(c) => c.clone(),
                None => format!("typing.Literal[{}]", self.lit(&v.tag_value)),
            })
            .collect();
        members.extend(up.unknown.clone());
        if members.is_empty() {
            return "typing.NoReturn".to_owned();
        }
        members.join(" | ")
    }

    // -- decoder functions ---------------------------------------------------

    /// `decode_x` of an alias or union.
    pub(super) fn function_item(&self, id: &TypeId, def: &TypeDef) -> Result<Option<String>> {
        let Some(name) = self.plan.function(id) else {
            return Ok(None);
        };
        let ty = self.plan.name_of(id);
        let body = match &def.kind {
            TypeKind::Alias(a) => {
                vec![format!("return {}(value, path)", self.decoder(&a.target))]
            }
            TypeKind::UntaggedUnion(u) => {
                let plan = self.untagged_plan(id, u);
                let shape_ty = if plan.best_fit {
                    "list[_model_runtime.ObjectShape], "
                } else {
                    ""
                };
                let mut lines = vec![format!(
                    "variants: list[tuple[str, {shape_ty}_model_runtime.Decoder[{ty}]]] = ["
                )];
                for (v, planned) in u.variants.iter().zip(&plan.variants) {
                    let shapes = if plan.best_fit {
                        let list =
                            shapes_literal(&planned.shapes, Container::List, &|n| self.lit(n));
                        format!("{list}, ")
                    } else {
                        String::new()
                    };
                    lines.push(format!(
                        "    ({}, {shapes}{}),",
                        self.lit(&kind_words(planned.kinds)),
                        self.decoder(&v.ty)
                    ));
                }
                lines.push("]".to_owned());
                if plan.best_fit {
                    self.flags.borrow_mut().best_fit = true;
                    lines.push(
                        "return _model_runtime.decode_best_fit(value, path, variants)".to_owned(),
                    );
                } else {
                    lines.push(
                        "return _model_runtime.decode_untagged(value, path, variants)".to_owned(),
                    );
                }
                lines
            }
            TypeKind::TaggedUnion(u) => self.union_function_body(id, u, &ty),
            TypeKind::Tuple(t) => {
                let mut lines = vec![format!(
                    "items = _model_runtime.expect_items(value, path, {})",
                    t.items.len()
                )];
                lines.push("return (".to_owned());
                for (i, item) in t.items.iter().enumerate() {
                    lines.push(format!(
                        "    {}(items[{i}], f\"{{path}}[{i}]\"),",
                        self.decoder(&item.ty)
                    ));
                }
                lines.push(")".to_owned());
                lines
            }
            _ => return Ok(None),
        };
        let doc = docs::docstring(&[format!(
            "Decodes a {} from a JSON value (`json.loads` output); raises `codec.DecodeError`.",
            docs::code(&ty)
        )]);
        Ok(Some(self.cx.render(
            "dataclasses/function.py.jinja",
            &FunctionView {
                name,
                ret: ty,
                doc,
                body,
            },
        )?))
    }

    fn union_function_body(&self, id: &TypeId, u: &TaggedUnionDef, ty: &str) -> Vec<String> {
        let Some(up) = self.plan.union(id) else {
            return vec!["return _model_runtime.decode_any(value, path)".to_owned()];
        };
        let unknown = up
            .unknown
            .as_ref()
            .map_or_else(|| "None".to_owned(), |c| format!("{c}.from_json_value"));
        let mut lines = vec![format!(
            "variants: dict[str, _model_runtime.Decoder[{ty}]] = {{"
        )];
        for (vp, v) in up.variants.iter().zip(&u.variants) {
            if let Some(c) = vp.class_name() {
                lines.push(format!(
                    "    {}: {c}.from_json_value,",
                    self.lit(&v.tag_value)
                ));
            }
        }
        lines.push("}".to_owned());
        match &u.style {
            TagStyle::Internal { tag } | TagStyle::Adjacent { tag, .. } => {
                lines.push(format!(
                    "return _model_runtime.decode_tagged(value, path, {}, variants, {unknown})",
                    self.lit(tag)
                ));
            }
            TagStyle::External => {
                lines.push(format!("units: dict[str, {ty}] = {{"));
                for (vp, v) in up.variants.iter().zip(&u.variants) {
                    if vp.class.is_none() {
                        let t = self.lit(&v.tag_value);
                        lines.push(format!("    {t}: {t},"));
                    }
                }
                lines.push("}".to_owned());
                lines.push(format!(
                    "return _model_runtime.decode_external(value, path, variants, units, {unknown})"
                ));
            }
        }
        lines
    }
}

/// ruff's RUF036 wants `None` last, and a nullable member already ends in it.
fn union_none_last(members: &[String]) -> String {
    let mut nullable = false;
    let mut parts: Vec<&str> = Vec::new();
    for m in members {
        let (body, none) = match m.strip_suffix(" | None") {
            Some(body) => (body, true),
            None => (m.as_str(), m == "None"),
        };
        nullable |= none;
        if body != "None" {
            parts.push(body);
        }
    }
    if nullable {
        parts.push("None");
    }
    parts.join(" | ")
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use geirs_core::Diagnostics;
    use geirs_testkit::views::assert_view;

    #[test]
    fn struct_view_matches_its_template() {
        let set = geirs_plugin::TemplateSet::new(
            super::super::TEMPLATES,
            None,
            &mut Diagnostics::default(),
        )
        .unwrap();
        let field = |name: &str, default: &str, doc: &[&str]| FieldView {
            name: name.to_owned(),
            ty: "int | None".to_owned(),
            default: default.to_owned(),
            doc: doc.iter().map(|l| (*l).to_owned()).collect(),
        };
        let view = StructView {
            name: "Pet".to_owned(),
            deprecation: "warnings.deprecated(\"old\")".to_owned(),
            doc: vec!["\"\"\"A pet.\"\"\"".to_owned()],
            fields: vec![
                field("a", "None", &[]),
                field("b", "", &[]),
                field("c", "None", &["\"\"\"Docs.\"\"\""]),
            ],
            methods: vec![vec![
                "def f(self) -> int:".to_owned(),
                "    return 1".to_owned(),
            ]],
        };
        let out = assert_view(&set, "dataclasses/struct.py.jinja", &view, &[]);
        let expected = "\
@warnings.deprecated(\"old\")
@dataclasses.dataclass(slots=True, kw_only=True)
class Pet:
    \"\"\"A pet.\"\"\"

    a: int | None = None
    b: int | None

    c: int | None = None
    \"\"\"Docs.\"\"\"

    def f(self) -> int:
        return 1
";
        assert_eq!(out, expected);
    }

    #[test]
    fn union_none_goes_last() {
        let v = |xs: &[&str]| xs.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            union_none_last(&v(&["A | None", "dict[str, int]"])),
            "A | dict[str, int] | None"
        );
        assert_eq!(
            union_none_last(&v(&["None", "A", "B | None"])),
            "A | B | None"
        );
        assert_eq!(
            union_none_last(&v(&["A", "list[B | None]"])),
            "A | list[B | None]"
        );
    }
}
