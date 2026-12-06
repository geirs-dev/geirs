//! The capability check, run before anything is emitted.

use geirs_core::diag::codes;
use geirs_core::{Diagnostic, Diagnostics, FeatureSet};

use crate::{ModelBackend, TransportBackend};

/// Checks, for a model backend and an optional transport (`None` for
/// `transport = "none"`):
///
/// 1. every **type** feature of the IR is in `model.supports()`;
/// 2. every **operation** feature is in `transport.supports()` (skipped
///    without a transport: no client is emitted);
/// 3. `transport.requires() ⊆ model.provides()`.
///
/// Each miss is one `E-CAPABILITY-MISSING` naming the feature, the plugin,
/// how often the spec uses it and where (up to five spec pointers).
pub fn check_capabilities(
    features: &FeatureSet,
    model: &dyn ModelBackend,
    transport: Option<&dyn TransportBackend>,
) -> Diagnostics {
    let mut diags = Diagnostics::default();
    for u in &features.0 {
        let (who, supported) = if u.feature.is_type_feature() {
            (
                format!("model backend `{}`", model.id()),
                model.supports().contains(&u.feature),
            )
        } else if let Some(t) = transport {
            (
                format!("transport `{}`", t.id()),
                t.supports().contains(&u.feature),
            )
        } else {
            continue;
        };
        if supported {
            continue;
        }
        let mut msg = format!(
            "{who} does not support `{}`, used {} time(s) by the spec",
            u.feature.as_str(),
            u.count
        );
        if !u.sources.is_empty() {
            msg.push_str(": ");
            msg.push_str(&u.sources.join(", "));
        }
        diags.push(
            Diagnostic::new(
                codes::E_CAPABILITY_MISSING,
                u.sources.first().map(String::as_str),
                msg,
            )
            .with_hint("pick another backend, or filter the operations or types that use it out with `[filter]`"),
        );
    }
    if let Some(t) = transport {
        for cap in t.requires() {
            if !model.provides().contains(cap) {
                diags.push(Diagnostic::new(
                    codes::E_CAPABILITY_MISSING,
                    None,
                    format!(
                        "transport `{}` requires `{}` from the model backend, which model backend `{}` does not provide",
                        t.id(),
                        serde_json::to_value(cap)
                            .ok()
                            .and_then(|v| v.as_str().map(str::to_owned))
                            .unwrap_or_default(),
                        model.id()
                    ),
                ));
            }
        }
    }
    diags
}
