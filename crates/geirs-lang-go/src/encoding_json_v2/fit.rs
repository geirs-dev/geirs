//! The key checks of untagged unions: `fitFunc` expressions (`model_runtime.go`)
//! that check raw JSON before a variant decodes (ADR `normalize-union-classification`).

use std::collections::BTreeSet;

use geirs_core::{
    Field, StructDef, TagStyle, TaggedUnionDef, TypeId, TypeKind, TypeRef, VariantPayload,
    needed_keys,
};
use geirs_plugin::json_kinds::JsonKinds;

use super::Gen;
use crate::naming::quote;

impl Gen<'_> {
    /// The `fitFunc` of `ty`; `None` when it has nothing to check. The named
    /// types it calls are added to `used`: each needs a `fit` method.
    ///
    /// An overridden type can decode any value. An untagged union checks its
    /// own keys when it decodes: checking them here too would repeat the
    /// work at every level.
    pub(super) fn fit(&self, ty: &TypeRef, used: &mut BTreeSet<TypeId>) -> Option<String> {
        if self.cx.is_overridden(ty) {
            return None;
        }
        match ty {
            TypeRef::Primitive(_) => None,
            TypeRef::Nullable { inner } => self.fit(inner, used),
            TypeRef::Array { items } => Some(format!("arrayFit({})", self.fit(items, used)?)),
            TypeRef::Map { values } => Some(format!("objectFit(nil, {})", self.fit(values, used)?)),
            TypeRef::Named { id } => {
                let def = self.cx.ir.types.get(id)?;
                match &def.kind {
                    TypeKind::Enum(_) | TypeKind::UntaggedUnion(_) => None,
                    // A Go alias (`=`) cannot have methods of its own.
                    TypeKind::Alias(a) if Self::is_go_alias(def, &a.target) => {
                        self.fit(&a.target, used)
                    }
                    TypeKind::Struct(_)
                    | TypeKind::TaggedUnion(_)
                    | TypeKind::Tuple(_)
                    | TypeKind::Alias(_) => {
                        used.insert(id.clone());
                        Some(format!("(*{})(nil).fit", self.type_name(def)))
                    }
                }
            }
        }
    }

    /// The `fitFunc` that the `fit` method of the type `id` calls.
    pub(super) fn fit_body(&self, id: &TypeId, used: &mut BTreeSet<TypeId>) -> Option<String> {
        match &self.cx.ir.types.get(id)?.kind {
            TypeKind::Struct(s) => Some(self.struct_fit(s, used)),
            TypeKind::TaggedUnion(u) => Some(self.tagged_fit(u, used)),
            TypeKind::Tuple(t) => {
                let items: Vec<_> = t
                    .items
                    .iter()
                    .map(|i| self.fit(&i.ty, used).unwrap_or_else(nil))
                    .collect();
                Some(format!("arrayFit(nil, {})", items.join(", ")))
            }
            TypeKind::Alias(a) => {
                Some(self.fit(&a.target, used).unwrap_or_else(|| "anyFit".into()))
            }
            _ => None,
        }
    }

    fn struct_fit(&self, s: &StructDef, used: &mut BTreeSet<TypeId>) -> String {
        let rules: String = s
            .fields
            .iter()
            .map(|f| {
                let mut rule = self.key_rule(s, f);
                if !self.cx.has_pointer_override(&f.source)
                    && let Some(fit) = self.fit(&f.ty, used)
                {
                    rule.push_str(&format!(", fit: {fit}"));
                }
                format!("\t\t{{{rule}}},\n")
            })
            .collect();
        let rules = if rules.is_empty() {
            nil()
        } else {
            format!("[]keyRule{{\n{rules}\t}}")
        };
        let others = match &s.additional {
            None => nil(),
            Some(ty) => self.fit(ty, used).unwrap_or_else(|| "anyFit".to_owned()),
        };
        format!("objectFit({rules}, {others})")
    }

    /// Whether an object must have the key of `f` to decode as `s`. A response
    /// can leave a write-only key out (`docs/ir.md` §4).
    pub(super) fn is_needed(&self, s: &StructDef, f: &Field) -> bool {
        !f.write_only && needed_keys(self.cx.ir, s).any(|key| key == f.wire_name)
    }

    /// The members of `keyRule` and `fieldRule` (`model_runtime.go`) that they share.
    pub(super) fn key_rule(&self, s: &StructDef, f: &Field) -> String {
        let mut rule = format!("name: {}", quote(&f.wire_name));
        if self.is_needed(s, f) {
            rule.push_str(", needed: true");
            if !self.accepts_null(f) {
                rule.push_str(", notNull: true");
            }
        }
        rule
    }

    fn accepts_null(&self, f: &Field) -> bool {
        self.cx.has_pointer_override(&f.source)
            || self
                .cx
                .json_kinds(&f.ty, JsonKinds::STRING)
                .contains(JsonKinds::NULL)
    }

    fn tagged_fit(&self, u: &TaggedUnionDef, used: &mut BTreeSet<TypeId>) -> String {
        self.flags.borrow_mut().tagged_fit = true;
        let internal = matches!(u.style, TagStyle::Internal { .. });
        let payloads: Vec<_> = u
            .variants
            .iter()
            .filter_map(|v| {
                let fit = match &v.payload {
                    VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                        self.fit(&TypeRef::Named { id: id.clone() }, used)
                    }
                    VariantPayload::Value { ty } => self.fit(ty, used),
                    VariantPayload::Unit => internal.then(|| "objectFit(nil, nil)".to_owned()),
                }?;
                Some(format!("{}: {fit}", quote(&v.tag_value)))
            })
            .collect();
        let payloads = if payloads.is_empty() {
            nil()
        } else {
            format!("map[string]fitFunc{{{}}}", payloads.join(", "))
        };
        match &u.style {
            TagStyle::Internal { tag } => format!("internalFit({}, {payloads})", quote(tag)),
            TagStyle::External => format!("externalFit({payloads})"),
            TagStyle::Adjacent { tag, content } => {
                format!(
                    "adjacentFit({}, {}, {payloads})",
                    quote(tag),
                    quote(content)
                )
            }
        }
    }
}

fn nil() -> String {
    "nil".to_owned()
}
