//! `serde_json::Value` → typed model, with diagnostics and pointers.

use std::collections::HashSet;

use geirs_core::diag::codes;
use geirs_core::{Diagnostic, Diagnostics};
use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::model::*;
use crate::pointer::{RefError, child, lookup, parse_ref};

/// Schema keywords the IR uses.
const SCHEMA_SUPPORTED: &[&str] = &[
    "$ref",
    "type",
    "nullable",
    "format",
    "enum",
    "const",
    "properties",
    "required",
    "additionalProperties",
    "patternProperties",
    "unevaluatedProperties",
    "propertyNames",
    "items",
    "prefixItems",
    "oneOf",
    "anyOf",
    "allOf",
    "discriminator",
    "title",
    "description",
    "default",
    "example",
    "examples",
    "deprecated",
    "readOnly",
    "writeOnly",
    "minimum",
    "exclusiveMinimum",
    "maximum",
    "exclusiveMaximum",
    "multipleOf",
    "minLength",
    "maxLength",
    "pattern",
    "minItems",
    "maxItems",
    "uniqueItems",
    "minProperties",
    "maxProperties",
    "contentEncoding",
    "contentMediaType",
    "contentSchema",
];

/// Keywords that only validate or document a value in ways the IR does not
/// carry: accepted and ignored (they do not change the type a client uses).
const SCHEMA_IGNORED: &[&str] = &[
    "contains",
    "minContains",
    "maxContains",
    "dependentRequired",
    "xml",
    "externalDocs",
    "$comment",
    "$anchor",
    "$schema",
    "$defs",
    "definitions",
    "$vocabulary",
];

/// Keywords that only narrow the valid values; see [`Parser::narrowing_keywords`].
const SCHEMA_NARROWING: &[&str] = &[
    "not",
    "if",
    "then",
    "else",
    "dependentSchemas",
    "unevaluatedItems",
];

/// Keywords that change the shape of a value in ways the IR cannot express.
const SCHEMA_UNSUPPORTED: &[&str] = &[
    "additionalItems",
    "$id",
    "$dynamicRef",
    "$dynamicAnchor",
    "$recursiveRef",
    "$recursiveAnchor",
];

pub(crate) struct Parser<'a> {
    pub root: &'a Value,
    pub version: SpecVersion,
    /// `$ref` sites the bundler already reported.
    pub reported: &'a HashSet<String>,
    pub diags: &'a mut Diagnostics,
}

type Obj = Map<String, Value>;

impl<'a> Parser<'a> {
    fn invalid(&mut self, ptr: &str, msg: impl Into<String>) {
        self.diags.emit(codes::E_SPEC_INVALID, ptr, msg);
    }

    fn object(&mut self, v: &'a Value, ptr: &str, what: &str) -> Option<&'a Obj> {
        match v {
            Value::Object(m) => Some(m),
            _ => {
                self.invalid(ptr, format!("{what} must be an object"));
                None
            }
        }
    }

    fn string(&mut self, m: &Obj, key: &str, ptr: &str) -> Option<String> {
        match m.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => {
                self.invalid(&child(ptr, key), format!("`{key}` must be a string"));
                None
            }
        }
    }

    fn boolean(&mut self, m: &Obj, key: &str, ptr: &str) -> bool {
        match m.get(key) {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                self.invalid(&child(ptr, key), format!("`{key}` must be a boolean"));
                false
            }
        }
    }

    fn opt_boolean(&mut self, m: &Obj, key: &str, ptr: &str) -> Option<bool> {
        m.get(key)?;
        Some(self.boolean(m, key, ptr))
    }

    fn string_list(&mut self, m: &Obj, key: &str, ptr: &str) -> Vec<String> {
        match m.get(key) {
            None => Vec::new(),
            Some(Value::Array(a)) => a
                .iter()
                .enumerate()
                .filter_map(|(i, v)| match v {
                    Value::String(s) => Some(s.clone()),
                    _ => {
                        self.invalid(
                            &child(&child(ptr, key), &i.to_string()),
                            "expected a string",
                        );
                        None
                    }
                })
                .collect(),
            Some(_) => {
                self.invalid(
                    &child(ptr, key),
                    format!("`{key}` must be an array of strings"),
                );
                Vec::new()
            }
        }
    }

    fn check_keys(&mut self, m: &Obj, ptr: &str, known: &[&str], what: &str) {
        for k in m.keys() {
            if k.starts_with("x-") || known.contains(&k.as_str()) {
                continue;
            }
            match k.as_str() {
                "callbacks" | "links" | "webhooks" | "pathItems" => self.diags.emit(
                    codes::W_SPEC_IGNORED,
                    &child(ptr, k),
                    format!("`{k}` has no effect on generated clients and is ignored"),
                ),
                _ => self.diags.emit(
                    codes::W_SPEC_UNKNOWN_FIELD,
                    &child(ptr, k),
                    format!("unknown field `{k}` in {what}; ignored"),
                ),
            }
        }
    }

    fn extensions(m: &Obj) -> IndexMap<String, Value> {
        m.iter()
            .filter(|(k, _)| k.starts_with("x-"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// Follows non-schema `$ref`s until a definition is reached.
    pub fn deref(&mut self, v: &'a Value, ptr: &str) -> Option<(&'a Value, String)> {
        let mut cur = v;
        let mut cur_ptr = ptr.to_owned();
        let mut seen = HashSet::new();
        loop {
            let Some(r) = cur.get("$ref") else {
                return Some((cur, cur_ptr));
            };
            let Some(r) = r.as_str() else {
                self.invalid(&child(&cur_ptr, "$ref"), "`$ref` must be a string");
                return None;
            };
            let target = match parse_ref(r) {
                Ok(t) => t,
                Err(e) => {
                    self.ref_error(&cur_ptr, r, e);
                    return None;
                }
            };
            if !seen.insert(target.clone()) {
                self.diags.emit(
                    codes::E_REF_CYCLE,
                    &cur_ptr,
                    format!("`$ref` chain through `{r}` loops"),
                );
                return None;
            }
            match lookup(self.root, &target) {
                Some(t) => {
                    cur = t;
                    cur_ptr = target;
                }
                None => {
                    self.diags.emit(
                        codes::E_REF_NOT_FOUND,
                        &cur_ptr,
                        format!("`$ref` target `{r}` does not exist"),
                    );
                    return None;
                }
            }
        }
    }

    pub fn ref_error(&mut self, ptr: &str, r: &str, e: RefError) {
        match e {
            RefError::External(_) | RefError::Invalid(_) if self.reported.contains(ptr) => {}
            RefError::External(_) => self.diags.push(
                Diagnostic::new(
                    codes::E_REF_OUTSIDE_SPEC,
                    Some(ptr),
                    format!("external `$ref` `{r}` cannot be followed"),
                )
                .with_hint(crate::EXTERNAL_HINT),
            ),
            RefError::Invalid(msg) => self.diags.emit(codes::E_REF_INVALID, ptr, msg),
        }
    }

    // -----------------------------------------------------------------------
    // Document structure
    // -----------------------------------------------------------------------

    pub fn info(&mut self, root: &'a Obj) -> Info {
        let ptr = "#/info";
        let Some(v) = root.get("info") else {
            self.invalid("#", "missing `info`");
            return Info::default();
        };
        let Some(m) = self.object(v, ptr, "`info`") else {
            return Info::default();
        };
        let title = self.string(m, "title", ptr).unwrap_or_default();
        let version = self.string(m, "version", ptr).unwrap_or_default();
        Info {
            title,
            version,
            summary: self.string(m, "summary", ptr),
            description: self.string(m, "description", ptr),
        }
    }

    pub fn servers(&mut self, m: &'a Obj, ptr: &str) -> Vec<Server> {
        let Some(v) = m.get("servers") else {
            return Vec::new();
        };
        let ptr = child(ptr, "servers");
        let Some(list) = v.as_array() else {
            self.invalid(&ptr, "`servers` must be an array");
            return Vec::new();
        };
        let mut out = Vec::new();
        for (i, s) in list.iter().enumerate() {
            let sp = child(&ptr, &i.to_string());
            let Some(sm) = self.object(s, &sp, "a server") else {
                continue;
            };
            let Some(url) = self.string(sm, "url", &sp) else {
                self.invalid(&sp, "server without `url`");
                continue;
            };
            let mut variables = IndexMap::new();
            if let Some(vars) = sm.get("variables").and_then(Value::as_object) {
                for (name, var) in vars {
                    let vp = child(&child(&sp, "variables"), name);
                    let Some(vm) = self.object(var, &vp, "a server variable") else {
                        continue;
                    };
                    variables.insert(
                        name.clone(),
                        ServerVariable {
                            default: self.string(vm, "default", &vp).unwrap_or_default(),
                            values: self.string_list(vm, "enum", &vp),
                            description: self.string(vm, "description", &vp),
                        },
                    );
                }
            }
            out.push(Server {
                url,
                description: self.string(sm, "description", &sp),
                variables,
            });
        }
        out
    }

    pub fn tags(&mut self, root: &'a Obj) -> Vec<Tag> {
        let Some(Value::Array(list)) = root.get("tags") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (i, t) in list.iter().enumerate() {
            let tp = child("#/tags", &i.to_string());
            let Some(tm) = self.object(t, &tp, "a tag") else {
                continue;
            };
            if let Some(name) = self.string(tm, "name", &tp) {
                out.push(Tag {
                    name,
                    description: self.string(tm, "description", &tp),
                });
            }
        }
        out
    }

    pub fn security_requirements(&mut self, v: &'a Value, ptr: &str) -> Vec<SecurityRequirement> {
        let Some(list) = v.as_array() else {
            self.invalid(ptr, "`security` must be an array");
            return Vec::new();
        };
        let mut out = Vec::new();
        for (i, req) in list.iter().enumerate() {
            let rp = child(ptr, &i.to_string());
            let Some(rm) = self.object(req, &rp, "a security requirement") else {
                continue;
            };
            let mut schemes = IndexMap::new();
            for name in rm.keys() {
                let scopes = self.string_list(rm, name, &rp);
                schemes.insert(name.clone(), scopes);
            }
            out.push(SecurityRequirement {
                pointer: rp,
                schemes,
            });
        }
        out
    }

    pub fn components(&mut self, root: &'a Obj) -> Components {
        let ptr = "#/components";
        let Some(v) = root.get("components") else {
            return Components::default();
        };
        let Some(m) = self.object(v, ptr, "`components`") else {
            return Components::default();
        };
        self.check_keys(
            m,
            ptr,
            &[
                "schemas",
                "responses",
                "parameters",
                "examples",
                "requestBodies",
                "headers",
                "securitySchemes",
            ],
            "`components`",
        );
        let mut out = Components::default();
        if let Some(s) = m.get("schemas") {
            let sp = child(ptr, "schemas");
            if let Some(sm) = self.object(s, &sp, "`components.schemas`") {
                for (name, schema) in sm {
                    let p = child(&sp, name);
                    out.schemas.insert(name.clone(), self.schema(schema, &p));
                }
            }
        }
        if let Some(s) = m.get("securitySchemes") {
            let sp = child(ptr, "securitySchemes");
            if let Some(sm) = self.object(s, &sp, "`components.securitySchemes`") {
                for (name, scheme) in sm {
                    let p = child(&sp, name);
                    if let Some(def) = self.security_scheme(scheme, &p) {
                        out.security_schemes.insert(name.clone(), def);
                    }
                }
            }
        }
        out
    }

    fn security_scheme(&mut self, v: &'a Value, ptr: &str) -> Option<SecuritySchemeDef> {
        let (v, ptr) = self.deref(v, ptr)?;
        let m = self.object(v, &ptr, "a security scheme")?;
        let Some(kind) = self.string(m, "type", &ptr) else {
            self.invalid(&ptr, "security scheme without `type`");
            return None;
        };
        let mut flows = IndexMap::new();
        if let Some(fm) = m.get("flows").and_then(Value::as_object) {
            for (flow, fv) in fm {
                let fp = child(&child(&ptr, "flows"), flow);
                let Some(f) = self.object(fv, &fp, "an OAuth flow") else {
                    continue;
                };
                let mut scopes = IndexMap::new();
                if let Some(sc) = f.get("scopes").and_then(Value::as_object) {
                    for (k, d) in sc {
                        scopes.insert(k.clone(), d.as_str().unwrap_or_default().to_owned());
                    }
                }
                flows.insert(
                    flow.clone(),
                    OAuthFlowDef {
                        authorization_url: self.string(f, "authorizationUrl", &fp),
                        token_url: self.string(f, "tokenUrl", &fp),
                        refresh_url: self.string(f, "refreshUrl", &fp),
                        scopes,
                    },
                );
            }
        }
        Some(SecuritySchemeDef {
            kind,
            description: self.string(m, "description", &ptr),
            name: self.string(m, "name", &ptr),
            location: self.string(m, "in", &ptr),
            scheme: self.string(m, "scheme", &ptr),
            bearer_format: self.string(m, "bearerFormat", &ptr),
            flows,
            open_id_connect_url: self.string(m, "openIdConnectUrl", &ptr),
            pointer: ptr,
        })
    }

    pub fn paths(&mut self, root: &'a Obj) -> IndexMap<String, PathItem> {
        let mut out = IndexMap::new();
        let Some(v) = root.get("paths") else {
            return out;
        };
        let Some(m) = self.object(v, "#/paths", "`paths`") else {
            return out;
        };
        for (path, item) in m {
            if path.starts_with("x-") {
                continue;
            }
            let p = child("#/paths", path);
            if !path.starts_with('/') {
                self.invalid(&p, format!("path `{path}` must start with `/`"));
            }
            if let Some(pi) = self.path_item(item, &p) {
                out.insert(path.clone(), pi);
            }
        }
        out
    }

    fn path_item(&mut self, v: &'a Value, ptr: &str) -> Option<PathItem> {
        let (v, ptr) = self.deref(v, ptr)?;
        let m = self.object(v, &ptr, "a path item")?;
        const METHODS: &[&str] = &[
            "get", "put", "post", "delete", "options", "head", "patch", "trace",
        ];
        let mut known: Vec<&str> = vec!["summary", "description", "servers", "parameters"];
        known.extend(METHODS);
        self.check_keys(m, &ptr, &known, "a path item");
        let parameters = self.parameters(m, &ptr);
        let mut operations = Vec::new();
        for (k, ov) in m {
            if METHODS.contains(&k.as_str()) {
                let op_ptr = child(&ptr, k);
                if let Some(op) = self.operation(ov, &op_ptr) {
                    operations.push((k.clone(), op));
                }
            }
        }
        Some(PathItem {
            summary: self.string(m, "summary", &ptr),
            description: self.string(m, "description", &ptr),
            servers: self.servers(m, &ptr),
            parameters,
            operations,
            pointer: ptr,
        })
    }

    fn parameters(&mut self, m: &'a Obj, ptr: &str) -> Vec<Parameter> {
        let Some(v) = m.get("parameters") else {
            return Vec::new();
        };
        let lp = child(ptr, "parameters");
        let Some(list) = v.as_array() else {
            self.invalid(&lp, "`parameters` must be an array");
            return Vec::new();
        };
        list.iter()
            .enumerate()
            .filter_map(|(i, p)| self.parameter(p, &child(&lp, &i.to_string())))
            .collect()
    }

    fn parameter(&mut self, v: &'a Value, ptr: &str) -> Option<Parameter> {
        let (v, ptr) = self.deref(v, ptr)?;
        let m = self.object(v, &ptr, "a parameter")?;
        self.check_keys(
            m,
            &ptr,
            &[
                "name",
                "in",
                "description",
                "required",
                "deprecated",
                "allowEmptyValue",
                "style",
                "explode",
                "allowReserved",
                "schema",
                "example",
                "examples",
                "content",
            ],
            "a parameter",
        );
        let Some(name) = self.string(m, "name", &ptr) else {
            self.invalid(&ptr, "parameter without `name`");
            return None;
        };
        let Some(location) = self.string(m, "in", &ptr) else {
            self.invalid(&ptr, "parameter without `in`");
            return None;
        };
        if !matches!(location.as_str(), "path" | "query" | "header" | "cookie") {
            self.invalid(
                &child(&ptr, "in"),
                format!(
                    "parameter location `{location}` is not one of path, query, header, cookie"
                ),
            );
            return None;
        }
        let schema = m
            .get("schema")
            .map(|s| self.schema(s, &child(&ptr, "schema")));
        let mut examples = Vec::new();
        if let Some(e) = m.get("example") {
            examples.push(e.clone());
        }
        examples.extend(self.examples_map(m, &ptr));
        Some(Parameter {
            name,
            location,
            required: self.boolean(m, "required", &ptr),
            deprecated: self.boolean(m, "deprecated", &ptr),
            style: self.string(m, "style", &ptr),
            explode: self.opt_boolean(m, "explode", &ptr),
            allow_reserved: self.boolean(m, "allowReserved", &ptr),
            schema,
            has_content: m.contains_key("content"),
            description: self.string(m, "description", &ptr),
            examples,
            extensions: Self::extensions(m),
            pointer: ptr,
        })
    }

    /// Values of an `examples` map (Example objects, possibly `$ref`s).
    fn examples_map(&mut self, m: &'a Obj, ptr: &str) -> Vec<Value> {
        let Some(Value::Object(ex)) = m.get("examples") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (name, e) in ex {
            let ep = child(&child(ptr, "examples"), name);
            let Some((e, ep)) = self.deref(e, &ep) else {
                continue;
            };
            if let Some(val) = e.get("value") {
                out.push(val.clone());
            } else if e.get("externalValue").is_some() {
                self.diags.emit(
                    codes::W_SPEC_IGNORED,
                    &ep,
                    "`externalValue` examples are not loaded; ignored",
                );
            }
        }
        out
    }

    fn operation(&mut self, v: &'a Value, ptr: &str) -> Option<Operation> {
        let m = self.object(v, ptr, "an operation")?;
        self.check_keys(
            m,
            ptr,
            &[
                "tags",
                "summary",
                "description",
                "externalDocs",
                "operationId",
                "parameters",
                "requestBody",
                "responses",
                "deprecated",
                "security",
                "servers",
            ],
            "an operation",
        );
        let parameters = self.parameters(m, ptr);
        let request_body = match m.get("requestBody") {
            Some(b) => self.request_body(b, &child(ptr, "requestBody")),
            None => None,
        };
        let mut responses = IndexMap::new();
        match m.get("responses") {
            Some(Value::Object(rm)) => {
                for (status, r) in rm {
                    if status.starts_with("x-") {
                        continue;
                    }
                    let rp = child(&child(ptr, "responses"), status);
                    if let Some(resp) = self.response(r, &rp) {
                        responses.insert(status.clone(), resp);
                    }
                }
            }
            Some(_) => self.invalid(&child(ptr, "responses"), "`responses` must be an object"),
            None => self.invalid(ptr, "operation without `responses`"),
        }
        let security = m
            .get("security")
            .map(|s| self.security_requirements(s, &child(ptr, "security")));
        Some(Operation {
            operation_id: self.string(m, "operationId", ptr),
            summary: self.string(m, "summary", ptr),
            description: self.string(m, "description", ptr),
            tags: self.string_list(m, "tags", ptr),
            parameters,
            request_body,
            responses,
            security,
            servers: self.servers(m, ptr),
            deprecated: self.boolean(m, "deprecated", ptr),
            extensions: Self::extensions(m),
            pointer: ptr.to_owned(),
        })
    }

    fn request_body(&mut self, v: &'a Value, ptr: &str) -> Option<RequestBody> {
        let (v, ptr) = self.deref(v, ptr)?;
        let m = self.object(v, &ptr, "a request body")?;
        self.check_keys(
            m,
            &ptr,
            &["description", "content", "required"],
            "a request body",
        );
        Some(RequestBody {
            description: self.string(m, "description", &ptr),
            required: self.boolean(m, "required", &ptr),
            content: self.content(m, &ptr),
            pointer: ptr,
        })
    }

    fn content(&mut self, m: &'a Obj, ptr: &str) -> IndexMap<String, MediaType> {
        let mut out = IndexMap::new();
        let Some(v) = m.get("content") else {
            return out;
        };
        let cp = child(ptr, "content");
        let Some(cm) = self.object(v, &cp, "`content`") else {
            return out;
        };
        for (ct, mt) in cm {
            let mp = child(&cp, ct);
            let Some(mm) = self.object(mt, &mp, "a media type") else {
                continue;
            };
            self.check_keys(
                mm,
                &mp,
                &["schema", "itemSchema", "example", "examples", "encoding"],
                "a media type",
            );
            let schema = mm
                .get("schema")
                .map(|s| self.schema(s, &child(&mp, "schema")));
            let item_schema = mm
                .get("itemSchema")
                .map(|s| self.schema(s, &child(&mp, "itemSchema")));
            let mut examples = Vec::new();
            if let Some(e) = mm.get("example") {
                examples.push(e.clone());
            }
            examples.extend(self.examples_map(mm, &mp));
            let mut encoding = IndexMap::new();
            if let Some(Value::Object(em)) = mm.get("encoding") {
                for (part, e) in em {
                    encoding.insert(
                        part.clone(),
                        e.get("contentType")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    );
                }
            }
            out.insert(
                ct.clone(),
                MediaType {
                    pointer: mp,
                    schema,
                    item_schema,
                    examples,
                    encoding,
                },
            );
        }
        out
    }

    fn response(&mut self, v: &'a Value, ptr: &str) -> Option<Response> {
        let (v, ptr) = self.deref(v, ptr)?;
        let m = self.object(v, &ptr, "a response")?;
        self.check_keys(
            m,
            &ptr,
            &["description", "headers", "content"],
            "a response",
        );
        let mut headers = IndexMap::new();
        if let Some(Value::Object(hm)) = m.get("headers") {
            for (name, h) in hm {
                let hp = child(&child(&ptr, "headers"), name);
                let Some((h, hp)) = self.deref(h, &hp) else {
                    continue;
                };
                let Some(hobj) = self.object(h, &hp, "a header") else {
                    continue;
                };
                headers.insert(
                    name.clone(),
                    Header {
                        description: self.string(hobj, "description", &hp),
                        required: self.boolean(hobj, "required", &hp),
                        schema: hobj
                            .get("schema")
                            .map(|s| self.schema(s, &child(&hp, "schema"))),
                        pointer: hp,
                    },
                );
            }
        }
        Some(Response {
            description: self.string(m, "description", &ptr),
            content: self.content(m, &ptr),
            headers,
            pointer: ptr,
        })
    }

    // -----------------------------------------------------------------------
    // Schemas
    // -----------------------------------------------------------------------

    /// Parses a schema. Never fails: problems become diagnostics and the
    /// offending keyword is left out.
    pub fn schema(&mut self, v: &'a Value, ptr: &str) -> Schema {
        let mut s = Schema {
            pointer: ptr.to_owned(),
            ..Schema::default()
        };
        let m = match v {
            Value::Bool(b) => {
                if self.version == SpecVersion::V3_0 {
                    self.invalid(ptr, "boolean schemas need OpenAPI 3.1");
                }
                s.boolean = Some(*b);
                return s;
            }
            Value::Object(m) => m,
            _ => {
                self.invalid(ptr, "a schema must be an object");
                return s;
            }
        };
        for k in m.keys() {
            if k.starts_with("x-")
                || SCHEMA_SUPPORTED.contains(&k.as_str())
                || SCHEMA_NARROWING.contains(&k.as_str())
            {
                continue;
            }
            if SCHEMA_UNSUPPORTED.contains(&k.as_str()) {
                s.unsupported.push(k.clone());
            } else if !SCHEMA_IGNORED.contains(&k.as_str()) {
                self.diags.emit(
                    codes::W_SCHEMA_UNKNOWN_KEYWORD,
                    &child(ptr, k),
                    format!("unknown schema keyword `{k}`; ignored"),
                );
            }
        }
        s.reference = self.string(m, "$ref", ptr);
        match m.get("type") {
            None => {}
            Some(Value::String(t)) => self.push_type(&mut s, t, &child(ptr, "type")),
            Some(Value::Array(ts)) => {
                for (i, t) in ts.iter().enumerate() {
                    match t.as_str() {
                        Some(t) => {
                            self.push_type(&mut s, t, &child(&child(ptr, "type"), &i.to_string()))
                        }
                        None => self.invalid(&child(ptr, "type"), "`type` entries must be strings"),
                    }
                }
            }
            Some(_) => self.invalid(&child(ptr, "type"), "`type` must be a string or an array"),
        }
        s.nullable = self.boolean(m, "nullable", ptr);
        s.format = self.string(m, "format", ptr);
        match m.get("enum") {
            None => {}
            Some(Value::Array(a)) => s.enum_values = Some(a.clone()),
            Some(_) => self.invalid(&child(ptr, "enum"), "`enum` must be an array"),
        }
        s.const_value = m.get("const").cloned();
        if let Some(pv) = m.get("properties") {
            let pp = child(ptr, "properties");
            if let Some(pm) = self.object(pv, &pp, "`properties`") {
                for (name, ps) in pm {
                    let sp = child(&pp, name);
                    let parsed = self.schema(ps, &sp);
                    s.properties.insert(name.clone(), parsed);
                }
            }
        }
        s.required = self.string_list(m, "required", ptr);
        Self::narrowing_keywords(m, &mut s);
        match m.get("additionalProperties") {
            None => {}
            Some(Value::Bool(b)) => s.additional_properties = Some(AdditionalProperties::Bool(*b)),
            Some(ap) => {
                s.additional_properties = Some(AdditionalProperties::Schema(Box::new(
                    self.schema(ap, &child(ptr, "additionalProperties")),
                )));
            }
        }
        if let Some(pv) = m.get("patternProperties") {
            let pp = child(ptr, "patternProperties");
            if let Some(pm) = self.object(pv, &pp, "`patternProperties`") {
                for (pattern, ps) in pm {
                    let parsed = self.schema(ps, &child(&pp, pattern));
                    s.pattern_properties.insert(pattern.clone(), parsed);
                }
            }
        }
        match m.get("unevaluatedProperties") {
            None => {}
            Some(Value::Bool(b)) => s.unevaluated_properties = Some(AdditionalProperties::Bool(*b)),
            Some(up) => {
                s.unevaluated_properties = Some(AdditionalProperties::Schema(Box::new(
                    self.schema(up, &child(ptr, "unevaluatedProperties")),
                )));
            }
        }
        if let Some(pn) = m.get("propertyNames") {
            s.property_names = Some(Box::new(self.schema(pn, &child(ptr, "propertyNames"))));
        }
        if let Some(it) = m.get("items") {
            if it.is_array() {
                s.unsupported.push("items (array form)".to_owned());
            } else {
                s.items = Some(Box::new(self.schema(it, &child(ptr, "items"))));
            }
        }
        s.prefix_items = self.schema_list(m, "prefixItems", ptr);
        s.one_of = self.schema_list(m, "oneOf", ptr);
        s.any_of = self.schema_list(m, "anyOf", ptr);
        s.all_of = self.schema_list(m, "allOf", ptr);
        if let Some(d) = m.get("discriminator") {
            let dp = child(ptr, "discriminator");
            if let Some(dm) = self.object(d, &dp, "`discriminator`") {
                match self.string(dm, "propertyName", &dp) {
                    Some(property_name) => {
                        let mut mapping = IndexMap::new();
                        if let Some(Value::Object(mm)) = dm.get("mapping") {
                            for (k, v) in mm {
                                match v.as_str() {
                                    Some(r) => {
                                        mapping.insert(k.clone(), r.to_owned());
                                    }
                                    None => self.invalid(
                                        &child(&child(&dp, "mapping"), k),
                                        "mapping values must be strings",
                                    ),
                                }
                            }
                        }
                        s.discriminator = Some(Discriminator {
                            pointer: dp,
                            property_name,
                            mapping,
                        });
                    }
                    None => self.invalid(&dp, "`discriminator` without `propertyName`"),
                }
            }
        }
        s.title = self.string(m, "title", ptr);
        s.description = self.string(m, "description", ptr);
        s.default = m.get("default").cloned();
        if let Some(e) = m.get("example") {
            s.examples.push(e.clone());
        }
        match m.get("examples") {
            None => {}
            Some(Value::Array(a)) => s.examples.extend(a.iter().cloned()),
            Some(_) => self.invalid(
                &child(ptr, "examples"),
                "schema `examples` must be an array",
            ),
        }
        s.deprecated = self.boolean(m, "deprecated", ptr);
        s.read_only = self.boolean(m, "readOnly", ptr);
        s.write_only = self.boolean(m, "writeOnly", ptr);
        s.minimum = m.get("minimum").and_then(Value::as_f64).or_else(|| {
            // 3.1 numeric exclusiveMinimum: `> -1` on integers is `>= 0`.
            m.get("exclusiveMinimum")
                .and_then(Value::as_f64)
                .map(|x| x + 1.0)
        });
        s.constraints = self.constraints(m, ptr);
        s.content_encoding = self.string(m, "contentEncoding", ptr);
        s.content_media_type = self.string(m, "contentMediaType", ptr);
        if let Some(cs) = m.get("contentSchema") {
            s.content_schema = Some(Box::new(self.schema(cs, &child(ptr, "contentSchema"))));
        }
        s.extensions = Self::extensions(m);
        s
    }

    /// `not`, `if`/`then`/`else` and `dependentSchemas` only remove values,
    /// unless a branch adds a property the schema does not list: the client
    /// would lose it. `s.properties` must already be parsed.
    fn narrowing_keywords(m: &Obj, s: &mut Schema) {
        match m.get("not") {
            None | Some(Value::Bool(false)) => {}
            Some(Value::Bool(true)) => s.not_everything = true,
            Some(Value::Object(o)) if o.is_empty() => s.not_everything = true,
            Some(_) => s.narrowing.push("not".to_owned()),
        }
        match m.get("unevaluatedItems") {
            None | Some(Value::Bool(true)) => {}
            Some(Value::Bool(false)) => s.narrowing.push("unevaluatedItems".to_owned()),
            Some(_) => s.unsupported.push("unevaluatedItems".to_owned()),
        }
        let conditional = |s: &mut Schema, keyword: &str, branches: Vec<(&str, &Value)>| {
            let mut added = Vec::new();
            for (name, branch) in branches {
                let mut props = Vec::new();
                Self::added_properties(branch, &s.properties, &mut props);
                for p in props {
                    added.push((name.to_owned(), p));
                }
            }
            if added.is_empty() {
                s.narrowing.push(keyword.to_owned());
                return;
            }
            s.unsupported.push(keyword.to_owned());
            for (branch, prop) in added {
                s.unsupported_notes.push(if prop == "$ref" {
                    format!("`{branch}` uses a `$ref`, whose properties the client would lose")
                } else {
                    format!("`{branch}` adds property `{prop}`, which the client would lose")
                });
            }
        };
        if m.contains_key("if") || m.contains_key("then") || m.contains_key("else") {
            let branches = ["then", "else"]
                .into_iter()
                .filter_map(|k| m.get(k).map(|v| (k, v)))
                .collect();
            conditional(s, "if", branches);
        }
        if let Some(Value::Object(dep)) = m.get("dependentSchemas") {
            let branches = dep.iter().map(|(k, v)| (k.as_str(), v)).collect();
            conditional(s, "dependentSchemas", branches);
        }
    }

    /// Property names a conditional branch defines that `base` does not.
    /// A `$ref` branch counts as adding `(a $ref)`: it cannot be inspected.
    fn added_properties(branch: &Value, base: &IndexMap<String, Schema>, out: &mut Vec<String>) {
        let Value::Object(b) = branch else { return };
        if b.contains_key("$ref") {
            out.push("$ref".to_owned());
        }
        if let Some(Value::Object(props)) = b.get("properties") {
            out.extend(props.keys().filter(|k| !base.contains_key(*k)).cloned());
        }
        for k in ["allOf", "anyOf", "oneOf"] {
            if let Some(Value::Array(a)) = b.get(k) {
                for v in a {
                    Self::added_properties(v, base, out);
                }
            }
        }
        for k in ["then", "else"] {
            if let Some(v) = b.get(k) {
                Self::added_properties(v, base, out);
            }
        }
        if let Some(Value::Object(dep)) = b.get("dependentSchemas") {
            for v in dep.values() {
                Self::added_properties(v, base, out);
            }
        }
    }

    fn number(&mut self, m: &Obj, key: &str, ptr: &str) -> Option<serde_json::Number> {
        match m.get(key)? {
            Value::Number(n) => Some(n.clone()),
            _ => {
                self.invalid(&child(ptr, key), format!("`{key}` must be a number"));
                None
            }
        }
    }

    fn count(&mut self, m: &Obj, key: &str, ptr: &str) -> Option<u64> {
        match m.get(key)? {
            Value::Number(n) if n.as_u64().is_some() => n.as_u64(),
            _ => {
                self.invalid(
                    &child(ptr, key),
                    format!("`{key}` must be a non-negative integer"),
                );
                None
            }
        }
    }

    fn constraints(&mut self, m: &Obj, ptr: &str) -> SchemaConstraints {
        let exclusive = |p: &mut Self, key: &str| match m.get(key) {
            None => None,
            Some(v @ (Value::Number(_) | Value::Bool(_))) => Some(v.clone()),
            Some(_) => {
                p.invalid(
                    &child(ptr, key),
                    format!("`{key}` must be a number or a boolean"),
                );
                None
            }
        };
        SchemaConstraints {
            minimum: self.number(m, "minimum", ptr),
            maximum: self.number(m, "maximum", ptr),
            exclusive_minimum: exclusive(self, "exclusiveMinimum"),
            exclusive_maximum: exclusive(self, "exclusiveMaximum"),
            multiple_of: self.number(m, "multipleOf", ptr),
            min_length: self.count(m, "minLength", ptr),
            max_length: self.count(m, "maxLength", ptr),
            pattern: self.string(m, "pattern", ptr),
            min_items: self.count(m, "minItems", ptr),
            max_items: self.count(m, "maxItems", ptr),
            unique_items: self.boolean(m, "uniqueItems", ptr),
            min_properties: self.count(m, "minProperties", ptr),
            max_properties: self.count(m, "maxProperties", ptr),
        }
    }

    fn push_type(&mut self, s: &mut Schema, t: &str, ptr: &str) {
        match SchemaType::parse(t) {
            Some(t) if !s.types.contains(&t) => s.types.push(t),
            Some(_) => {}
            None => self.invalid(ptr, format!("unknown type `{t}`")),
        }
    }

    fn schema_list(&mut self, m: &'a Obj, key: &str, ptr: &str) -> Option<Vec<Schema>> {
        let v = m.get(key)?;
        let lp = child(ptr, key);
        let Some(list) = v.as_array() else {
            self.invalid(&lp, format!("`{key}` must be an array"));
            return None;
        };
        if list.is_empty() {
            self.invalid(&lp, format!("`{key}` must not be empty"));
            return None;
        }
        Some(
            list.iter()
                .enumerate()
                .map(|(i, s)| self.schema(s, &child(&lp, &i.to_string())))
                .collect(),
        )
    }
}
