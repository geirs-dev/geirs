//! Facts about types: how a parameter is serialized, which parameter fills
//! a path segment, bytes, deprecation, form-only models.

pub(super) use geirs_core::param_shape_and_hops as shape_and_hops;
use geirs_core::{
    FormPart, Ir, Param, ParamLocation, Primitive, TypeDef, TypeId, TypeKind, TypeRef,
    walk_type_ref,
};
pub use geirs_core::{ParamShape, param_shape};

/// `true` when `p` fills the path segment `{name}`: a path parameter with
/// that wire name. A query or header parameter may share the wire name.
pub fn is_path_param(p: &Param, wire_name: &str) -> bool {
    p.location == ParamLocation::Path && p.wire_name == wire_name
}

/// `true` when `ty` contains raw bytes anywhere.
pub fn has_bytes(ty: &TypeRef) -> bool {
    let mut found = false;
    walk_type_ref(ty, &mut |r, _| {
        found |= matches!(r, TypeRef::Primitive(Primitive::Binary));
    });
    found
}

/// `true` when `ty` names a deprecated model anywhere.
pub fn mentions_deprecated(ir: &Ir, ty: &TypeRef) -> bool {
    let mut found = false;
    walk_type_ref(ty, &mut |r, _| {
        if let TypeRef::Named { id } = r
            && ir.types.get(id).is_some_and(|d| d.deprecated)
        {
            found = true;
        }
    });
    found
}

/// `true` for a struct used only in form bodies that has a bytes field: the
/// models usually give it no JSON codec and hold files in it instead.
pub fn is_form_only_with_files(ir: &Ir, id: &TypeId) -> bool {
    ir.types.get(id).is_some_and(is_form_only_def)
}

/// [`is_form_only_with_files`] of a definition.
pub fn is_form_only_def(def: &TypeDef) -> bool {
    def.usage.form
        && !def.usage.json
        && matches!(&def.kind, TypeKind::Struct(s) if s.fields.iter().any(|f| has_bytes(&f.ty)))
}

/// The type of one value of a form part (the items of an array part).
/// A null item cannot be sent as a part, so a nullable item is its inner type.
pub fn part_item(part: &FormPart) -> &TypeRef {
    let item = match &part.ty {
        TypeRef::Array { items } => items.as_ref(),
        other => other,
    };
    match item {
        TypeRef::Nullable { inner } => inner,
        other => other,
    }
}

/// `true` when one value of the part is raw bytes (a file).
pub fn is_bytes_part(part: &FormPart) -> bool {
    matches!(part_item(part), TypeRef::Primitive(Primitive::Binary))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(wire: &str, location: &str) -> Param {
        serde_json::from_value(serde_json::json!({
            "wire_name": wire, "name": {"original": wire, "words": [wire]}, "location": location,
            "presence": "required", "style": "simple", "explode": false,
            "ty": {"kind": "primitive", "type": "string"}, "source": "#/x"
        }))
        .expect("param")
    }

    #[test]
    fn a_path_segment_takes_the_path_parameter() {
        assert!(is_path_param(&param("id", "path"), "id"));
        assert!(!is_path_param(&param("id", "query"), "id"));
        assert!(!is_path_param(&param("other", "path"), "id"));
    }
}
