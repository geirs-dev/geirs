//! [`FeatureSet`]: what an IR uses, so plugins can be checked up front.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    ApiKeyLocation, BodyKind, Ir, ParamLocation, ParamShape, ParamStyle, Pointer, Presence,
    Primitive, ResponseKind, SecurityKind, StringFormat, TagStyle, TypeKind, TypeRef,
    VariantPayload, param_shape, type_refs_of_operation, type_refs_of_type, walk_type_ref,
};

/// A construct a plugin may or may not support.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    // Request bodies
    JsonRequestBody,
    MultipartRequestBody,
    UrlEncodedRequestBody,
    BinaryRequestBody,
    TextRequestBody,
    // Responses
    JsonResponse,
    BinaryResponse,
    TextResponse,
    ResponseHeaders,
    /// A 2xx `text/event-stream` response ([`crate::ResponseKind::EventStream`]).
    EventStreamResponse,
    /// A 2xx newline-delimited JSON response ([`crate::ResponseKind::JsonLines`]).
    JsonLinesResponse,
    // Parameters
    PathParams,
    QueryParams,
    HeaderParams,
    CookieParams,
    /// A query parameter with `style: deepObject`.
    DeepObjectParams,
    /// A parameter whose type is an array.
    ArrayParams,
    /// A parameter whose type is an object (map or struct), any style.
    ObjectParams,
    /// `label`, `matrix`, `spaceDelimited` or `pipeDelimited`.
    UncommonParamStyles,
    // Security
    ApiKeyHeader,
    ApiKeyQuery,
    ApiKeyCookie,
    HttpBearer,
    HttpBasic,
    #[serde(rename = "oauth2")]
    OAuth2,
    OpenIdConnect,
    MutualTls,
    /// An operation lists an empty security requirement (anonymous allowed)
    /// next to non-empty ones.
    OptionalAuth,
    // Types
    StringEnum,
    IntegerEnum,
    TaggedUnionInternal,
    TaggedUnionExternal,
    TaggedUnionAdjacent,
    /// A tagged-union variant whose payload is another union.
    NestedUnion,
    UntaggedUnion,
    Recursion,
    /// A [`TypeRef::Map`] anywhere.
    Maps,
    /// A [`crate::TypeKind::Tuple`] (`prefixItems`).
    Tuples,
    /// A struct with `additional` properties.
    AdditionalProperties,
    /// A required and nullable field.
    RequiredNullable,
    /// An optional and nullable field (tri-state: absent / null / value).
    OptionalNullable,
    /// A [`TypeRef::Nullable`] (nullable array items, map values, …).
    NestedNullable,
    Int64,
    UnsignedIntegers,
    /// 8- or 16-bit integers.
    SmallIntegers,
    Float32,
    DateTime,
    Date,
    Time,
    Duration,
    Uuid,
    /// Base64 strings (`format: byte`).
    Base64,
    /// Raw bytes ([`Primitive::Binary`]) inside a type (not a body).
    BinaryInModels,
    /// [`Primitive::JsonValue`].
    AnyValue,
    /// Validation constraints anywhere ([`crate::Constraints`]).
    Constraints,
    /// A field marked `readOnly` (never sent by the client).
    ReadOnlyFields,
    /// A field marked `writeOnly` (never returned by the server).
    WriteOnlyFields,
    /// A type only used in multipart/form bodies ([`crate::Usage`]).
    FormOnlyTypes,
}

impl Feature {
    /// `true` for features about type definitions (what a **model backend**
    /// must support); `false` for features about operations, parameters,
    /// bodies and security (what a **transport backend** must support).
    ///
    /// The capability check compares type features with
    /// `ModelBackend::supports()` and the others with
    /// `TransportBackend::supports()`; with `transport = "none"` only type
    /// features are checked.
    pub fn is_type_feature(self) -> bool {
        use Feature::*;
        match self {
            JsonRequestBody
            | MultipartRequestBody
            | UrlEncodedRequestBody
            | BinaryRequestBody
            | TextRequestBody
            | JsonResponse
            | BinaryResponse
            | TextResponse
            | ResponseHeaders
            | EventStreamResponse
            | JsonLinesResponse
            | PathParams
            | QueryParams
            | HeaderParams
            | CookieParams
            | DeepObjectParams
            | ArrayParams
            | ObjectParams
            | UncommonParamStyles
            | ApiKeyHeader
            | ApiKeyQuery
            | ApiKeyCookie
            | HttpBearer
            | HttpBasic
            | OAuth2
            | OpenIdConnect
            | MutualTls
            | OptionalAuth => false,
            StringEnum | IntegerEnum | TaggedUnionInternal | TaggedUnionExternal
            | TaggedUnionAdjacent | NestedUnion | UntaggedUnion | Recursion | Maps | Tuples
            | AdditionalProperties | RequiredNullable | OptionalNullable | NestedNullable
            | Int64 | UnsignedIntegers | SmallIntegers | Float32 | DateTime | Date | Time
            | Duration | Uuid | Base64 | BinaryInModels | AnyValue | Constraints
            | ReadOnlyFields | WriteOnlyFields | FormOnlyTypes => true,
        }
    }

    /// Every feature, in declaration (= sort) order.
    pub const ALL: &'static [Feature] = &[
        Feature::JsonRequestBody,
        Feature::MultipartRequestBody,
        Feature::UrlEncodedRequestBody,
        Feature::BinaryRequestBody,
        Feature::TextRequestBody,
        Feature::JsonResponse,
        Feature::BinaryResponse,
        Feature::TextResponse,
        Feature::ResponseHeaders,
        Feature::EventStreamResponse,
        Feature::JsonLinesResponse,
        Feature::PathParams,
        Feature::QueryParams,
        Feature::HeaderParams,
        Feature::CookieParams,
        Feature::DeepObjectParams,
        Feature::ArrayParams,
        Feature::ObjectParams,
        Feature::UncommonParamStyles,
        Feature::ApiKeyHeader,
        Feature::ApiKeyQuery,
        Feature::ApiKeyCookie,
        Feature::HttpBearer,
        Feature::HttpBasic,
        Feature::OAuth2,
        Feature::OpenIdConnect,
        Feature::MutualTls,
        Feature::OptionalAuth,
        Feature::StringEnum,
        Feature::IntegerEnum,
        Feature::TaggedUnionInternal,
        Feature::TaggedUnionExternal,
        Feature::TaggedUnionAdjacent,
        Feature::NestedUnion,
        Feature::UntaggedUnion,
        Feature::Recursion,
        Feature::Maps,
        Feature::Tuples,
        Feature::AdditionalProperties,
        Feature::RequiredNullable,
        Feature::OptionalNullable,
        Feature::NestedNullable,
        Feature::Int64,
        Feature::UnsignedIntegers,
        Feature::SmallIntegers,
        Feature::Float32,
        Feature::DateTime,
        Feature::Date,
        Feature::Time,
        Feature::Duration,
        Feature::Uuid,
        Feature::Base64,
        Feature::BinaryInModels,
        Feature::AnyValue,
        Feature::Constraints,
        Feature::ReadOnlyFields,
        Feature::WriteOnlyFields,
        Feature::FormOnlyTypes,
    ];

    /// The snake_case name used in JSON (`multipart_request_body`).
    pub fn as_str(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }
}

/// One feature and where it is used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FeatureUse {
    pub feature: Feature,
    /// How many IR nodes use it.
    pub count: usize,
    /// Up to [`FeatureSet::MAX_SOURCES`] spec locations using it, sorted.
    pub sources: Vec<Pointer>,
}

/// The features an IR uses, sorted by feature.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct FeatureSet(pub Vec<FeatureUse>);

impl FeatureSet {
    pub const MAX_SOURCES: usize = 5;

    pub fn contains(&self, f: Feature) -> bool {
        self.0.iter().any(|u| u.feature == f)
    }

    pub fn get(&self, f: Feature) -> Option<&FeatureUse> {
        self.0.iter().find(|u| u.feature == f)
    }

    pub fn features(&self) -> impl Iterator<Item = Feature> + '_ {
        self.0.iter().map(|u| u.feature)
    }

    /// Computes the feature set of an IR. [`Ir::features`] calls it.
    pub fn compute(ir: &Ir) -> Self {
        let mut acc = Acc::default();
        for def in ir.types.values() {
            let src = &def.source;
            if !def.recursive_via.is_empty() {
                acc.add(Feature::Recursion, src);
            }
            if !def.constraints.is_empty() {
                acc.add(Feature::Constraints, src);
            }
            if def.usage.form && !def.usage.json {
                acc.add(Feature::FormOnlyTypes, src);
            }
            match &def.kind {
                TypeKind::Struct(s) => {
                    if s.additional.is_some() {
                        acc.add(Feature::AdditionalProperties, src);
                    }
                    for f in &s.fields {
                        if !f.constraints.is_empty() {
                            acc.add(Feature::Constraints, &f.source);
                        }
                        if f.read_only {
                            acc.add(Feature::ReadOnlyFields, &f.source);
                        }
                        if f.write_only {
                            acc.add(Feature::WriteOnlyFields, &f.source);
                        }
                        if f.nullable {
                            match f.presence {
                                Presence::Required => acc.add(Feature::RequiredNullable, &f.source),
                                Presence::Optional => acc.add(Feature::OptionalNullable, &f.source),
                            }
                        }
                    }
                }
                TypeKind::Enum(e) => acc.add(
                    match e.repr {
                        crate::EnumRepr::String => Feature::StringEnum,
                        crate::EnumRepr::Integer { .. } => Feature::IntegerEnum,
                    },
                    src,
                ),
                TypeKind::TaggedUnion(u) => {
                    acc.add(
                        match u.style {
                            TagStyle::Internal { .. } => Feature::TaggedUnionInternal,
                            TagStyle::External => Feature::TaggedUnionExternal,
                            TagStyle::Adjacent { .. } => Feature::TaggedUnionAdjacent,
                        },
                        src,
                    );
                    if u.variants
                        .iter()
                        .any(|v| matches!(v.payload, VariantPayload::Union { .. }))
                    {
                        acc.add(Feature::NestedUnion, src);
                    }
                }
                TypeKind::UntaggedUnion(_) => acc.add(Feature::UntaggedUnion, src),
                TypeKind::Tuple(t) => {
                    acc.add(Feature::Tuples, src);
                    if t.items.iter().any(|i| !i.constraints.is_empty()) {
                        acc.add(Feature::Constraints, src);
                    }
                }
                TypeKind::Alias(_) => {}
            }
            let field_sources: Vec<(Option<&Pointer>, &TypeRef)> = match &def.kind {
                TypeKind::Struct(s) => {
                    let mut v: Vec<_> = s.fields.iter().map(|f| (Some(&f.source), &f.ty)).collect();
                    if let Some(a) = &s.additional {
                        v.push((None, a));
                    }
                    v
                }
                other => type_refs_of_type(other)
                    .into_iter()
                    .map(|(_, t)| (None, t))
                    .collect(),
            };
            for (fsrc, t) in field_sources {
                acc.type_ref(t, fsrc.unwrap_or(src), true);
            }
        }
        for op in &ir.operations {
            let src = &op.source;
            for p in &op.params {
                acc.add(
                    match p.location {
                        ParamLocation::Path => Feature::PathParams,
                        ParamLocation::Query => Feature::QueryParams,
                        ParamLocation::Header => Feature::HeaderParams,
                        ParamLocation::Cookie => Feature::CookieParams,
                    },
                    &p.source,
                );
                match p.style {
                    ParamStyle::DeepObject => acc.add(Feature::DeepObjectParams, &p.source),
                    ParamStyle::Label
                    | ParamStyle::Matrix
                    | ParamStyle::SpaceDelimited
                    | ParamStyle::PipeDelimited => {
                        acc.add(Feature::UncommonParamStyles, &p.source);
                    }
                    ParamStyle::Simple | ParamStyle::Form => {}
                }
                if !p.constraints.is_empty() {
                    acc.add(Feature::Constraints, &p.source);
                }
                match param_shape(ir, &p.ty) {
                    ParamShape::Array(_) => acc.add(Feature::ArrayParams, &p.source),
                    ParamShape::Object => acc.add(Feature::ObjectParams, &p.source),
                    ParamShape::Scalar | ParamShape::Json => {}
                }
            }
            if let Some(body) = &op.body {
                for c in &body.contents {
                    acc.add(
                        match c.kind {
                            BodyKind::Json { .. } => Feature::JsonRequestBody,
                            BodyKind::Multipart { .. } => Feature::MultipartRequestBody,
                            BodyKind::FormUrlEncoded { .. } => Feature::UrlEncodedRequestBody,
                            BodyKind::Binary => Feature::BinaryRequestBody,
                            BodyKind::Text => Feature::TextRequestBody,
                        },
                        src,
                    );
                }
            }
            for r in &op.responses {
                // A stream beside the primary content is an alternative
                // (`I-STREAM-ALTERNATIVE`): it asks nothing.
                let demanded = r.demanded_stream();
                for c in &r.contents {
                    if matches!(
                        c.kind,
                        ResponseKind::EventStream { .. } | ResponseKind::JsonLines { .. }
                    ) && !demanded.is_some_and(|d| std::ptr::eq(d, c))
                    {
                        continue;
                    }
                    acc.add(
                        match c.kind {
                            ResponseKind::EventStream { .. } => Feature::EventStreamResponse,
                            ResponseKind::JsonLines { .. } => Feature::JsonLinesResponse,
                            ResponseKind::Json { .. } => Feature::JsonResponse,
                            ResponseKind::Text => Feature::TextResponse,
                            ResponseKind::Binary => Feature::BinaryResponse,
                        },
                        src,
                    );
                }
                if !r.headers.is_empty() {
                    acc.add(Feature::ResponseHeaders, src);
                }
                for h in &r.headers {
                    if !h.constraints.is_empty() {
                        acc.add(Feature::Constraints, &h.source);
                    }
                }
            }
            for t in type_refs_of_operation(op) {
                acc.type_ref(t, src, false);
            }
            if op.security.len() > 1 && op.security.iter().any(|r| r.schemes.is_empty()) {
                acc.add(Feature::OptionalAuth, src);
            }
        }
        // Auth features come from the schemes the operations reference: a
        // scheme that is only declared (or only used by filtered-out
        // operations) asks nothing of a transport.
        let used: std::collections::BTreeSet<&str> = ir
            .operations
            .iter()
            .flat_map(|op| &op.security)
            .flat_map(|r| &r.schemes)
            .map(|u| u.scheme.as_str())
            .collect();
        for s in ir
            .security_schemes
            .iter()
            .filter(|s| used.contains(s.id.as_str()))
        {
            let f = match &s.kind {
                SecurityKind::ApiKey { location, .. } => match location {
                    ApiKeyLocation::Header => Feature::ApiKeyHeader,
                    ApiKeyLocation::Query => Feature::ApiKeyQuery,
                    ApiKeyLocation::Cookie => Feature::ApiKeyCookie,
                },
                SecurityKind::HttpBearer { .. } => Feature::HttpBearer,
                SecurityKind::HttpBasic => Feature::HttpBasic,
                SecurityKind::OAuth2 { .. } => Feature::OAuth2,
                SecurityKind::OpenIdConnect { .. } => Feature::OpenIdConnect,
                SecurityKind::MutualTls => Feature::MutualTls,
            };
            acc.add(f, &s.source);
        }
        acc.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::Feature;

    #[test]
    fn all_is_complete_and_sorted() {
        let mut sorted = Feature::ALL.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted, Feature::ALL);
        // 58 features at IR v3; update ALL when adding one.
        assert_eq!(Feature::ALL.len(), 58);
        assert_eq!(Feature::OAuth2.as_str(), "oauth2");
    }
}

#[derive(Default)]
struct Acc {
    uses: BTreeMap<Feature, (usize, std::collections::BTreeSet<Pointer>)>,
}

impl Acc {
    fn add(&mut self, f: Feature, src: &Pointer) {
        let e = self.uses.entry(f).or_default();
        e.0 += 1;
        e.1.insert(src.clone());
    }

    fn type_ref(&mut self, t: &TypeRef, src: &Pointer, in_model: bool) {
        walk_type_ref(t, &mut |r, _| match r {
            TypeRef::Map { .. } => self.add(Feature::Maps, src),
            TypeRef::Nullable { .. } => self.add(Feature::NestedNullable, src),
            TypeRef::Primitive(p) => match p {
                Primitive::Integer { bits, signed } => {
                    if *bits == 64 {
                        self.add(Feature::Int64, src);
                    }
                    if *bits < 32 {
                        self.add(Feature::SmallIntegers, src);
                    }
                    if !signed {
                        self.add(Feature::UnsignedIntegers, src);
                    }
                }
                Primitive::Float { bits } if *bits == 32 => self.add(Feature::Float32, src),
                Primitive::String { format: Some(f) } => match f {
                    StringFormat::DateTime => self.add(Feature::DateTime, src),
                    StringFormat::Date => self.add(Feature::Date, src),
                    StringFormat::Time => self.add(Feature::Time, src),
                    StringFormat::Duration => self.add(Feature::Duration, src),
                    StringFormat::Uuid => self.add(Feature::Uuid, src),
                    StringFormat::Base64 => self.add(Feature::Base64, src),
                    _ => {}
                },
                Primitive::Binary if in_model => self.add(Feature::BinaryInModels, src),
                Primitive::JsonValue => self.add(Feature::AnyValue, src),
                _ => {}
            },
            TypeRef::Named { .. } | TypeRef::Array { .. } => {}
        });
    }

    fn finish(self) -> FeatureSet {
        FeatureSet(
            self.uses
                .into_iter()
                .map(|(feature, (count, sources))| FeatureUse {
                    feature,
                    count,
                    sources: sources.into_iter().take(FeatureSet::MAX_SOURCES).collect(),
                })
                .collect(),
        )
    }
}
