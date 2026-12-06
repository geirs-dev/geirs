//! Which generated methods mention a deprecated model, so the language can
//! flag them (and suppress its own warning for the code that uses it).

use geirs_core::{FormPart, Ir, Param, TypeKind, TypeRef};

use super::body::PlannedBodyKind;
use super::responses::{Payload, ResponseItem};
use super::stream::StreamPayload;
use super::types::{mentions_deprecated, part_item};

/// `true` when the item of a stream names a deprecated model.
pub fn stream_uses_deprecated(ir: &Ir, stream: &StreamPayload) -> bool {
    stream
        .item_type()
        .is_some_and(|t| mentions_deprecated(ir, &t))
}

/// `true` when a parameter, a JSON response or the item of the one success
/// stream names a deprecated model: what every method of the operation
/// shares.
pub fn signature_uses_deprecated(
    ir: &Ir,
    params: &[Param],
    success: &[ResponseItem],
    errors: &[ResponseItem],
) -> bool {
    params.iter().any(|p| mentions_deprecated(ir, &p.ty))
        || success
            .iter()
            .chain(errors)
            .any(|i| matches!(&i.payload, Payload::Json { ty, .. } if mentions_deprecated(ir, ty)))
        || matches!(
            success,
            [ResponseItem { payload: Payload::Stream(s), .. }] if stream_uses_deprecated(ir, s)
        )
}

/// `true` when a body names a deprecated model: its JSON type, its form
/// model or a deprecated property of it, or the type of a part. `part` gives
/// the form part of the language's part plan.
pub fn body_uses_deprecated<'a, P>(
    ir: &Ir,
    body: &PlannedBodyKind<'a, P>,
    part: impl Fn(&P) -> &FormPart,
) -> bool {
    match body {
        PlannedBodyKind::Json { ty, .. } => mentions_deprecated(ir, ty),
        PlannedBodyKind::Form { id, parts, .. } => {
            let fields = match ir.types.get(*id).map(|d| &d.kind) {
                Some(TypeKind::Struct(s)) => s.fields.as_slice(),
                _ => &[],
            };
            mentions_deprecated(ir, &TypeRef::Named { id: (*id).clone() })
                || parts.iter().map(&part).any(|p| {
                    mentions_deprecated(ir, part_item(p))
                        || fields
                            .iter()
                            .any(|f| f.wire_name == p.wire_name && f.deprecated)
                })
        }
        PlannedBodyKind::Inline { parts, .. } => parts
            .iter()
            .map(&part)
            .any(|p| mentions_deprecated(ir, part_item(p))),
        PlannedBodyKind::Text | PlannedBodyKind::Bytes => false,
    }
}
