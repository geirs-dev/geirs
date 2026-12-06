//! Schema keywords the IR does not carry: one place decides which are errors
//! and which are warnings, for every schema the normalizer meets (a use site,
//! an `allOf` member, a nullable wrapper's member). See ADR `diagnostics-errors-not-drops`.

use geirs_core::diag::codes;
use geirs_openapi::{AdditionalProperties, Schema, pointer};

use crate::allof::same_schema;
use crate::context::Ctx;

/// Reports the keywords of `s` itself (not of its children).
pub(crate) fn report(ctx: &mut Ctx<'_>, s: &Schema) {
    if !s.unsupported.is_empty() {
        let mut message = format!(
            "unsupported schema keyword(s): {}",
            s.unsupported
                .iter()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for note in &s.unsupported_notes {
            message.push_str("; ");
            message.push_str(note);
        }
        ctx.diags.emit_hint(
            codes::E_SCHEMA_UNSUPPORTED,
            &s.pointer,
            message,
            "the IR cannot express this construct; simplify the schema or mark it `x-geirs-ignore`",
        );
    }
    if s.not_everything {
        ctx.diags.emit(
            codes::E_SCHEMA_FALSE,
            &pointer::child(&s.pointer, "not"),
            "`not: {}` rejects every value, so the schema matches no value",
        );
    }
    for k in &s.narrowing {
        let message = match k.as_str() {
            "if" => {
                "`if`/`then`/`else` only narrow the valid values; the client does not check them"
                    .to_owned()
            }
            k => format!("`{k}` only narrows the valid values; the client does not check it"),
        };
        ctx.diags.emit(
            codes::W_SCHEMA_NARROWING_IGNORED,
            &pointer::child(&s.pointer, k),
            message,
        );
    }
}

/// A `oneOf`/`anyOf` member that is nothing but narrowing keywords has no
/// type of its own to become a variant.
pub(crate) fn report_untyped_member(ctx: &mut Ctx<'_>, member: &Schema) {
    if !member.narrowing.is_empty() && member.is_empty() && !member.not_everything {
        ctx.diags.emit_hint(
            codes::E_SCHEMA_UNSUPPORTED,
            &member.pointer,
            "a `oneOf`/`anyOf` member that only says what it is not has no type of its own",
            "give the member a type, or drop it",
        );
    }
}

/// Carries a wrapper's keywords onto the member that replaces it.
pub(crate) fn carry(member: &mut Schema, wrapper: &Schema) {
    for k in &wrapper.unsupported {
        if !member.unsupported.contains(k) {
            member.unsupported.push(k.clone());
        }
    }
    for n in &wrapper.unsupported_notes {
        if !member.unsupported_notes.contains(n) {
            member.unsupported_notes.push(n.clone());
        }
    }
    for k in &wrapper.narrowing {
        if !member.narrowing.contains(k) {
            member.narrowing.push(k.clone());
        }
    }
    member.not_everything |= wrapper.not_everything;
}

/// Folds `patternProperties` and `unevaluatedProperties` into
/// `additionalProperties`, so everything downstream sees one "other
/// properties" keyword.
///
/// The key patterns are not checked: matching and other keys share one value
/// type. With `additionalProperties: true` the patterns cannot narrow the
/// value type, so it stays `any`.
pub(crate) fn open_keywords(ctx: &mut Ctx<'_>, s: &Schema) -> Schema {
    let mut out = s.clone();
    let mut additional = s.additional_properties.clone();
    if !s.pattern_properties.is_empty() {
        let pp = pointer::child(&s.pointer, "patternProperties");
        let mut schemas = s.pattern_properties.values();
        let first = schemas.next().cloned().unwrap_or_default();
        let same = schemas.all(|o| same_schema(ctx, &first, o));
        let value = if same {
            first
        } else {
            Schema {
                pointer: pp.clone(),
                boolean: Some(true),
                ..Schema::default()
            }
        };
        let note = if same {
            ""
        } else {
            "; the patterns have different schemas, so the values are `any`"
        };
        ctx.diags.emit(
            codes::W_SCHEMA_PATTERN_KEYS_IGNORED,
            &pp,
            format!("`patternProperties` key patterns are not checked{note}"),
        );
        additional = match additional {
            None | Some(AdditionalProperties::Bool(false)) => {
                Some(AdditionalProperties::Schema(Box::new(value)))
            }
            Some(AdditionalProperties::Bool(true)) => Some(AdditionalProperties::Bool(true)),
            Some(AdditionalProperties::Schema(b)) => {
                if !same_schema(ctx, &value, &b) {
                    ctx.diags.emit_hint(
                        codes::E_SCHEMA_UNSUPPORTED,
                        &s.pointer,
                        "`patternProperties` and `additionalProperties` have different schemas",
                        "give them the same schema, or drop one",
                    );
                }
                Some(AdditionalProperties::Schema(b))
            }
        };
    }
    if let Some(u) = &s.unevaluated_properties {
        additional = match additional {
            None => Some(u.clone()),
            Some(a) => {
                let same = match (&a, u) {
                    (AdditionalProperties::Bool(x), AdditionalProperties::Bool(y)) => x == y,
                    (AdditionalProperties::Schema(x), AdditionalProperties::Schema(y)) => {
                        same_schema(ctx, x, y)
                    }
                    _ => false,
                };
                if !same {
                    ctx.diags.emit_hint(
                        codes::E_SCHEMA_UNSUPPORTED,
                        &s.pointer,
                        "`unevaluatedProperties` and `additionalProperties` differ",
                        "keep one of them, or make them equal",
                    );
                }
                Some(a)
            }
        };
    }
    out.additional_properties = additional;
    out.pattern_properties.clear();
    out.unevaluated_properties = None;
    out
}
