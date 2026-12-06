//! Tagged and untagged unions as Swift enums with associated values.
//!
//! | Style | Decoding | Encoding |
//! |---|---|---|
//! | internal `{tag}` | read the tag from the object, decode the payload from the *same* decoder (a payload struct keeping `additional` properties is told which keys to leave out: `init(from:excluding:)`) | write the tag, then the payload into the same encoder |
//! | external | a bare string is a unit variant; an object has exactly one key, the tag | `{"tag": payload}` / `"tag"` |
//! | adjacent | read the tag, decode `content` | write the tag and `content` |
//! | untagged | variants by how many of the object's keys they know (`BestFitShape.order`, equal scores in order), the first that decodes wins; in order when at most one variant can be an object | the payload encodes itself |
//!
//! Open unions keep the whole JSON in `case unknown(tag:raw:)` and write it
//! back unchanged; a known tag with a bad payload is an error.

use geirs_core::{KnownKeys, ObjectShape, TagStyle, TypeDef, TypeKind, VariantPayload};
use geirs_plugin::Result;
use geirs_plugin::untagged::PlanOptions;

use super::{BlockView, Gen, docs, unique_name};

/// One variant, prepared.
struct V {
    case: String,
    tag: String,
    payload: Option<P>,
    indirect: bool,
}

struct P {
    ty: String,
    /// The payload is a struct that keeps `additional` properties.
    additional: bool,
    /// The payload is a nested (internally tagged) union.
    union: bool,
}

impl Gen<'_> {
    /// The Swift array of `BestFitShape` for one variant.
    fn shapes_literal(&self, shapes: &[ObjectShape]) -> String {
        let list = |names: Vec<&String>| {
            let names: Vec<_> = names
                .into_iter()
                .map(|n| self.naming().string_literal(n))
                .collect();
            format!("[{}]", names.join(", "))
        };
        let shapes: Vec<_> = shapes
            .iter()
            .map(|shape| {
                let known = match &shape.known {
                    KnownKeys::All => "nil".to_owned(),
                    KnownKeys::Only(names) => list(names.iter().collect()),
                };
                format!(
                    "BestFitShape(required: {}, known: {known})",
                    list(shape.required.iter().collect())
                )
            })
            .collect();
        format!("[{}]", shapes.join(", "))
    }

    fn has_additional(&self, id: &geirs_core::TypeId) -> bool {
        self.cx.type_override(id).is_none()
            && matches!(
                self.cx.ir.types.get(id).map(|d| &d.kind),
                Some(TypeKind::Struct(s)) if s.additional.is_some()
            )
    }

    pub(super) fn union_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::TaggedUnion(u) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.real_name(def);
        let vis = self.vis;
        let lit = |s: &str| self.naming().string_literal(s);
        let mut variants: Vec<V> = Vec::new();
        let mut taken: Vec<String> = Vec::new();
        let mut case_lines: Vec<String> = Vec::new();
        for v in &u.variants {
            let case = self.naming().variant_name(&v.name);
            if taken.contains(&case) {
                self.collision(&def.source, "union cases", &case);
            }
            taken.push(case.clone());
            let payload = match &v.payload {
                VariantPayload::Unit => None,
                VariantPayload::Struct { id } => Some(P {
                    ty: self.real_name_of(id),
                    additional: self.has_additional(id),
                    union: false,
                }),
                VariantPayload::Union { id } => Some(P {
                    ty: self.real_name_of(id),
                    additional: false,
                    union: true,
                }),
                VariantPayload::Value { ty } => Some(P {
                    ty: self.ty(ty),
                    additional: false,
                    union: false,
                }),
            };
            let indirect = Self::direct_edge(
                def,
                &geirs_core::Slot::Variant {
                    tag_value: v.tag_value.clone(),
                },
            );
            case_lines.extend(docs::comment("    ", &v.doc, &[]));
            let ind = if indirect { "indirect " } else { "" };
            match &payload {
                Some(p) => case_lines.push(format!("    {ind}case {case}({})", p.ty)),
                None => case_lines.push(format!("    case {case}")),
            }
            variants.push(V {
                case,
                tag: lit(&v.tag_value),
                payload,
                indirect,
            });
        }
        let _ = variants.iter().filter(|v| v.indirect).count();
        let unknown = unique_name("unknown", &taken);
        if u.open {
            case_lines.push(
                "    /// A tag this client does not know; the JSON is kept and encoded unchanged."
                    .into(),
            );
            case_lines.push(format!("    case {unknown}(tag: String, raw: AnyCodable)"));
        }
        let unknown_or_throw = |indent: &str, key: &str, container: Option<&str>| -> Vec<String> {
            if u.open {
                vec![format!(
                    "{indent}self = .{unknown}(tag: {key}, raw: try AnyCodable(from: decoder))"
                )]
            } else {
                let msg = format!("\"unknown tag \\({key}) for {name}\"");
                match container {
                    Some(c) => vec![format!(
                        "{indent}throw DecodingError.dataCorruptedError(forKey: DynamicKey({key}), in: {c}, debugDescription: {msg})"
                    )],
                    None => vec![format!(
                        "{indent}throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: {msg}))"
                    )],
                }
            }
        };

        let mut body = case_lines;
        body.push(String::new());
        let mut decode: Vec<String> = Vec::new();
        let mut encode: Vec<String> = Vec::new();
        let extra;
        match &u.style {
            TagStyle::Internal { tag } => {
                extra = format!(
                    "Tagged by the {} property, next to the variant's fields.",
                    docs::code(tag)
                );
                let tag_lit = lit(tag);
                decode.push(format!(
                    "    {vis}init(from decoder: any Decoder) throws {{"
                ));
                decode.push("        try self.init(from: decoder, excluding: [])".into());
                decode.push("    }".into());
                decode.push(String::new());
                decode.push(
                    "    init(from decoder: any Decoder, excluding: [String]) throws {".into(),
                );
                decode
                    .push("        let c = try decoder.container(keyedBy: DynamicKey.self)".into());
                decode.push(format!(
                    "        let tag = try c.decode(String.self, forKey: DynamicKey({tag_lit}))"
                ));
                decode.push("        switch tag {".into());
                for v in &variants {
                    decode.push(format!("        case {}:", v.tag));
                    match &v.payload {
                        None => decode.push(format!("            self = .{}", v.case)),
                        Some(p) if p.union || p.additional => decode.push(format!(
                            "            self = .{}(try {}(from: decoder, excluding: excluding + [{tag_lit}]))",
                            v.case, p.ty
                        )),
                        Some(p) => decode.push(format!(
                            "            self = .{}(try {}(from: decoder))",
                            v.case, p.ty
                        )),
                    }
                }
                decode.push("        default:".into());
                decode.extend(unknown_or_throw("            ", "tag", Some("c")));
                decode.push("        }".into());
                decode.push("    }".into());

                encode.push("        switch self {".into());
                for v in &variants {
                    match &v.payload {
                        Some(_) => {
                            encode.push(format!("        case .{}(let payload):", v.case));
                            encode.push(
                                "            var c = encoder.container(keyedBy: DynamicKey.self)"
                                    .into(),
                            );
                            encode.push(format!(
                                "            try c.encode({}, forKey: DynamicKey({tag_lit}))",
                                v.tag
                            ));
                            encode.push("            try payload.encode(to: encoder)".into());
                        }
                        None => {
                            encode.push(format!("        case .{}:", v.case));
                            encode.push(
                                "            var c = encoder.container(keyedBy: DynamicKey.self)"
                                    .into(),
                            );
                            encode.push(format!(
                                "            try c.encode({}, forKey: DynamicKey({tag_lit}))",
                                v.tag
                            ));
                        }
                    }
                }
            }
            TagStyle::External => {
                extra = "Tagged by the single key of an object (a bare string for variants without data)."
                    .to_owned();
                decode.push(format!(
                    "    {vis}init(from decoder: any Decoder) throws {{"
                ));
                decode.push(
                    "        if let tag = try? decoder.singleValueContainer().decode(String.self) {"
                        .into(),
                );
                decode.push("            switch tag {".into());
                for v in &variants {
                    if v.payload.is_none() {
                        decode.push(format!("            case {}:", v.tag));
                        decode.push(format!("                self = .{}", v.case));
                    } else {
                        decode.push(format!("            case {}:", v.tag));
                        decode.push(format!(
                            "                throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: \"variant of {name} needs a value\"))"
                        ));
                    }
                }
                decode.push("            default:".into());
                if u.open {
                    decode.push(format!(
                        "                self = .{unknown}(tag: tag, raw: .string(tag))"
                    ));
                } else {
                    decode.extend(unknown_or_throw("                ", "tag", None));
                }
                decode.push("            }".into());
                // Every branch throws when no variant is a bare string and the union is closed.
                if u.open || variants.iter().any(|v| v.payload.is_none()) {
                    decode.push("            return".into());
                }
                decode.push("        }".into());
                decode
                    .push("        let c = try decoder.container(keyedBy: DynamicKey.self)".into());
                decode.push(
                    "        guard c.allKeys.count == 1, let key = c.allKeys.first else {".into(),
                );
                decode.push(format!(
                    "            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: \"expected an object with exactly one key for {name}\"))"
                ));
                decode.push("        }".into());
                decode.push("        switch key.stringValue {".into());
                for v in &variants {
                    decode.push(format!("        case {}:", v.tag));
                    match &v.payload {
                        None => decode.push(format!("            self = .{}", v.case)),
                        Some(p) => decode.push(format!(
                            "            self = .{}(try c.decode({}.self, forKey: key))",
                            v.case, p.ty
                        )),
                    }
                }
                decode.push("        default:".into());
                if u.open {
                    decode.push(format!(
                        "            self = .{unknown}(tag: key.stringValue, raw: try AnyCodable(from: decoder))"
                    ));
                } else {
                    decode.push(format!(
                        "            throw DecodingError.dataCorruptedError(forKey: key, in: c, debugDescription: \"unknown tag \\(key.stringValue) for {name}\")"
                    ));
                }
                decode.push("        }".into());
                decode.push("    }".into());

                encode.push("        switch self {".into());
                for v in &variants {
                    match &v.payload {
                        Some(_) => {
                            encode.push(format!("        case .{}(let payload):", v.case));
                            encode.push(
                                "            var c = encoder.container(keyedBy: DynamicKey.self)"
                                    .into(),
                            );
                            encode.push(format!(
                                "            try c.encode(payload, forKey: DynamicKey({}))",
                                v.tag
                            ));
                        }
                        None => {
                            encode.push(format!("        case .{}:", v.case));
                            encode
                                .push("            var c = encoder.singleValueContainer()".into());
                            encode.push(format!("            try c.encode({})", v.tag));
                        }
                    }
                }
            }
            TagStyle::Adjacent { tag, content } => {
                extra = format!(
                    "Tagged by the {} property; the data is in {}.",
                    docs::code(tag),
                    docs::code(content)
                );
                let tag_lit = lit(tag);
                let content_lit = lit(content);
                decode.push(format!(
                    "    {vis}init(from decoder: any Decoder) throws {{"
                ));
                decode
                    .push("        let c = try decoder.container(keyedBy: DynamicKey.self)".into());
                decode.push(format!(
                    "        let tag = try c.decode(String.self, forKey: DynamicKey({tag_lit}))"
                ));
                decode.push("        switch tag {".into());
                for v in &variants {
                    decode.push(format!("        case {}:", v.tag));
                    match &v.payload {
                        None => decode.push(format!("            self = .{}", v.case)),
                        Some(p) => decode.push(format!(
                            "            self = .{}(try c.decode({}.self, forKey: DynamicKey({content_lit})))",
                            v.case, p.ty
                        )),
                    }
                }
                decode.push("        default:".into());
                decode.extend(unknown_or_throw("            ", "tag", Some("c")));
                decode.push("        }".into());
                decode.push("    }".into());

                encode.push("        switch self {".into());
                for v in &variants {
                    match &v.payload {
                        Some(_) => {
                            encode.push(format!("        case .{}(let payload):", v.case));
                            encode.push(
                                "            var c = encoder.container(keyedBy: DynamicKey.self)"
                                    .into(),
                            );
                            encode.push(format!(
                                "            try c.encode({}, forKey: DynamicKey({tag_lit}))",
                                v.tag
                            ));
                            encode.push(format!(
                                "            try c.encode(payload, forKey: DynamicKey({content_lit}))"
                            ));
                        }
                        None => {
                            encode.push(format!("        case .{}:", v.case));
                            encode.push(
                                "            var c = encoder.container(keyedBy: DynamicKey.self)"
                                    .into(),
                            );
                            encode.push(format!(
                                "            try c.encode({}, forKey: DynamicKey({tag_lit}))",
                                v.tag
                            ));
                        }
                    }
                }
            }
        }
        if u.open {
            encode.push(format!("        case .{unknown}(_, let raw):"));
            encode.push("            try raw.encode(to: encoder)".into());
        }
        encode.push("        }".into());
        body.extend(decode);
        body.push(String::new());
        body.push(format!(
            "    {vis}func encode(to encoder: any Encoder) throws {{"
        ));
        body.extend(encode);
        body.push("    }".into());
        let mut extras = vec![extra];
        if u.open {
            extras.push(format!(
                "Open: an unknown tag decodes to ``{unknown}`` and is encoded unchanged."
            ));
        }
        self.cx.render(
            "codable/block.swift.jinja",
            &BlockView {
                doc: self.doc("", def, &extras),
                header: format!("{vis}enum {name}: Codable, Hashable, Sendable {{"),
                body,
                after: self.deprecated_alias(def),
            },
        )
    }

    /// The enum of an untagged union, and whether it decodes by best fit.
    pub(super) fn untagged_item(&self, def: &TypeDef) -> Result<(String, bool)> {
        let TypeKind::UntaggedUnion(u) = &def.kind else {
            return Ok((String::new(), false));
        };
        let name = self.real_name(def);
        let vis = self.vis;
        let mut taken: Vec<String> = Vec::new();
        let mut body = Vec::new();
        let mut cases = Vec::new();
        let plan = self.cx.untagged_plan(u, &PlanOptions::default());
        for (index, v) in u.variants.iter().enumerate() {
            let case = self.naming().variant_name(&v.name);
            if taken.contains(&case) {
                self.collision(&def.source, "union cases", &case);
            }
            taken.push(case.clone());
            let ty = self.ty(&v.ty);
            let known = if plan.best_fit {
                self.shapes_literal(&plan.variants[index].shapes)
            } else {
                String::new()
            };
            let indirect = Self::direct_edge(def, &geirs_core::Slot::UntaggedVariant { index });
            let ind = if indirect { "indirect " } else { "" };
            body.push(format!("    {ind}case {case}({ty})"));
            cases.push((case, ty, known));
        }
        body.push(String::new());
        body.push(format!(
            "    {vis}init(from decoder: any Decoder) throws {{"
        ));
        let no_match = format!(
            "throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: \"no variant of {name} matches the value\"))"
        );
        if plan.best_fit {
            body.push("        let shapes: [[BestFitShape]] = [".into());
            for (_, _, known) in &cases {
                body.push(format!("            {known},"));
            }
            body.push("        ]".into());
            body.push("        for index in BestFitShape.order(shapes, from: decoder) {".into());
            body.push("            switch index {".into());
            for (index, (case, ty, _)) in cases.iter().enumerate() {
                body.push(format!("            case {index}:"));
                body.push(format!(
                    "                do {{ self = .{case}(try decodeValue({ty}.self, from: decoder)); return }} catch {{}}"
                ));
            }
            body.push("            default:".into());
            body.push("                break".into());
            body.push("            }".into());
            body.push("        }".into());
            body.push(format!("        {no_match}"));
        } else {
            for (case, ty, _) in &cases {
                body.push(format!(
                    "        do {{ self = .{case}(try decodeValue({ty}.self, from: decoder)); return }} catch {{}}"
                ));
            }
            body.push(format!("        {no_match}"));
        }
        body.push("    }".into());
        body.push(String::new());
        body.push(format!(
            "    {vis}func encode(to encoder: any Encoder) throws {{"
        ));
        body.push("        switch self {".into());
        for (case, _, _) in &cases {
            body.push(format!("        case .{case}(let value):"));
            body.push("            try value.encode(to: encoder)".into());
        }
        body.push("        }".into());
        body.push("    }".into());
        let item = self.cx.render(
            "codable/block.swift.jinja",
            &BlockView {
                doc: self.doc("", def, &[plan.doc().to_owned()]),
                header: format!("{vis}enum {name}: Codable, Hashable, Sendable {{"),
                body,
                after: self.deprecated_alias(def),
            },
        )?;
        Ok((item, plan.best_fit))
    }
}
