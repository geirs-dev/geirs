//! The keys of **TypeScript values**, which decide the member a best-fit
//! union schema keeps.
//!
//! The wire keys (`geirs_core::WireKeys`) describe JSON objects. A schema
//! checks the decoded value, which has other keys: property names,
//! `additionalProperties` for the extra ones, `tag` and `value` for an
//! external union, and `$unknown` for the unknown case of an open union.

use geirs_core::{Ir, Presence, ShapeKeys, StructDef, TagStyle, TaggedUnionDef, UnionVariant};
use geirs_plugin::EmitCtx;

use super::tag_keys;
use crate::plain;

/// The keys of the decoded TypeScript values.
pub(super) struct ValueKeys<'a, 'c> {
    pub(super) cx: &'a EmitCtx<'c>,
}

impl ShapeKeys for ValueKeys<'_, '_> {
    fn object(&self, _: &Ir, s: &StructDef) -> (Vec<String>, Option<Vec<String>>) {
        let name = |f: &geirs_core::Field| self.cx.naming().field_name(&f.name);
        let required = s
            .fields
            .iter()
            .filter(|f| plain::presence(f) == Presence::Required)
            .map(name)
            .collect();
        let mut known: Vec<_> = s.fields.iter().map(name).collect();
        if s.additional.is_some() {
            known.push(plain::rest_name(s));
        }
        (required, Some(known))
    }

    fn internal_tag(&self, tag: &str) -> String {
        self.cx
            .naming()
            .field_name(&geirs_core::Name::for_value(tag))
    }

    fn variant(&self, u: &TaggedUnionDef, v: &UnionVariant) -> (Vec<String>, Vec<String>) {
        let (tag, content) = tag_keys(self.cx, u);
        let keys = match (&u.style, &v.payload) {
            (TagStyle::Internal { .. }, _) | (_, geirs_core::VariantPayload::Unit) => vec![tag],
            _ => [Some(tag), content].into_iter().flatten().collect(),
        };
        (keys.clone(), keys)
    }

    fn open(&self, u: &TaggedUnionDef) -> (Vec<String>, Option<Vec<String>>) {
        let (tag, _) = tag_keys(self.cx, u);
        let raw = "$unknown".to_owned();
        (vec![raw.clone()], Some(vec![tag, raw]))
    }
}
