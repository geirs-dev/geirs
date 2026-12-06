//! Tagged and untagged unions as sealed interfaces with one nested record
//! per variant.
//!
//! | Style | Decoding | Encoding |
//! |---|---|---|
//! | internal `{tag}` | read the tag; decode the payload from the same object without the tag (a nested union reads its own tag from it) | the tag, then the payload's properties |
//! | external | a bare string is a unit variant; an object has exactly one key, the tag | `{"tag": payload}` / `"tag"` |
//! | adjacent | read the tag, decode `content` | the tag and `content` |
//! | untagged | score every variant by the object's keys its matching shapes know, then try them from the highest score down (equal ones in order), only on the JSON kinds the type accepts; the first that decodes wins (in order when at most one variant can be an object) | the payload as it is |
//!
//! Open unions keep the whole JSON in `record Unknown(String tag, JsonNode
//! raw)` and write it back unchanged; a known tag with a bad payload is an
//! error.

use geirs_core::{KnownKeys, ObjectShape, TagStyle, TypeDef, TypeKind, TypeRef, VariantPayload};
use geirs_plugin::Result;
use geirs_plugin::untagged::PlanOptions;

use super::{FileView, Gen, JSON_CREATOR, JSON_VALUE, unique_name};
use crate::docs;
use crate::types::{is_primitive, unboxed};

/// The record names of a union's variants (tagged or untagged), made
/// unique against the union's own name (a nested class cannot have it).
pub(crate) fn variant_names(naming: &dyn geirs_plugin::Naming, def: &TypeDef) -> Vec<String> {
    let own = naming.type_name(&def.name);
    let names: Vec<&geirs_core::Name> = match &def.kind {
        TypeKind::TaggedUnion(u) => u.variants.iter().map(|v| &v.name).collect(),
        TypeKind::UntaggedUnion(u) => u.variants.iter().map(|v| &v.name).collect(),
        _ => Vec::new(),
    };
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let base = naming.variant_name(n);
        let mut taken = out.clone();
        taken.push(own.clone());
        let name = if base == own {
            unique_name(&base, &taken)
        } else {
            base
        };
        out.push(name);
    }
    out
}

/// One variant, prepared.
struct V {
    record: String,
    tag: String,
    /// The tag as a Java literal.
    tag_lit: String,
    doc: Vec<String>,
    payload: Option<P>,
}

struct P {
    /// The payload as declared in the record.
    decl: String,
    /// The IR type of the payload.
    ty: TypeRef,
    /// May be `null` (a nullable value payload).
    nullable: bool,
}

impl Gen<'_, '_> {
    fn variant_doc(&self, doc: &geirs_core::Doc, what: String, has_value: bool) -> Vec<String> {
        let tags = if has_value {
            vec!["@param value the payload".to_owned()]
        } else {
            Vec::new()
        };
        docs::javadoc("    ", doc, &[what], &tags)
    }

    /// A record of a variant: its doc, header, optional null check and
    /// `toJson` body expression.
    fn variant_record(&self, name: &str, v: &V, to_json: &str, body: &mut Vec<String>) {
        let jn = self.x.flavor.json_node();
        body.extend(v.doc.iter().cloned());
        match &v.payload {
            Some(p) => {
                body.push(format!(
                    "    record {}({} value) implements {name} {{",
                    v.record, p.decl
                ));
                if !p.nullable && !is_primitive(&p.decl) {
                    body.push("        /** Checks the payload. */".into());
                    body.push(format!("        public {} {{", v.record));
                    body.push(
                        "            java.util.Objects.requireNonNull(value, \"value\");".into(),
                    );
                    body.push("        }".into());
                    body.push(String::new());
                }
            }
            None => body.push(format!("    record {}() implements {name} {{", v.record)),
        }
        body.push("        @Override".into());
        body.push(format!("        public {jn} toJson() {{"));
        body.push(format!("            return {to_json};"));
        body.push("        }".into());
        body.push("    }".into());
    }

    fn union_head(&self, name: &str, body: &mut Vec<String>) {
        let jn = self.x.flavor.json_node();
        body.push("    /** This value as JSON. */".into());
        body.push(format!("    {JSON_VALUE}"));
        body.push(format!("    {jn} toJson();"));
        body.push(String::new());
        body.push(format!(
            "    /** Reads a {{@link {name}}} from JSON; throws {{@link JsonDecodeException}} when it does not fit. */"
        ));
        body.push(format!("    {JSON_CREATOR}"));
        body.push(format!("    static {name} fromJson({jn} node) {{"));
        body.push("        return decodeJson(node, \"$\");".into());
        body.push("    }".into());
        body.push(String::new());
        body.extend(self.decode_doc(name));
    }

    pub(super) fn union_file(&self, def: &TypeDef) -> Result<FileView> {
        let jn = self.x.flavor.json_node();
        let on = self.x.flavor.object_node();
        let TypeKind::TaggedUnion(u) = &def.kind else {
            return Err(geirs_plugin::PluginError::Other("not a union".into()));
        };
        let name = self.type_name(def);
        let records = variant_names(self.naming(), def);
        let mut taken: Vec<String> = Vec::new();
        for r in &records {
            if taken.contains(r) {
                self.collision(&def.source, "union variants", r);
            }
            taken.push(r.clone());
        }
        let mut all = records.clone();
        all.push(name.clone());
        let unknown = unique_name("Unknown", &all);
        let mut shadow = records.clone();
        shadow.push(unknown.clone());
        let x = &self.x;

        let mut variants: Vec<V> = Vec::new();
        for (record, v) in records.iter().zip(&u.variants) {
            let payload = match &v.payload {
                VariantPayload::Unit => None,
                VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                    let ty = TypeRef::Named { id: id.clone() };
                    Some(P {
                        decl: x.ty(&ty, &shadow),
                        ty,
                        nullable: false,
                    })
                }
                VariantPayload::Value { ty } => {
                    let nullable = matches!(ty, TypeRef::Nullable { .. });
                    let t = x.ty(ty, &shadow);
                    Some(P {
                        decl: if nullable { t } else { unboxed(&t).to_owned() },
                        ty: ty.clone(),
                        nullable,
                    })
                }
            };
            variants.push(V {
                record: record.clone(),
                tag: v.tag_value.clone(),
                tag_lit: self.lit(&v.tag_value),
                doc: self.variant_doc(
                    &v.doc,
                    format!("The variant tagged {}.", docs::code(&v.tag_value)),
                    payload.is_some(),
                ),
                payload,
            });
        }

        let mut body = Vec::new();
        self.union_head(&name, &mut body);
        body.push(format!(
            "    static {name} decodeJson({jn} node, String path) {{"
        ));
        let unknown_or_throw = |indent: &str, tag: &str, body: &mut Vec<String>| {
            if u.open {
                body.push(format!("{indent}return new {unknown}({tag}, node);"));
            } else {
                body.push(format!(
                    "{indent}throw GeirsJson.error(path, \"unknown variant of {name}: \" + {tag});"
                ));
            }
        };
        let extra;
        match &u.style {
            TagStyle::Internal { tag } => {
                extra = format!(
                    "Tagged by the {} property, next to the variant's properties.",
                    docs::code(tag)
                );
                let tag_lit = self.lit(tag);
                body.push(format!(
                    "        {on} _o = GeirsJson.expectObject(node, path);"
                ));
                body.push(format!(
                    "        String _tag = GeirsJson.tagOf(_o, {tag_lit}, path);"
                ));
                body.push("        switch (_tag) {".into());
                for v in &variants {
                    body.push(format!("            case {}:", v.tag_lit));
                    match &v.payload {
                        None => body.push(format!("                return new {}();", v.record)),
                        Some(p) => body.push(format!(
                            "                return new {}({});",
                            v.record,
                            x.dec_call(
                                &p.ty,
                                &format!("GeirsJson.without(_o, {tag_lit})"),
                                "path",
                                &shadow
                            )
                        )),
                    }
                }
                body.push("            default:".into());
                unknown_or_throw("                ", "_tag", &mut body);
                body.push("        }".into());
                body.push("    }".into());
                for v in &variants {
                    body.push(String::new());
                    let payload = match &v.payload {
                        None => "GeirsJson.object()".to_owned(),
                        Some(p) => x.enc_call(&p.ty, "this.value", &shadow),
                    };
                    let to_json = format!("GeirsJson.tagged({tag_lit}, {}, {payload})", v.tag_lit);
                    self.variant_record(&name, v, &to_json, &mut body);
                }
            }
            TagStyle::External => {
                extra = "Tagged by the single key of an object (a bare string for variants without data)."
                    .to_owned();
                body.push("        if (GeirsJson.isString(node)) {".into());
                body.push("            String _text = GeirsJson.stringValue(node);".into());
                body.push("            switch (_text) {".into());
                for v in &variants {
                    body.push(format!("                case {}:", v.tag_lit));
                    match &v.payload {
                        None => {
                            body.push(format!("                    return new {}();", v.record))
                        }
                        Some(_) => body.push(format!(
                            "                    throw GeirsJson.error(path, {});",
                            self.lit(&format!("the variant {} of {name} needs a value", v.tag))
                        )),
                    }
                }
                body.push("                default:".into());
                unknown_or_throw("                    ", "_text", &mut body);
                body.push("            }".into());
                body.push("        }".into());
                body.push(format!(
                    "        {on} _o = GeirsJson.expectObject(node, path);"
                ));
                body.push("        String _tag = GeirsJson.externalKey(_o, path);".into());
                body.push("        switch (_tag) {".into());
                for v in &variants {
                    body.push(format!("            case {}:", v.tag_lit));
                    match &v.payload {
                        None => body.push(format!("                return new {}();", v.record)),
                        Some(p) => {
                            let f = if p.nullable {
                                "requiredNullable"
                            } else {
                                "required"
                            };
                            body.push(format!(
                                "                return new {}(GeirsJson.{f}(_o, {}, path, {}));",
                                v.record,
                                v.tag_lit,
                                x.dec_fn(&p.ty, &shadow)
                            ));
                        }
                    }
                }
                body.push("            default:".into());
                unknown_or_throw("                ", "_tag", &mut body);
                body.push("        }".into());
                body.push("    }".into());
                for v in &variants {
                    body.push(String::new());
                    let to_json = match &v.payload {
                        None => format!("GeirsJson.encodeString({})", v.tag_lit),
                        Some(p) => format!(
                            "GeirsJson.single({}, {})",
                            v.tag_lit,
                            x.enc_call(&p.ty, "this.value", &shadow)
                        ),
                    };
                    self.variant_record(&name, v, &to_json, &mut body);
                }
            }
            TagStyle::Adjacent { tag, content } => {
                extra = format!(
                    "Tagged by the {} property; the data is in {}.",
                    docs::code(tag),
                    docs::code(content)
                );
                let tag_lit = self.lit(tag);
                let content_lit = self.lit(content);
                body.push(format!(
                    "        {on} _o = GeirsJson.expectObject(node, path);"
                ));
                body.push(format!(
                    "        String _tag = GeirsJson.tagOf(_o, {tag_lit}, path);"
                ));
                body.push("        switch (_tag) {".into());
                for v in &variants {
                    body.push(format!("            case {}:", v.tag_lit));
                    match &v.payload {
                        None => body.push(format!("                return new {}();", v.record)),
                        Some(p) => {
                            let f = if p.nullable {
                                "requiredNullable"
                            } else {
                                "required"
                            };
                            body.push(format!(
                                "                return new {}(GeirsJson.{f}(_o, {content_lit}, path, {}));",
                                v.record,
                                x.dec_fn(&p.ty, &shadow)
                            ));
                        }
                    }
                }
                body.push("            default:".into());
                unknown_or_throw("                ", "_tag", &mut body);
                body.push("        }".into());
                body.push("    }".into());
                for v in &variants {
                    body.push(String::new());
                    let to_json = match &v.payload {
                        None => format!(
                            "GeirsJson.tagged({tag_lit}, {}, GeirsJson.object())",
                            v.tag_lit
                        ),
                        Some(p) => format!(
                            "GeirsJson.adjacent({tag_lit}, {}, {content_lit}, {})",
                            v.tag_lit,
                            x.enc_call(&p.ty, "this.value", &shadow)
                        ),
                    };
                    self.variant_record(&name, v, &to_json, &mut body);
                }
            }
        }
        if u.open {
            body.push(String::new());
            body.push("    /**".into());
            body.push(
                "     * A variant this client does not know; the JSON is kept and encoded unchanged."
                    .into(),
            );
            body.push("     *".into());
            body.push("     * @param tag the unknown tag".into());
            body.push("     * @param raw the whole JSON value".into());
            body.push("     */".into());
            body.push(format!(
                "    record {unknown}(String tag, {jn} raw) implements {name} {{"
            ));
            body.push("        /**".into());
            body.push("         * Checks the values.".into());
            body.push("         *".into());
            body.push("         * @param tag the unknown tag".into());
            body.push("         * @param raw the whole JSON value".into());
            body.push("         */".into());
            body.push(format!("        public {unknown} {{"));
            body.push("            java.util.Objects.requireNonNull(tag, \"tag\");".into());
            body.push("            java.util.Objects.requireNonNull(raw, \"raw\");".into());
            body.push("        }".into());
            body.push(String::new());
            body.push("        @Override".into());
            body.push(format!("        public {jn} toJson() {{"));
            body.push("            return this.raw;".into());
            body.push("        }".into());
            body.push("    }".into());
        }
        let mut extras = vec![extra];
        if u.open {
            extras.push(format!(
                "Open: an unknown tag decodes to {{@link {unknown}}} and is encoded unchanged."
            ));
        }
        let mut permits: Vec<String> = variants
            .iter()
            .map(|v| format!("{name}.{}", v.record))
            .collect();
        if u.open {
            permits.push(format!("{name}.{unknown}"));
        }
        Ok(FileView {
            package: x.package.clone(),
            doc: self.doc(def, &extras, &[]),
            annotations: self.annotations(def),
            header: format!(
                "public sealed interface {name} permits {} {{",
                permits.join(", ")
            ),
            body,
            footer: "}".into(),
        })
    }

    /// The file of an untagged union, and whether it decodes by best fit.
    pub(super) fn untagged_file(&self, def: &TypeDef) -> Result<(FileView, bool)> {
        let jn = self.x.flavor.json_node();
        let TypeKind::UntaggedUnion(u) = &def.kind else {
            return Err(geirs_plugin::PluginError::Other("not a union".into()));
        };
        let name = self.type_name(def);
        let records = variant_names(self.naming(), def);
        let mut taken: Vec<String> = Vec::new();
        for r in &records {
            if taken.contains(r) {
                self.collision(&def.source, "union variants", r);
            }
            taken.push(r.clone());
        }
        let shadow = records.clone();
        let x = &self.x;
        let mut body = Vec::new();
        self.union_head(&name, &mut body);
        body.push(format!(
            "    static {name} decodeJson({jn} node, String path) {{"
        ));
        let plan = self.cx.untagged_plan(u, &PlanOptions::default());
        let mut attempts = Vec::new();
        let mut variants = Vec::new();
        for (index, (record, v)) in records.iter().zip(&u.variants).enumerate() {
            let nullable = matches!(v.ty, TypeRef::Nullable { .. });
            let t = x.ty(&v.ty, &shadow);
            let decl = if nullable { t } else { unboxed(&t).to_owned() };
            let planned = &plan.variants[index];
            if plan.best_fit {
                let mut args = vec![
                    x.kinds_expr(planned.kinds),
                    format!(
                        "() -> new {record}({})",
                        x.dec_call(&v.ty, "node", "path", &shadow)
                    ),
                ];
                args.extend(planned.shapes.iter().map(|s| self.shape_expr(s)));
                attempts.push(format!(
                    "                new GeirsJson.Attempt<{name}>({})",
                    args.join(", ")
                ));
            } else {
                body.push(format!(
                    "        if (GeirsJson.isKind(node, {})) {{",
                    x.kinds_expr(planned.kinds)
                ));
                body.push("            try {".into());
                body.push(format!(
                    "                return new {record}({});",
                    x.dec_call(&v.ty, "node", "path", &shadow)
                ));
                body.push("            } catch (JsonDecodeException e) {".into());
                body.push("                // not this variant: try the next one".into());
                body.push("            }".into());
                body.push("        }".into());
            }
            variants.push(V {
                record: record.clone(),
                tag: String::new(),
                tag_lit: String::new(),
                doc: self.variant_doc(
                    &geirs_core::Doc::default(),
                    format!("The variant {}.", docs::code(&v.name.original)),
                    true,
                ),
                payload: Some(P {
                    decl,
                    ty: v.ty.clone(),
                    nullable,
                }),
            });
        }
        if plan.best_fit {
            body.push(format!(
                "        return GeirsJson.<{name}>decodeBestFit(node, path, {},",
                self.lit(&name)
            ));
            body.push(attempts.join(",\n"));
            body.push("        );".into());
        } else {
            body.push(format!(
                "        throw GeirsJson.error(path, \"no variant of {name} matches the value\");"
            ));
        }
        body.push("    }".into());
        for v in &variants {
            body.push(String::new());
            let to_json = match &v.payload {
                Some(p) => x.enc_call(&p.ty, "this.value", &shadow),
                None => "GeirsJson.object()".to_owned(),
            };
            self.variant_record(&name, v, &to_json, &mut body);
        }
        let permits: Vec<String> = variants
            .iter()
            .map(|v| format!("{name}.{}", v.record))
            .collect();
        let file = FileView {
            package: x.package.clone(),
            doc: self.doc(
                def,
                &[if plan.best_fit {
                    "Untagged: decoding keeps the variant that fits and knows the most of the object's keys, the first of equal ones."
                } else {
                    "Untagged: decoding tries each variant in the declared order, on the JSON kinds it accepts, and keeps the first that decodes."
                }
                .to_owned()],
                &[],
            ),
            annotations: self.annotations(def),
            header: format!(
                "public sealed interface {name} permits {} {{",
                permits.join(", ")
            ),
            body,
            footer: "}".into(),
        };
        Ok((file, plan.best_fit))
    }

    fn shape_expr(&self, shape: &ObjectShape) -> String {
        let names = |names: &mut dyn Iterator<Item = &String>| {
            let names: Vec<_> = names.map(|n| self.lit(n)).collect();
            format!("new String[] {{{}}}", names.join(", "))
        };
        let known = match &shape.known {
            KnownKeys::All => "null".to_owned(),
            KnownKeys::Only(keys) => names(&mut keys.iter()),
        };
        format!(
            "new GeirsJson.Shape({}, {known})",
            names(&mut shape.required.iter())
        )
    }
}
