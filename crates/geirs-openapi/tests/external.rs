//! `$ref`s to local files: bundling, naming, sandbox, diagnostics.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::path::{Path, PathBuf};

use geirs_openapi::{Document, LoadOutput, load_bytes, load_path};
use serde_json::{Value, json};

const HEAD: &str = "openapi: 3.1.0\ninfo: {title: t, version: '1'}\n";

/// Writes a fresh tree under the target tmp dir and returns its root.
fn tree(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("external-{name}"));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    root
}

fn load(root: &Path) -> LoadOutput {
    load_path(&root.join("openapi.yaml"))
}

fn codes(out: &LoadOutput) -> Vec<(String, Option<String>)> {
    out.diagnostics
        .iter()
        .map(|d| (d.code.clone(), d.location.clone()))
        .collect()
}

fn count(out: &LoadOutput, code: &str) -> usize {
    out.diagnostics.iter().filter(|d| d.code == code).count()
}

fn doc(out: LoadOutput) -> Document {
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    out.document.unwrap()
}

fn schemas(d: &Document) -> &serde_json::Map<String, Value> {
    d.raw["components"]["schemas"].as_object().unwrap()
}

fn root_with_schema(schema: &str) -> String {
    format!(
        "{HEAD}paths: {{}}\ncomponents:\n  schemas:\n    A:\n      type: object\n      properties:\n        p: {schema}\n"
    )
}

#[test]
fn chain_of_files_is_hoisted_and_rewritten() {
    let root = tree(
        "chain",
        &[
            ("openapi.yaml", &root_with_schema("{$ref: 'a/one.yaml'}")),
            (
                "a/one.yaml",
                "type: object\nproperties:\n  next: {$ref: '../b/two.yaml'}\n",
            ),
            (
                "b/two.yaml",
                "type: object\nproperties:\n  leaf: {$ref: 'three.json#/definitions/Leaf'}\n",
            ),
            (
                "b/three.json",
                r#"{"definitions": {"Leaf": {"type": "string"}}}"#,
            ),
        ],
    );
    let d = doc(load(&root));
    assert_eq!(
        schemas(&d).keys().collect::<Vec<_>>(),
        ["A", "one", "two", "Leaf"]
    );
    assert_eq!(
        d.raw["components"]["schemas"]["A"]["properties"]["p"],
        json!({"$ref": "#/components/schemas/one"})
    );
    assert_eq!(
        d.raw["components"]["schemas"]["one"]["properties"]["next"]["$ref"],
        "#/components/schemas/two"
    );
    assert_eq!(
        d.raw["components"]["schemas"]["two"]["properties"]["leaf"]["$ref"],
        "#/components/schemas/Leaf"
    );
    let files: Vec<_> = d.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(files, ["a/one.yaml", "b/three.json", "b/two.yaml"]);
    // The typed model sees the hoisted schemas.
    assert!(d.components.schemas.contains_key("Leaf"));
}

#[test]
fn cross_file_cycle_terminates_and_is_hoisted_once() {
    let root = tree(
        "cycle",
        &[
            ("openapi.yaml", &root_with_schema("{$ref: 'pet.yaml'}")),
            (
                "pet.yaml",
                "type: object\nproperties:\n  owner: {$ref: 'owner.yaml'}\n",
            ),
            (
                "owner.yaml",
                "type: object\nproperties:\n  pets:\n    type: array\n    items: {$ref: 'pet.yaml'}\n  boss: {$ref: 'openapi.yaml#/components/schemas/A'}\n",
            ),
        ],
    );
    let d = doc(load(&root));
    assert_eq!(
        schemas(&d).keys().collect::<Vec<_>>(),
        ["A", "pet", "owner"]
    );
    assert_eq!(
        d.raw["components"]["schemas"]["owner"]["properties"]["pets"]["items"]["$ref"],
        "#/components/schemas/pet"
    );
    // A ref back to the root file collapses to an internal pointer.
    assert_eq!(
        d.raw["components"]["schemas"]["owner"]["properties"]["boss"]["$ref"],
        "#/components/schemas/A"
    );
    // Only the root itself is not a loaded file.
    assert_eq!(d.files.len(), 2);
}

#[test]
fn names_are_reserved_then_prefixed_then_numbered() {
    let spec = format!(
        "{HEAD}paths: {{}}\ncomponents:\n  schemas:\n    Error: {{type: string}}\n    X:\n      type: object\n      properties:\n        a: {{$ref: 'x/a.yaml#/components/schemas/Error'}}\n        b: {{$ref: 'y/a.yaml#/components/schemas/Error'}}\n        c: {{$ref: 'x/a.yaml#/components/schemas/Error'}}\n"
    );
    let err = "components:\n  schemas:\n    Error: {type: integer}\n";
    let root = tree(
        "names",
        &[
            ("openapi.yaml", &spec),
            ("x/a.yaml", err),
            ("y/a.yaml", err),
        ],
    );
    let d = doc(load(&root));
    assert_eq!(
        schemas(&d).keys().collect::<Vec<_>>(),
        ["Error", "X", "a_Error", "Error2"]
    );
    let props = &d.raw["components"]["schemas"]["X"]["properties"];
    assert_eq!(props["a"]["$ref"], "#/components/schemas/a_Error");
    assert_eq!(props["b"]["$ref"], "#/components/schemas/Error2");
    // The same unit is one schema however often it is referenced.
    assert_eq!(props["c"]["$ref"], "#/components/schemas/a_Error");
    // The root's own schema is untouched.
    assert_eq!(d.raw["components"]["schemas"]["Error"]["type"], "string");
}

#[test]
fn units_defs_whole_file_and_deep_refs() {
    let spec = root_with_schema("{$ref: 'f.yaml#/Foo/properties/x'}")
        + "    B: {$ref: 'schema.yaml#/properties/name'}\n    C: {$ref: 'with%20space.yaml'}\n";
    let root = tree(
        "units",
        &[
            ("openapi.yaml", &spec),
            (
                "f.yaml",
                "Foo:\n  type: object\n  properties:\n    x: {type: string}\n",
            ),
            (
                "schema.yaml",
                "type: object\nproperties:\n  name: {type: string}\n",
            ),
            ("with space.yaml", "type: string\n"),
        ],
    );
    let d = doc(load(&root));
    let s = schemas(&d);
    assert_eq!(
        s["A"]["properties"]["p"]["$ref"],
        "#/components/schemas/Foo/properties/x"
    );
    // A deep ref hoists the containing unit: the whole file here.
    assert_eq!(
        s["B"]["$ref"],
        "#/components/schemas/schema/properties/name"
    );
    assert!(s.contains_key("Foo") && s.contains_key("schema"));
    assert_eq!(s["C"]["$ref"], "#/components/schemas/with_space");
}

#[test]
fn non_schema_refs_are_inlined_with_overrides() {
    let spec = format!(
        "{HEAD}paths:\n  /a:\n    get:\n      parameters:\n        - $ref: 'p.yaml#/Id'\n      responses:\n        '200':\n          $ref: 'r.yaml#/Ok'\n          description: overridden\n"
    );
    let root = tree(
        "inline",
        &[
            ("openapi.yaml", &spec),
            (
                "p.yaml",
                "Id: {$ref: '#/Real'}\nReal:\n  name: id\n  in: query\n  schema: {$ref: 's.yaml'}\n",
            ),
            (
                "r.yaml",
                "Ok:\n  description: ok\n  content:\n    application/json:\n      schema: {type: string}\n",
            ),
            ("s.yaml", "type: integer\n"),
        ],
    );
    let d = doc(load(&root));
    let op = &d.raw["paths"]["/a"]["get"];
    assert_eq!(op["parameters"][0]["name"], "id");
    assert_eq!(
        op["parameters"][0]["schema"]["$ref"],
        "#/components/schemas/s"
    );
    assert_eq!(op["responses"]["200"]["description"], "overridden");
    assert!(op["responses"]["200"]["content"].is_object());
    let get = &d.paths["/a"].operations[0].1;
    assert_eq!(get.parameters[0].name, "id");
}

#[test]
fn non_schema_cycle_is_reported() {
    let spec = format!(
        "{HEAD}paths:\n  /a:\n    get:\n      parameters:\n        - $ref: 'p.yaml#/A'\n      responses: {{}}\n"
    );
    let root = tree(
        "inline-cycle",
        &[
            ("openapi.yaml", &spec),
            ("p.yaml", "A: {$ref: '#/B'}\nB: {$ref: '#/A'}\n"),
        ],
    );
    let out = load(&root);
    assert_eq!(count(&out, "E-REF-CYCLE"), 1, "{:?}", out.diagnostics);
    assert_eq!(count(&out, "E-REF-OUTSIDE-SPEC"), 0);
}

#[test]
fn discriminator_mapping_files_are_rewritten_bare_names_stay() {
    let spec = format!(
        "{HEAD}paths: {{}}\ncomponents:\n  schemas:\n    Shape:\n      oneOf:\n        - $ref: 'c.yaml'\n        - $ref: '#/components/schemas/Bare'\n      discriminator:\n        propertyName: kind\n        mapping:\n          circle: ./c.yaml\n          bare: Bare\n          other: '#/components/schemas/Bare'\n    Bare: {{type: object}}\n"
    );
    let root = tree(
        "mapping",
        &[("openapi.yaml", &spec), ("c.yaml", "type: object\n")],
    );
    let d = doc(load(&root));
    let m = &d.raw["components"]["schemas"]["Shape"]["discriminator"]["mapping"];
    assert_eq!(m["circle"], "#/components/schemas/c");
    assert_eq!(m["bare"], "Bare");
    assert_eq!(m["other"], "#/components/schemas/Bare");
}

#[test]
fn example_data_is_not_followed() {
    let spec = format!(
        "{HEAD}paths: {{}}\ncomponents:\n  schemas:\n    A:\n      type: object\n      example: {{$ref: 'nope.yaml'}}\n      properties:\n        '$ref': {{type: string}}\n        example: {{$ref: 'a.yaml'}}\n"
    );
    let root = tree(
        "data",
        &[("openapi.yaml", &spec), ("a.yaml", "type: string\n")],
    );
    let d = doc(load(&root));
    // `example` is data on the schema but a property name in `properties`.
    assert_eq!(
        d.raw["components"]["schemas"]["A"]["properties"]["example"]["$ref"],
        "#/components/schemas/a"
    );
    assert_eq!(
        d.raw["components"]["schemas"]["A"]["example"]["$ref"],
        "nope.yaml"
    );
}

#[test]
fn traversal_url_and_absolute_paths_are_external() {
    let spec = root_with_schema("{$ref: '../outside.yaml'}")
        + "    B: {$ref: 'https://example.com/a.yaml#/A'}\n    C: {$ref: '/etc/passwd'}\n    D: {$ref: 'a/../../outside.yaml'}\n    E: {$ref: '//host/a.yaml'}\n";
    let root = tree("sandbox", &[("openapi.yaml", &spec), ("sub/x.yaml", "{}")]);
    std::fs::write(
        root.parent().unwrap().join("outside.yaml"),
        "type: string\n",
    )
    .unwrap();
    let out = load(&root);
    assert_eq!(
        count(&out, "E-REF-OUTSIDE-SPEC"),
        5,
        "{:?}",
        out.diagnostics
    );
    assert_eq!(out.diagnostics.iter().count(), 5, "reported once each");
    let pointers: Vec<_> = codes(&out).into_iter().filter_map(|(_, p)| p).collect();
    assert!(pointers.contains(&"#/components/schemas/A/properties/p".to_owned()));
    assert!(pointers.contains(&"#/components/schemas/B".to_owned()));
}

#[cfg(unix)]
#[test]
fn symlink_escape_is_external() {
    let root = tree(
        "symlink",
        &[("openapi.yaml", &root_with_schema("{$ref: 'link.yaml'}"))],
    );
    let outside = root.parent().unwrap().join("outside-symlink.yaml");
    std::fs::write(&outside, "type: string\n").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link.yaml")).unwrap();
    let out = load(&root);
    assert_eq!(
        count(&out, "E-REF-OUTSIDE-SPEC"),
        1,
        "{:?}",
        out.diagnostics
    );
}

#[cfg(unix)]
#[test]
fn symlink_inside_the_directory_is_followed() {
    let root = tree(
        "symlink-ok",
        &[
            ("openapi.yaml", &root_with_schema("{$ref: 'link.yaml'}")),
            ("real/s.yaml", "type: string\n"),
        ],
    );
    std::os::unix::fs::symlink(root.join("real/s.yaml"), root.join("link.yaml")).unwrap();
    let d = doc(load(&root));
    assert!(d.files.iter().any(|f| f.path == "real/s.yaml"));
}

#[test]
fn missing_file_and_fragment() {
    let spec = root_with_schema("{$ref: 'gone.yaml'}")
        + "    B: {$ref: 'here.yaml#/Nope'}\n    C: {$ref: 'here.yaml#/Nope'}\n";
    let root = tree(
        "missing",
        &[
            ("openapi.yaml", &spec),
            ("here.yaml", "Yes: {type: string}\n"),
        ],
    );
    let out = load(&root);
    assert_eq!(count(&out, "E-REF-NOT-FOUND"), 3, "{:?}", out.diagnostics);
    assert_eq!(count(&out, "E-REF-OUTSIDE-SPEC"), 0);
}

#[test]
fn bad_files_are_reported_once() {
    let spec = root_with_schema("{$ref: 'bad.yaml'}") + "    B: {$ref: 'bad.yaml'}\n";
    let root = tree(
        "bad",
        &[("openapi.yaml", &spec), ("bad.yaml", "a: [unclosed\n")],
    );
    let out = load(&root);
    assert_eq!(count(&out, "E-PARSE"), 1, "{:?}", out.diagnostics);
    assert_eq!(count(&out, "E-REF-OUTSIDE-SPEC"), 0);
    let d = &out.diagnostics.0[0];
    assert_eq!(d.location.as_deref(), Some("bad.yaml#"));
}

#[test]
fn file_count_is_capped() {
    let mut spec = format!("{HEAD}paths: {{}}\ncomponents:\n  schemas:\n");
    let mut files = Vec::new();
    for i in 0..=geirs_openapi::MAX_FILES {
        spec.push_str(&format!("    S{i}: {{$ref: 'f{i}.yaml'}}\n"));
        files.push((format!("f{i}.yaml"), "type: string\n"));
    }
    let mut all: Vec<(&str, &str)> = vec![("openapi.yaml", &spec)];
    all.extend(files.iter().map(|(p, t)| (p.as_str(), *t)));
    let root = tree("cap", &all);
    let out = load(&root);
    assert_eq!(
        count(&out, "E-REF-OUTSIDE-SPEC"),
        1,
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn diagnostics_name_files_and_never_absolute_paths() {
    let spec = root_with_schema("{$ref: 'schemas/a.yaml'}");
    let root = tree(
        "locations",
        &[
            ("openapi.yaml", &spec),
            (
                "schemas/a.yaml",
                "type: object\nproperties:\n  x: {$ref: 'nope.yaml'}\n  y: {type: strin}\n  z: {$ref: '../c.yaml#/Missing'}\n",
            ),
            ("c.yaml", "{}\n"),
        ],
    );
    let out = load(&root);
    let ptrs: Vec<_> = codes(&out);
    assert!(
        ptrs.contains(&(
            "E-REF-NOT-FOUND".to_owned(),
            Some("schemas/a.yaml#/properties/x".to_owned())
        )),
        "{ptrs:?}"
    );
    assert!(
        ptrs.contains(&(
            "E-REF-NOT-FOUND".to_owned(),
            Some("schemas/a.yaml#/properties/z".to_owned())
        )),
        "{ptrs:?}"
    );
    let dir = root.to_string_lossy().into_owned();
    for d in out.diagnostics.iter() {
        assert!(!d.message.contains(&dir), "{}", d.render());
        assert!(!d.location.as_deref().unwrap_or("").contains(&dir));
    }
    // Parse diagnostics from hoisted content are located too.
    let d = out.document.unwrap();
    assert_eq!(
        d.locate("#/components/schemas/a/properties/y"),
        "schemas/a.yaml#/properties/y"
    );
    assert_eq!(d.locate("#/components/schemas/A"), "#/components/schemas/A");
}

#[test]
fn loading_is_deterministic() {
    let spec = root_with_schema("{$ref: 'a.yaml'}") + "    B: {$ref: 'b.yaml'}\n";
    let root = tree(
        "determinism",
        &[
            ("openapi.yaml", &spec),
            (
                "a.yaml",
                "type: object\nproperties:\n  b: {$ref: 'b.yaml'}\n",
            ),
            (
                "b.yaml",
                "type: object\nproperties:\n  a: {$ref: 'a.yaml'}\n",
            ),
        ],
    );
    let a = doc(load(&root));
    let b = doc(load(&root));
    assert_eq!(a.raw, b.raw);
    assert_eq!(a.origins, b.origins);
}

#[test]
fn load_bytes_still_rejects_file_refs() {
    // A schema `$ref` is resolved by the normalizer, which asks the document.
    let out = load_bytes(root_with_schema("{$ref: 'a.yaml'}").as_bytes(), None);
    let d = out.document.unwrap();
    let err = d.resolve_schema_ref("a.yaml").unwrap_err();
    assert_eq!(err.code, "E-REF-OUTSIDE-SPEC");
    // A non-schema `$ref` is resolved while parsing.
    let spec = format!(
        "{HEAD}paths:\n  /a:\n    get:\n      parameters:\n        - $ref: 'p.yaml#/Id'\n      responses: {{}}\n"
    );
    let out = load_bytes(spec.as_bytes(), None);
    assert_eq!(
        count(&out, "E-REF-OUTSIDE-SPEC"),
        1,
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn query_strings_are_invalid() {
    let root = tree(
        "query",
        &[("openapi.yaml", &root_with_schema("{$ref: 'a.yaml?x=1'}"))],
    );
    let out = load(&root);
    assert_eq!(count(&out, "E-REF-INVALID"), 1, "{:?}", out.diagnostics);
    assert_eq!(count(&out, "E-REF-OUTSIDE-SPEC"), 0);
}

#[test]
fn dotted_bare_mapping_names_are_not_file_refs() {
    let spec = format!(
        "{HEAD}paths: {{}}\ncomponents:\n  schemas:\n    Shape:\n      oneOf:\n        - $ref: 'c.yaml'\n      discriminator:\n        propertyName: kind\n        mapping:\n          dog: Pet.Dog\n"
    );
    let root = tree(
        "mapping-dotted",
        &[("openapi.yaml", &spec), ("c.yaml", "type: object\n")],
    );
    let out = load(&root);
    assert_eq!(count(&out, "E-REF-NOT-FOUND"), 0, "{:?}", codes(&out));
    let d = doc(out);
    let m = &d.raw["components"]["schemas"]["Shape"]["discriminator"]["mapping"];
    assert_eq!(m["dog"], "Pet.Dog");
}

#[test]
fn components_named_like_keywords_are_component_names() {
    let spec = format!(
        "{HEAD}paths: {{}}\ncomponents:\n  schemas:\n    A:\n      $ref: 'c.yaml'\n  responses:\n    example:\n      description: x\n      content:\n        application/json:\n          schema:\n            $ref: 'c.yaml'\n  parameters:\n    schema:\n      name: q\n      in: query\n      schema:\n        $ref: 'c.yaml'\n"
    );
    let root = tree(
        "kw-components",
        &[("openapi.yaml", &spec), ("c.yaml", "type: object\n")],
    );
    let out = load(&root);
    assert!(out.diagnostics.is_empty(), "{:?}", codes(&out));
    let d = doc(out);
    let r = &d.raw["components"]["responses"]["example"]["content"]["application/json"]["schema"];
    assert_eq!(r["$ref"], "#/components/schemas/c");
    let p = &d.raw["components"]["parameters"]["schema"]["schema"];
    assert_eq!(p["$ref"], "#/components/schemas/c");
}
