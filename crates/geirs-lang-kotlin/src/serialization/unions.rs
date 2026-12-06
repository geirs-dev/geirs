//! Tagged and untagged unions as sealed interfaces with a hand-written
//! `Serializer` working on `JsonElement`s.
//!
//! | Style | Decoding | Encoding |
//! |---|---|---|
//! | internal `{tag}` | read the tag from the object, decode the payload from the object *without* the tag | the payload's object with the tag added |
//! | external | a bare string is a unit variant; an object has exactly one key, the tag | `{"tag": payload}` / `"tag"` |
//! | adjacent | read the tag, decode `content` | `{tag, content}` |
//! | untagged | every variant scored by the object's keys its matching shapes know, then tried from the highest score down, equal ones in order; in order when at most one variant can be an object | the payload encodes itself |
//!
//! Open unions keep the whole JSON in `Unknown(tag, raw)` and write it back
//! unchanged; a known tag with a bad payload is an error. Variant classes
//! are nested in the interface, so a payload type with a variant's name is
//! qualified with the package.

use geirs_core::{KnownKeys, ObjectShape, TagStyle, TypeDef, TypeKind, TypeRef, VariantPayload};
use geirs_plugin::Result;
use geirs_plugin::untagged::PlanOptions;

use super::{BlockView, Gen, docs, unique_name};

/// One variant, prepared.
struct V {
    class: String,
    tag: String,
    /// `(Kotlin type, serializer expression)` of the payload.
    payload: Option<(String, String)>,
}

impl Gen<'_> {
    fn payload_ref(p: &VariantPayload) -> Option<TypeRef> {
        match p {
            VariantPayload::Unit => None,
            VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                Some(TypeRef::Named { id: id.clone() })
            }
            VariantPayload::Value { ty } => Some(ty.clone()),
        }
    }

    pub(super) fn descriptor_line(&self, name: &str) -> String {
        format!(
            "        override val descriptor: SerialDescriptor = SerialDescriptor({}, JsonElement.serializer().descriptor)",
            self.lit(&format!("{}.{name}", self.pkg.replace('`', "")))
        )
    }

    pub(super) fn union_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::TaggedUnion(u) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.name(def);
        let vis = self.vis;
        let ivis = self.ivis;
        let lname = self.lit(&name);
        let mut taken: Vec<String> = Vec::new();
        for v in &u.variants {
            let class = self.variant(&name, &v.name);
            if taken.contains(&class) {
                self.collision(&def.source, "union variants", &class);
            }
            taken.push(class);
        }
        let unknown = unique_name("Unknown", &taken);
        let mut scope = taken.clone();
        scope.push(unknown.clone());
        let mut variants: Vec<V> = Vec::new();
        let mut body: Vec<String> = Vec::new();
        for (v, class) in u.variants.iter().zip(&taken) {
            let payload = Self::payload_ref(&v.payload)
                .map(|ty| (self.ty_in(&ty, &scope), self.ser(&ty, &scope).to_string()));
            if !body.is_empty() {
                body.push(String::new());
            }
            body.extend(docs::comment("    ", &v.doc, &[]));
            match &payload {
                Some((ty, _)) => body.push(format!(
                    "    {ivis}data class {class}({vis}val value: {ty}) : {name}"
                )),
                None => body.push(format!("    {ivis}data object {class} : {name}")),
            }
            variants.push(V {
                class: class.clone(),
                tag: self.lit(&v.tag_value),
                payload,
            });
        }
        if u.open {
            if !body.is_empty() {
                body.push(String::new());
            }
            body.push(
                "    /** A tag this client does not know; the JSON is kept and encoded unchanged. */"
                    .into(),
            );
            body.push(format!(
                "    {ivis}data class {unknown}({vis}val tag: String, {vis}val raw: JsonElement) : {name}"
            ));
        }
        let fallback = |indent: &str, tag: &str| -> String {
            if u.open {
                format!("{indent}else -> {unknown}({tag}, element)")
            } else {
                format!(
                    "{indent}else -> throw SerializationException(\"unknown tag ${tag} for {name}\")"
                )
            }
        };

        let mut de: Vec<String> = Vec::new();
        let mut en: Vec<String> = Vec::new();
        let extra;
        match &u.style {
            TagStyle::Internal { tag } => {
                extra = format!(
                    "Tagged by the {} property, next to the variant's fields.",
                    docs::code(tag)
                );
                let key = self.lit(tag);
                de.push(format!(
                    "            val obj = jsonObject(element, {lname})"
                ));
                de.push(format!(
                    "            val tag = jsonTag(obj, {key}, {lname})"
                ));
                de.push("            return when (tag) {".into());
                for v in &variants {
                    match &v.payload {
                        None => de.push(format!("                {} -> {}", v.tag, v.class)),
                        Some((_, ser)) => de.push(format!(
                            "                {} -> {}(input.json.decodeFromJsonElement({ser}, JsonObject(obj - {key})))",
                            v.tag, v.class
                        )),
                    }
                }
                de.push(fallback("                ", "tag"));
                de.push("            }".into());
                for v in &variants {
                    match &v.payload {
                        None => en.push(format!(
                            "                is {} -> JsonObject(mapOf({key} to JsonPrimitive({})))",
                            v.class, v.tag
                        )),
                        Some((_, ser)) => en.push(format!(
                            "                is {} -> JsonObject(mapOf({key} to JsonPrimitive({})) + jsonObject(output.json.encodeToJsonElement({ser}, value.value), {lname}))",
                            v.class, v.tag
                        )),
                    }
                }
            }
            TagStyle::External => {
                extra = "Tagged by the single key of an object (a bare string for variants without data)."
                    .to_owned();
                de.push("            if (element is JsonPrimitive && element.isString) {".into());
                de.push("                return when (val tag = element.content) {".into());
                for v in &variants {
                    match &v.payload {
                        None => de.push(format!("                    {} -> {}", v.tag, v.class)),
                        Some(_) => de.push(format!(
                            "                    {} -> throw SerializationException(\"variant $tag of {name} needs a value\")",
                            v.tag
                        )),
                    }
                }
                de.push(fallback("                    ", "tag"));
                de.push("                }".into());
                de.push("            }".into());
                de.push(format!(
                    "            val obj = jsonObject(element, {lname})"
                ));
                de.push("            val entry = obj.entries.singleOrNull()".into());
                de.push(format!(
                    "                ?: throw SerializationException(\"expected an object with exactly one key for {name}\")"
                ));
                de.push("            return when (val tag = entry.key) {".into());
                for v in &variants {
                    match &v.payload {
                        None => de.push(format!("                {} -> {}", v.tag, v.class)),
                        Some((_, ser)) => de.push(format!(
                            "                {} -> {}(input.json.decodeFromJsonElement({ser}, entry.value))",
                            v.tag, v.class
                        )),
                    }
                }
                de.push(fallback("                ", "tag"));
                de.push("            }".into());
                for v in &variants {
                    match &v.payload {
                        None => en.push(format!(
                            "                is {} -> JsonPrimitive({})",
                            v.class, v.tag
                        )),
                        Some((_, ser)) => en.push(format!(
                            "                is {} -> JsonObject(mapOf({} to output.json.encodeToJsonElement({ser}, value.value)))",
                            v.class, v.tag
                        )),
                    }
                }
            }
            TagStyle::Adjacent { tag, content } => {
                extra = format!(
                    "Tagged by the {} property; the data is in {}.",
                    docs::code(tag),
                    docs::code(content)
                );
                let key = self.lit(tag);
                let ckey = self.lit(content);
                de.push(format!(
                    "            val obj = jsonObject(element, {lname})"
                ));
                de.push(format!(
                    "            val tag = jsonTag(obj, {key}, {lname})"
                ));
                de.push("            return when (tag) {".into());
                for v in &variants {
                    match &v.payload {
                        None => de.push(format!("                {} -> {}", v.tag, v.class)),
                        Some((_, ser)) => de.push(format!(
                            "                {} -> {}(input.json.decodeFromJsonElement({ser}, obj[{ckey}] ?: throw SerializationException(\"missing {} for {name}\")))",
                            v.tag,
                            v.class,
                            content.replace('"', "\\\"").replace('$', "\\$")
                        )),
                    }
                }
                de.push(fallback("                ", "tag"));
                de.push("            }".into());
                for v in &variants {
                    match &v.payload {
                        None => en.push(format!(
                            "                is {} -> JsonObject(mapOf({key} to JsonPrimitive({})))",
                            v.class, v.tag
                        )),
                        Some((_, ser)) => en.push(format!(
                            "                is {} -> JsonObject(mapOf({key} to JsonPrimitive({}), {ckey} to output.json.encodeToJsonElement({ser}, value.value)))",
                            v.class, v.tag
                        )),
                    }
                }
            }
        }
        if u.open {
            en.push(format!("                is {unknown} -> value.raw"));
        }

        body.push(String::new());
        body.push(format!(
            "    {ivis}object Serializer : KSerializer<{name}> {{"
        ));
        body.push(self.descriptor_line(&name));
        body.push(String::new());
        body.push(format!(
            "        override fun deserialize(decoder: Decoder): {name} {{"
        ));
        body.push(format!(
            "            val input = jsonDecoder(decoder, {lname})"
        ));
        body.push("            val element = input.decodeJsonElement()".into());
        body.extend(de);
        body.push("        }".into());
        body.push(String::new());
        body.push(format!(
            "        override fun serialize(encoder: Encoder, value: {name}) {{"
        ));
        body.push(format!(
            "            val output = jsonEncoder(encoder, {lname})"
        ));
        if variants.is_empty() && !u.open {
            body.push("            output.encodeJsonElement(JsonNull)".into());
        } else {
            body.push("            val element = when (value) {".into());
            body.extend(en);
            body.push("            }".into());
            body.push("            output.encodeJsonElement(element)".into());
        }
        body.push("        }".into());
        body.push("    }".into());

        let mut extras = vec![extra];
        if u.open {
            extras.push(format!(
                "Open: an unknown tag decodes to [{unknown}] and is encoded unchanged."
            ));
        }
        let mut head = self.doc("", def, &extras);
        head.push(format!("@Serializable(with = {name}.Serializer::class)"));
        if def.deprecated {
            head.push(self.deprecated(""));
        }
        self.render(&BlockView {
            head,
            header: vec![format!("{vis}sealed interface {name}")],
            body,
        })
    }

    /// A tuple: a `data class` with one property per position and a
    /// serializer over a `JsonArray` that checks the length.
    pub(super) fn tuple_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Tuple(t) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.name(def);
        let vis = self.vis;
        let ivis = self.ivis;
        let lname = self.lit(&name);
        let n = t.items.len();
        let mut props = Vec::new();
        let mut taken: Vec<String> = Vec::new();
        for item in &t.items {
            let prop = self.naming().field_name(&item.name);
            taken.push(prop.clone());
            let mut notes = Vec::new();
            if let Some(c) = docs::constraints_line(&item.constraints) {
                notes.push(c);
            }
            for line in docs::comment("", &item.doc, &notes) {
                props.push(format!("    {line}"));
            }
            props.push(format!(
                "    {vis}val {prop}: {},",
                self.ty_in(&item.ty, std::slice::from_ref(&name))
            ));
        }
        let mut body = Vec::new();
        body.push(format!(
            "    {ivis}object Serializer : KSerializer<{name}> {{"
        ));
        body.push(self.descriptor_line(&name));
        body.push(String::new());
        body.push(format!(
            "        override fun deserialize(decoder: Decoder): {name} {{"
        ));
        body.push(format!(
            "            val input = jsonDecoder(decoder, {lname})"
        ));
        body.push("            val element = input.decodeJsonElement()".into());
        body.push(format!(
            "            if (element !is JsonArray || element.size != {n}) {{"
        ));
        body.push(format!(
            "                throw SerializationException(\"{name} must be a JSON array of exactly {n} items\")"
        ));
        body.push("            }".into());
        body.push(format!("            return {name}("));
        for (i, item) in t.items.iter().enumerate() {
            body.push(format!(
                "                input.json.decodeFromJsonElement({}, element[{i}]),",
                self.ser(&item.ty, &[])
            ));
        }
        body.push("            )".into());
        body.push("        }".into());
        body.push(String::new());
        body.push(format!(
            "        override fun serialize(encoder: Encoder, value: {name}) {{"
        ));
        body.push(format!(
            "            val output = jsonEncoder(encoder, {lname})"
        ));
        body.push("            output.encodeJsonElement(".into());
        body.push("                JsonArray(".into());
        body.push("                    listOf(".into());
        for (item, prop) in t.items.iter().zip(&taken) {
            body.push(format!(
                "                        output.json.encodeToJsonElement({}, value.{prop}),",
                self.ser(&item.ty, &[])
            ));
        }
        body.push("                    ),".into());
        body.push("                ),".into());
        body.push("            )".into());
        body.push("        }".into());
        body.push("    }".into());
        let mut head = self.doc(
            "",
            def,
            &[format!(
                "A JSON array of exactly {n} items; any other length fails to decode."
            )],
        );
        head.push(format!("@Serializable(with = {name}.Serializer::class)"));
        if def.deprecated {
            head.push(self.deprecated(""));
        }
        let mut header = vec![format!("{vis}data class {name}(")];
        header.extend(props);
        header.push(")".to_owned());
        self.render(&BlockView { head, header, body })
    }

    /// The interface of an untagged union, and whether it decodes by best
    /// fit.
    pub(super) fn untagged_item(&self, def: &TypeDef) -> Result<(String, bool)> {
        let TypeKind::UntaggedUnion(u) = &def.kind else {
            return Ok((String::new(), false));
        };
        let name = self.name(def);
        let vis = self.vis;
        let ivis = self.ivis;
        let lname = self.lit(&name);
        let mut taken: Vec<String> = Vec::new();
        for v in &u.variants {
            let class = self.variant(&name, &v.name);
            if taken.contains(&class) {
                self.collision(&def.source, "union variants", &class);
            }
            taken.push(class);
        }
        let plan = self.cx.untagged_plan(u, &PlanOptions::default());
        let mut body = Vec::new();
        let mut cases = Vec::new();
        for (index, (v, class)) in u.variants.iter().zip(&taken).enumerate() {
            let ty = self.ty_in(&v.ty, &taken);
            let ser = self.ser(&v.ty, &taken);
            body.push(format!(
                "    {ivis}data class {class}({vis}val value: {ty}) : {name}"
            ));
            let shapes = plan
                .best_fit
                .then(|| self.shapes_expr(&plan.variants[index].shapes));
            cases.push((class.clone(), ser, shapes));
        }
        body.push(String::new());
        body.push(format!(
            "    {ivis}object Serializer : KSerializer<{name}> {{"
        ));
        body.push(self.descriptor_line(&name));
        body.push(String::new());
        body.push(format!(
            "        override fun deserialize(decoder: Decoder): {name} {{"
        ));
        body.push(format!(
            "            val input = jsonDecoder(decoder, {lname})"
        ));
        body.push("            val element = input.decodeJsonElement()".into());
        if plan.best_fit {
            body.push(format!(
                "            return decodeBestFit<{name}>(element, {lname}, listOf("
            ));
            for (class, ser, shapes) in &cases {
                body.push(format!(
                    "                BestFitAttempt({}) {{ {class}(input.decodeStrict({ser}, element)) }},",
                    shapes.as_deref().unwrap_or_default()
                ));
            }
            body.push("            ))".into());
        } else {
            for (class, ser, _) in &cases {
                body.push("            try {".into());
                body.push(format!(
                    "                return {class}(input.decodeStrict({ser}, element))"
                ));
                body.push("            } catch (e: IllegalArgumentException) {".into());
                body.push("                // not this variant: try the next one".into());
                body.push("            }".into());
            }
            body.push(format!(
                "            throw SerializationException(\"no variant of {name} matches the value\")"
            ));
        }
        body.push("        }".into());
        body.push(String::new());
        body.push(format!(
            "        override fun serialize(encoder: Encoder, value: {name}) {{"
        ));
        body.push("            when (value) {".into());
        for (class, ser, _) in &cases {
            body.push(format!(
                "                is {class} -> encoder.encodeSerializableValue({ser}, value.value)"
            ));
        }
        body.push("            }".into());
        body.push("        }".into());
        body.push("    }".into());
        let mut head = self.doc("", def, &[plan.doc().to_owned()]);
        head.push(format!("@Serializable(with = {name}.Serializer::class)"));
        if def.deprecated {
            head.push(self.deprecated(""));
        }
        let item = self.render(&BlockView {
            head,
            header: vec![format!("{vis}sealed interface {name}")],
            body,
        })?;
        Ok((item, plan.best_fit))
    }

    fn shapes_expr(&self, shapes: &[ObjectShape]) -> String {
        let set = |names: &mut dyn Iterator<Item = &String>| {
            let names: Vec<_> = names.map(|n| self.lit(n)).collect();
            if names.is_empty() {
                "emptySet()".to_owned()
            } else {
                format!("setOf({})", names.join(", "))
            }
        };
        let shapes: Vec<_> = shapes
            .iter()
            .map(|s| {
                let known = match &s.known {
                    KnownKeys::All => "null".to_owned(),
                    KnownKeys::Only(names) => set(&mut names.iter()),
                };
                format!("BestFitShape({}, {known})", set(&mut s.required.iter()))
            })
            .collect();
        if shapes.is_empty() {
            "emptyList()".to_owned()
        } else {
            format!("listOf({})", shapes.join(", "))
        }
    }
}
