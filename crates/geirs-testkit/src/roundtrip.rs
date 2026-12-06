//! Round-trip cases: the language-neutral fixture every model backend must
//! pass.
//!
//! # Format
//!
//! One JSON file per spec: an array of
//!
//! ```json
//! {"type": "<TypeId>", "cases": [
//!   {"name": "minimal", "json": {...}, "expect": "roundtrip"},
//!   {"name": "read_only", "json": {...}, "expect": "roundtrip", "encoded": {...}},
//!   {"name": "unknown", "json": "zzz", "expect": "unknown_preserved"},
//!   {"name": "unknown", "json": "zzz", "expect": "decode_error"}
//! ]}
//! ```
//!
//! A runner decodes `json` into the model of `type` (look it up by
//! `TypeId` in the IR and use its generated name), then:
//!
//! | `expect` | Pass when |
//! |---|---|
//! | `roundtrip` | decoding succeeds and re-encoding gives `encoded` (when present) or `json` |
//! | `unknown_preserved` | same as `roundtrip`; the value decodes into the open type's unknown/fallback variant (check it if the language can) |
//! | `decode_error` | decoding fails |
//!
//! Comparison is semantic ([`json_equal`]): object key order is ignored and
//! numbers compare by value (`1` = `1.0`). Strings compare exactly, so a
//! date-time sample (`2024-01-02T03:04:05+02:00`) must come back with its
//! offset: model backends keep offsets by default.
//!
//! `encoded` is present when re-encoding must differ from the input: read-
//! only fields are never sent (`docs/ir.md` §4), fixed fields are always
//! sent with their value, and unknown properties of
//! structs without `additionalProperties` are ignored on decode.
//!
//! # Cases per type
//!
//! | Type | Cases |
//! |---|---|
//! | struct | `minimal` (required fields), `maximal` (all fields), `null:<field>` per nullable field, `absent:<field>` per optional field, `other_value:<field>` per fixed field (another value decodes; re-encoding writes the fixed one), `unknown_property` (or `additional_property` when the struct keeps extras) |
//! | enum | `value:<v>` per value; `unknown` (`unknown_preserved` when open, `decode_error` when closed) |
//! | tagged union | `variant:<tag>` per variant (struct payloads maximal); `unknown_tag` (as for enums) |
//! | untagged union | `variant:<i>` per variant, except an array variant after another one |
//! | alias | `value` |
//! | tuple | `value`, `null:<i>` per nullable position, `short` (one item fewer) and `long` (one more) as `decode_error` |
//! | any type | `example:<i>` per spec example (schema `example`/`examples`, and JSON body/response examples of a `$ref` schema) |
//!
//! Skipped: form-only types (`usage.form && !usage.json`: no JSON codec),
//! and values that need raw bytes (`format: binary` has no JSON encoding;
//! optional bytes fields are left out, a type with a required one has no
//! cases).
//!
//! # Authored cases
//!
//! A fixture may add cases in `cases.json` next to its spec, in the same
//! format. They pick values the generator cannot: a value that fits two
//! untagged variants, a missing or unknown key, a tie ([`authored_cases`]).
//! [`cases_with_authored`] appends them to the generated cases of the same
//! type, so every runner checks them with no change. Rules, checked on
//! load:
//!
//! - every `type` is a type of the fixture's IR;
//! - names are unique per type and do not start with a generated name
//!   ([`GENERATED_NAMES`]); use `fit:` and say why the case exists;
//! - an `encoded` value differs from `json`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use geirs_core::{
    BodyKind, Ir, Presence, Primitive, ResponseKind, StringFormat, TagStyle, TypeId, TypeKind,
    TypeRef, VariantPayload,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// All cases of one type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypeCases {
    /// The IR `TypeId`.
    #[serde(rename = "type")]
    pub type_id: String,
    pub cases: Vec<Case>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Case {
    pub name: String,
    pub json: Value,
    pub expect: Expect,
    /// The expected re-encoding when it differs from `json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoded: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expect {
    Roundtrip,
    DecodeError,
    UnknownPreserved,
}

/// The unknown enum string used by `unknown` cases.
pub const UNKNOWN_STRING: &str = "geirs_unknown_value";
/// The unknown integer used by `unknown` cases of integer enums.
pub const UNKNOWN_INTEGER: i64 = 987_654_321;
/// The unknown union tag used by `unknown_tag` cases.
pub const UNKNOWN_TAG: &str = "geirs_unknown_tag";

/// Semantic JSON equality: object key order ignored, numbers by value.
pub fn json_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            x == y || matches!((x.as_f64(), y.as_f64()), (Some(p), Some(q)) if p == q)
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_equal(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_equal(v, w)))
        }
        _ => a == b,
    }
}

/// The names, or name prefixes, the generator uses. An authored case name
/// must not start with one.
pub const GENERATED_NAMES: &[&str] = &[
    "minimal",
    "maximal",
    "null:",
    "absent:",
    "other_value:",
    "unknown_property",
    "additional_property",
    "value",
    "unknown",
    "variant:",
    "short",
    "long",
    "example:",
];

/// The generated cases of `ir`, then the authored ones of `cases`, a
/// fixture's `cases.json` ([`crate::Fixture::cases`]).
///
/// # Panics
///
/// When `cases` breaks a rule of [`authored_cases`].
pub fn cases_with_authored(ir: &Ir, cases: Option<&Path>) -> Vec<TypeCases> {
    let generated = cases_for_ir(ir);
    match cases {
        Some(path) => merge(
            generated,
            authored_cases(path, ir).unwrap_or_else(|e| panic!("{e}")),
        ),
        None => generated,
    }
}

/// Reads and checks a `cases.json` against the IR it adds cases to.
pub fn authored_cases(path: &Path, ir: &Ir) -> Result<Vec<TypeCases>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let cases: Vec<TypeCases> =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    check_authored(&cases, ir)?;
    Ok(cases)
}

fn check_authored(cases: &[TypeCases], ir: &Ir) -> Result<(), String> {
    let mut names: BTreeSet<(&str, &str)> = BTreeSet::new();
    for tc in cases {
        if !ir.types.contains_key(tc.type_id.as_str()) {
            return Err(format!("type `{}` is not in the IR", tc.type_id));
        }
        for c in &tc.cases {
            let at = format!("`{}` case `{}`", tc.type_id, c.name);
            if let Some(g) = GENERATED_NAMES.iter().find(|g| c.name.starts_with(**g)) {
                return Err(format!("{at}: the name starts with the generated `{g}`"));
            }
            if !names.insert((&tc.type_id, &c.name)) {
                return Err(format!("{at}: the name is used twice"));
            }
            if c.encoded.as_ref().is_some_and(|e| json_equal(e, &c.json)) {
                return Err(format!("{at}: `encoded` equals `json`; leave it out"));
            }
        }
    }
    Ok(())
}

/// Appends each authored case to the generated cases of its type, in file
/// order. A type with no generated case comes after the generated types.
pub fn merge(mut generated: Vec<TypeCases>, authored: Vec<TypeCases>) -> Vec<TypeCases> {
    for tc in authored {
        match generated.iter_mut().find(|g| g.type_id == tc.type_id) {
            Some(g) => g.cases.extend(tc.cases),
            None => generated.push(tc),
        }
    }
    generated
}

/// The untagged unions of `ir` that no authored case decodes.
pub fn untagged_without_cases<'a>(ir: &'a Ir, authored: &[TypeCases]) -> Vec<&'a str> {
    ir.types
        .iter()
        .filter(|(_, d)| matches!(d.kind, TypeKind::UntaggedUnion(_)))
        .map(|(id, _)| id.as_str())
        .filter(|id| {
            !authored
                .iter()
                .any(|tc| tc.type_id == *id && !tc.cases.is_empty())
        })
        .collect()
}

/// Every type's cases, in IR order. Types without cases are left out.
pub fn cases_for_ir(ir: &Ir) -> Vec<TypeCases> {
    let g = Gen { ir };
    let examples = body_examples(ir);
    let mut out = Vec::new();
    for (id, def) in &ir.types {
        if def.usage.form && !def.usage.json {
            continue;
        }
        let mut cases = g.type_cases(id);
        let mut ex: Vec<&Value> = def.doc.examples.iter().collect();
        if let Some(more) = examples.get(id) {
            ex.extend(more.iter());
        }
        let mut seen: Vec<&Value> = Vec::new();
        for e in ex {
            if seen.contains(&e) {
                continue;
            }
            seen.push(e);
            cases.push(g.case(
                format!("example:{}", seen.len()),
                id,
                e.clone(),
                Expect::Roundtrip,
            ));
        }
        if !cases.is_empty() {
            out.push(TypeCases {
                type_id: id.to_string(),
                cases,
            });
        }
    }
    out
}

fn body_examples(ir: &Ir) -> BTreeMap<TypeId, Vec<Value>> {
    let mut m: BTreeMap<TypeId, Vec<Value>> = BTreeMap::new();
    for op in &ir.operations {
        if let Some(b) = &op.body {
            for c in &b.contents {
                if let BodyKind::Json {
                    ty: TypeRef::Named { id },
                    ..
                } = &c.kind
                {
                    m.entry(id.clone())
                        .or_default()
                        .extend(c.examples.iter().cloned());
                }
            }
        }
        for r in &op.responses {
            for c in &r.contents {
                if let ResponseKind::Json {
                    ty: TypeRef::Named { id },
                    ..
                } = &c.kind
                {
                    m.entry(id.clone())
                        .or_default()
                        .extend(c.examples.iter().cloned());
                }
            }
        }
    }
    m
}

const MAX_DEPTH: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Minimal,
    Maximal,
}

struct Gen<'a> {
    ir: &'a Ir,
}

impl Gen<'_> {
    fn case(&self, name: String, id: &TypeId, json: Value, expect: Expect) -> Case {
        let stripped = self.strip(&TypeRef::Named { id: id.clone() }, &json);
        let encoded = (!json_equal(&stripped, &json)).then_some(stripped);
        Case {
            name,
            json,
            expect,
            encoded,
        }
    }

    fn type_cases(&self, id: &TypeId) -> Vec<Case> {
        let Some(def) = self.ir.types.get(id) else {
            return Vec::new();
        };
        let mut cases = Vec::new();
        match &def.kind {
            TypeKind::Struct(s) => {
                let (Some(min), Some(max)) = (
                    self.type_value(id, 0, Mode::Minimal),
                    self.type_value(id, 0, Mode::Maximal),
                ) else {
                    return cases;
                };
                cases.push(self.case("minimal".into(), id, min, Expect::Roundtrip));
                cases.push(self.case("maximal".into(), id, max.clone(), Expect::Roundtrip));
                let Value::Object(maxo) = &max else {
                    return cases;
                };
                for f in &s.fields {
                    if f.nullable && maxo.contains_key(&f.wire_name) {
                        let mut o = maxo.clone();
                        o.insert(f.wire_name.clone(), Value::Null);
                        cases.push(self.case(
                            format!("null:{}", f.wire_name),
                            id,
                            Value::Object(o),
                            Expect::Roundtrip,
                        ));
                    }
                }
                for f in &s.fields {
                    if f.presence == Presence::Optional && maxo.contains_key(&f.wire_name) {
                        let mut o = maxo.clone();
                        o.shift_remove(&f.wire_name);
                        cases.push(self.case(
                            format!("absent:{}", f.wire_name),
                            id,
                            Value::Object(o),
                            Expect::Roundtrip,
                        ));
                    }
                }
                for f in &s.fields {
                    if f.fixed.is_some() {
                        let mut o = maxo.clone();
                        o.insert(f.wire_name.clone(), json!("geirs_other_value"));
                        cases.push(self.case(
                            format!("other_value:{}", f.wire_name),
                            id,
                            Value::Object(o),
                            Expect::Roundtrip,
                        ));
                    }
                }
                if s.additional.is_none() {
                    let mut o = maxo.clone();
                    let key = unused_key(&o, "geirs_unknown_property");
                    o.insert(key, json!(1));
                    cases.push(self.case(
                        "unknown_property".into(),
                        id,
                        Value::Object(o),
                        Expect::Roundtrip,
                    ));
                }
            }
            TypeKind::Enum(e) => {
                for v in &e.variants {
                    let j = match &v.value {
                        geirs_core::EnumValue::String(s) => json!(s),
                        geirs_core::EnumValue::Integer(i) => json!(i),
                    };
                    let name = match &v.value {
                        geirs_core::EnumValue::String(s) => s.clone(),
                        geirs_core::EnumValue::Integer(i) => i.to_string(),
                    };
                    cases.push(self.case(format!("value:{name}"), id, j, Expect::Roundtrip));
                }
                let unknown = match e.repr {
                    geirs_core::EnumRepr::String => json!(UNKNOWN_STRING),
                    geirs_core::EnumRepr::Integer { .. } => json!(UNKNOWN_INTEGER),
                };
                cases.push(self.case("unknown".into(), id, unknown, open_expect(e.open)));
            }
            TypeKind::TaggedUnion(u) => {
                for v in &u.variants {
                    if let Some(j) = self.variant_value(&u.style, v, 0, Mode::Maximal) {
                        cases.push(self.case(
                            format!("variant:{}", v.tag_value),
                            id,
                            j,
                            Expect::Roundtrip,
                        ));
                    }
                }
                let unknown = match &u.style {
                    TagStyle::Internal { tag } => json!({ tag: UNKNOWN_TAG, "geirs_field": 1 }),
                    TagStyle::External => json!({ UNKNOWN_TAG: { "geirs_field": 1 } }),
                    TagStyle::Adjacent { tag, content } => {
                        json!({ tag: UNKNOWN_TAG, content: { "geirs_field": 1 } })
                    }
                };
                cases.push(self.case("unknown_tag".into(), id, unknown, open_expect(u.open)));
            }
            TypeKind::UntaggedUnion(u) => {
                let mut array_seen = false;
                for (i, v) in u.variants.iter().enumerate() {
                    // Best fit does not look inside arrays (docs/ir.md §7), so a
                    // later array variant decodes as the first one.
                    let shadowed = matches!(v.ty, TypeRef::Array { .. }) && array_seen;
                    array_seen |= matches!(v.ty, TypeRef::Array { .. });
                    if shadowed {
                        continue;
                    }
                    if let Some(j) = self.value(&v.ty, 0, Mode::Maximal) {
                        cases.push(self.case(format!("variant:{i}"), id, j, Expect::Roundtrip));
                    }
                }
            }
            TypeKind::Alias(a) => {
                if let Some(j) = self.value(&a.target, 0, Mode::Maximal) {
                    cases.push(self.case("value".into(), id, j, Expect::Roundtrip));
                }
            }
            TypeKind::Tuple(t) => {
                let Some(Value::Array(items)) = self.type_value(id, 0, Mode::Maximal) else {
                    return cases;
                };
                cases.push(self.case(
                    "value".into(),
                    id,
                    Value::Array(items.clone()),
                    Expect::Roundtrip,
                ));
                for (i, item) in t.items.iter().enumerate() {
                    if matches!(item.ty, TypeRef::Nullable { .. }) {
                        let mut a = items.clone();
                        a[i] = Value::Null;
                        cases.push(self.case(
                            format!("null:{i}"),
                            id,
                            Value::Array(a),
                            Expect::Roundtrip,
                        ));
                    }
                }
                let mut short = items.clone();
                short.pop();
                cases.push(self.case("short".into(), id, Value::Array(short), Expect::DecodeError));
                let mut long = items;
                long.push(json!(1));
                cases.push(self.case("long".into(), id, Value::Array(long), Expect::DecodeError));
            }
        }
        cases
    }

    fn variant_value(
        &self,
        style: &TagStyle,
        v: &geirs_core::UnionVariant,
        depth: usize,
        mode: Mode,
    ) -> Option<Value> {
        let payload = match &v.payload {
            VariantPayload::Unit => None,
            VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                Some(self.type_value(id, depth + 1, mode)?)
            }
            VariantPayload::Value { ty } => Some(self.value(ty, depth + 1, mode)?),
        };
        Some(match (style, payload) {
            (TagStyle::Internal { tag }, p) => {
                let mut o = Map::new();
                o.insert(tag.clone(), json!(v.tag_value));
                if let Some(Value::Object(fields)) = p {
                    for (k, x) in fields {
                        o.insert(k, x);
                    }
                }
                Value::Object(o)
            }
            (TagStyle::External, None) => json!(v.tag_value),
            (TagStyle::External, Some(p)) => json!({ v.tag_value.clone(): p }),
            (TagStyle::Adjacent { tag, .. }, None) => json!({ tag: v.tag_value }),
            (TagStyle::Adjacent { tag, content }, Some(p)) => {
                json!({ tag: v.tag_value, content: p })
            }
        })
    }

    fn type_value(&self, id: &TypeId, depth: usize, mode: Mode) -> Option<Value> {
        let def = self.ir.types.get(id)?;
        let mode = if depth > MAX_DEPTH {
            Mode::Minimal
        } else {
            mode
        };
        match &def.kind {
            TypeKind::Struct(s) => {
                let mut o = Map::new();
                for f in &s.fields {
                    let required = f.presence == Presence::Required;
                    if !required && mode == Mode::Minimal {
                        continue;
                    }
                    if required && f.nullable && depth > MAX_DEPTH {
                        o.insert(f.wire_name.clone(), Value::Null);
                        continue;
                    }
                    if let Some(v) = &f.fixed {
                        o.insert(f.wire_name.clone(), v.clone());
                        continue;
                    }
                    match self.value(&f.ty, depth + 1, Mode::Minimal) {
                        Some(v) => {
                            o.insert(f.wire_name.clone(), v);
                        }
                        None if required => return None,
                        None => {}
                    }
                }
                if mode == Mode::Maximal
                    && let Some(a) = &s.additional
                    && let Some(v) = self.value(a, depth + 1, Mode::Minimal)
                {
                    let key = unused_key(&o, "geirs_extra");
                    o.insert(key, v);
                }
                Some(Value::Object(o))
            }
            TypeKind::Enum(e) => e.variants.first().map(|v| match &v.value {
                geirs_core::EnumValue::String(s) => json!(s),
                geirs_core::EnumValue::Integer(i) => json!(i),
            }),
            TypeKind::TaggedUnion(u) => u
                .variants
                .iter()
                .find_map(|v| self.variant_value(&u.style, v, depth, Mode::Minimal)),
            TypeKind::UntaggedUnion(u) => u
                .variants
                .iter()
                .find_map(|v| self.value(&v.ty, depth + 1, Mode::Minimal)),
            TypeKind::Alias(a) => self.value(&a.target, depth, mode),
            TypeKind::Tuple(t) => {
                let mut items = Vec::with_capacity(t.items.len());
                for item in &t.items {
                    items.push(self.value(&item.ty, depth + 1, Mode::Minimal)?);
                }
                Some(Value::Array(items))
            }
        }
    }

    fn value(&self, ty: &TypeRef, depth: usize, mode: Mode) -> Option<Value> {
        match ty {
            TypeRef::Primitive(p) => primitive(p),
            TypeRef::Array { items } => {
                if depth > MAX_DEPTH {
                    return Some(json!([]));
                }
                Some(Value::Array(vec![self.value(items, depth + 1, mode)?]))
            }
            TypeRef::Map { values } => {
                if depth > MAX_DEPTH {
                    return Some(json!({}));
                }
                Some(json!({ "key": self.value(values, depth + 1, mode)? }))
            }
            TypeRef::Nullable { inner } => {
                if depth > MAX_DEPTH {
                    return Some(Value::Null);
                }
                self.value(inner, depth, mode)
            }
            TypeRef::Named { id } => self.type_value(id, depth, mode),
        }
    }

    /// The expected encoding of `json` as `ty`: read-only fields removed,
    /// unknown properties of closed structs dropped.
    fn strip(&self, ty: &TypeRef, json: &Value) -> Value {
        match (ty, json) {
            (TypeRef::Array { items }, Value::Array(a)) => {
                Value::Array(a.iter().map(|x| self.strip(items, x)).collect())
            }
            (TypeRef::Map { values }, Value::Object(o)) => Value::Object(
                o.iter()
                    .map(|(k, v)| (k.clone(), self.strip(values, v)))
                    .collect(),
            ),
            (TypeRef::Nullable { inner }, v) => self.strip(inner, v),
            (TypeRef::Named { id }, v) => self.strip_named(id, v, &[]),
            (_, v) => v.clone(),
        }
    }

    fn strip_named(&self, id: &TypeId, json: &Value, keep: &[String]) -> Value {
        let Some(def) = self.ir.types.get(id) else {
            return json.clone();
        };
        match (&def.kind, json) {
            (TypeKind::Struct(s), Value::Object(o)) => {
                let mut out = Map::new();
                for (k, v) in o {
                    if keep.contains(k) {
                        out.insert(k.clone(), v.clone());
                    } else if let Some(f) = s.fields.iter().find(|f| &f.wire_name == k) {
                        if !f.read_only {
                            out.insert(k.clone(), self.strip(&f.ty, v));
                        }
                    } else if let Some(a) = &s.additional {
                        out.insert(k.clone(), self.strip(a, v));
                    }
                }
                for f in &s.fields {
                    if let Some(v) = &f.fixed {
                        out.insert(f.wire_name.clone(), v.clone());
                    }
                }
                Value::Object(out)
            }
            (TypeKind::Alias(a), v) => self.strip(&a.target, v),
            (TypeKind::Tuple(t), Value::Array(a)) if a.len() == t.items.len() => Value::Array(
                t.items
                    .iter()
                    .zip(a)
                    .map(|(item, x)| self.strip(&item.ty, x))
                    .collect(),
            ),
            (TypeKind::TaggedUnion(u), v) => {
                let found = match (&u.style, v) {
                    (TagStyle::Internal { tag }, Value::Object(o)) => o
                        .get(tag)
                        .and_then(Value::as_str)
                        .map(|t| (t.to_owned(), Some(tag.clone()))),
                    (TagStyle::External, Value::Object(o)) if o.len() == 1 => {
                        o.keys().next().map(|k| (k.clone(), None))
                    }
                    (TagStyle::Adjacent { tag, .. }, Value::Object(o)) => o
                        .get(tag)
                        .and_then(Value::as_str)
                        .map(|t| (t.to_owned(), None)),
                    _ => None,
                };
                let Some((tag_value, tag_key)) = found else {
                    return v.clone();
                };
                let Some(variant) = u.variants.iter().find(|x| x.tag_value == tag_value) else {
                    return v.clone(); // unknown: kept verbatim
                };
                match (&u.style, &variant.payload) {
                    (TagStyle::Internal { .. }, VariantPayload::Struct { id })
                    | (TagStyle::Internal { .. }, VariantPayload::Union { id }) => {
                        let mut keep = keep.to_vec();
                        keep.extend(tag_key);
                        self.strip_named(id, v, &keep)
                    }
                    (TagStyle::External, p) => {
                        let Value::Object(o) = v else {
                            return v.clone();
                        };
                        let inner = o.get(&tag_value).cloned().unwrap_or(Value::Null);
                        json!({ tag_value.clone(): self.strip_payload(p, &inner) })
                    }
                    (TagStyle::Adjacent { content, .. }, p) => {
                        let mut o = v.as_object().cloned().unwrap_or_default();
                        if let Some(inner) = o.get(content).cloned() {
                            o.insert(content.clone(), self.strip_payload(p, &inner));
                        }
                        Value::Object(o)
                    }
                    _ => v.clone(),
                }
            }
            (_, v) => v.clone(),
        }
    }

    fn strip_payload(&self, p: &VariantPayload, v: &Value) -> Value {
        match p {
            VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                self.strip_named(id, v, &[])
            }
            VariantPayload::Value { ty } => self.strip(ty, v),
            VariantPayload::Unit => v.clone(),
        }
    }
}

fn open_expect(open: bool) -> Expect {
    if open {
        Expect::UnknownPreserved
    } else {
        Expect::DecodeError
    }
}

fn unused_key(o: &Map<String, Value>, base: &str) -> String {
    let mut k = base.to_owned();
    while o.contains_key(&k) {
        k.push('_');
    }
    k
}

/// A canonical sample of a primitive; `None` for raw bytes.
pub fn primitive(p: &Primitive) -> Option<Value> {
    Some(match p {
        Primitive::String { format } => json!(match format {
            // An offset other than Z: model backends must keep it on re-encode.
            Some(StringFormat::DateTime) => "2024-01-02T03:04:05+02:00",
            Some(StringFormat::Date) => "2024-01-02",
            Some(StringFormat::Time) => "03:04:05",
            Some(StringFormat::Duration) => "PT1H",
            Some(StringFormat::Uuid) => "123e4567-e89b-12d3-a456-426614174000",
            Some(StringFormat::Uri) => "https://example.com/x",
            Some(StringFormat::Email) => "user@example.com",
            Some(StringFormat::Hostname) => "example.com",
            Some(StringFormat::Ipv4) => "192.0.2.1",
            Some(StringFormat::Ipv6) => "2001:db8::1",
            Some(StringFormat::Base64) => "aGVsbG8=",
            Some(StringFormat::Password) => "secret",
            Some(StringFormat::Decimal) => "1.50",
            Some(StringFormat::Other(_)) | None => "text",
        }),
        Primitive::Integer { .. } => json!(7),
        Primitive::Float { .. } => json!(1.5),
        Primitive::Bool => json!(true),
        Primitive::Binary => return None,
        Primitive::JsonValue => json!({"any": [1, "two", null]}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_equality() {
        assert!(json_equal(
            &json!({"a": 1, "b": [1.0]}),
            &json!({"b": [1], "a": 1.0})
        ));
        assert!(!json_equal(&json!({"a": 1}), &json!({"a": 1, "b": 2})));
        assert!(!json_equal(&json!([1, 2]), &json!([2, 1])));
    }
    fn overlap() -> (crate::Fixture, Ir) {
        let f = crate::fixtures()
            .into_iter()
            .find(|f| f.name == "untagged-union-overlap")
            .unwrap();
        let ir = crate::generate::normalize_fixture(&f).unwrap();
        (f, ir)
    }

    fn authored(json: Value) -> Vec<TypeCases> {
        serde_json::from_value(json).unwrap()
    }

    fn rejected(json: Value) -> String {
        let (_, ir) = overlap();
        check_authored(&authored(json), &ir).unwrap_err()
    }

    #[test]
    fn an_authored_case_must_name_a_type_of_the_ir() {
        let e = rejected(json!([{"type": "Nope", "cases": []}]));
        assert!(e.contains("`Nope`"), "{e}");
    }

    #[test]
    fn an_authored_name_is_unique_per_type() {
        let case = json!({"name": "fit:a", "json": {"total": 1}, "expect": "roundtrip"});
        let e = rejected(json!([{"type": "Result", "cases": [case, case]}]));
        assert!(e.contains("used twice"), "{e}");
        // The same name on another type is fine.
        let (_, ir) = overlap();
        let ok = authored(json!([
            {"type": "Result", "cases": [case]},
            {"type": "Reversed", "cases": [case]}
        ]));
        assert!(check_authored(&ok, &ir).is_ok());
    }

    #[test]
    fn an_authored_name_does_not_look_generated() {
        for name in ["variant:0", "example:1", "minimal"] {
            let e = rejected(json!([{"type": "Result", "cases": [
                {"name": name, "json": {"total": 1}, "expect": "roundtrip"}
            ]}]));
            assert!(e.contains("generated"), "{name}: {e}");
        }
    }

    #[test]
    fn an_encoded_value_differs_from_the_input() {
        let e = rejected(json!([{"type": "Result", "cases": [
            {"name": "fit:same", "json": {"total": 1}, "expect": "roundtrip", "encoded": {"total": 1.0}}
        ]}]));
        assert!(e.contains("`encoded` equals `json`"), "{e}");
    }

    #[test]
    fn a_fixture_without_cases_gets_the_generated_ones() {
        let f = crate::fixtures()
            .into_iter()
            .find(|f| f.name == "untagged-union")
            .unwrap();
        assert!(f.cases.is_none());
        let ir = crate::generate::normalize_fixture(&f).unwrap();
        assert_eq!(cases_with_authored(&ir, None), cases_for_ir(&ir));
    }

    #[test]
    fn authored_cases_follow_the_generated_ones_in_file_order() {
        let (f, ir) = overlap();
        let path = f.cases.as_deref().unwrap();
        let merged = cases_with_authored(&ir, Some(path));
        let mine = authored_cases(path, &ir).unwrap();
        for tc in &mine {
            let all = &merged
                .iter()
                .find(|m| m.type_id == tc.type_id)
                .unwrap()
                .cases;
            let generated = cases_for_ir(&ir)
                .into_iter()
                .find(|g| g.type_id == tc.type_id)
                .map_or(0, |g| g.cases.len());
            assert_eq!(
                all[..generated]
                    .iter()
                    .filter(|c| c.name.starts_with("fit:"))
                    .count(),
                0
            );
            assert_eq!(&all[generated..], tc.cases.as_slice());
        }
        // What a session writes reads back with the case types.
        let text = serde_json::to_string(&merged).unwrap();
        let back: Vec<TypeCases> = serde_json::from_str(&text).unwrap();
        assert_eq!(back, merged);
    }

    /// Fixtures whose authored cases must cover every untagged union.
    const COVERED: &[&str] = &[
        "untagged-union-best-fit",
        "untagged-union-keys",
        "untagged-union-nested",
        "untagged-union-overlap",
    ];

    #[test]
    fn every_cases_file_loads_and_covers_its_untagged_unions() {
        for f in crate::fixtures() {
            let Some(path) = &f.cases else {
                assert!(
                    !COVERED.contains(&f.name.as_str()),
                    "{} has no cases.json",
                    f.name
                );
                continue;
            };
            let ir = crate::generate::normalize_fixture(&f).unwrap();
            let cases = authored_cases(path, &ir).unwrap_or_else(|e| panic!("{}: {e}", f.name));
            if COVERED.contains(&f.name.as_str()) {
                let missing = untagged_without_cases(&ir, &cases);
                assert!(
                    missing.is_empty(),
                    "{}: no authored case for {missing:?}",
                    f.name
                );
            }
        }
    }
}
