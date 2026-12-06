//! The Go round-trip runner: a generated `roundtrip_test.go` that sits in
//! the generated package, reads a round-trip case file
//! (`geirs_testkit::roundtrip` format, saved as `roundtrip_cases.json` next
//! to it) and checks every case with `go test`.
//!
//! ```text
//! <module>/roundtrip_test.go       one dispatch entry per type: TypeId → Name
//! <module>/roundtrip_cases.json    the cases
//! go test ./...                    FAIL lines name the type and the case
//! ```
//!
//! With `nullable = "pointer"` an explicit `null` in an optional nullable
//! field is indistinguishable from an absent field (`docs/ir.md` §6): the
//! runner skips exactly the cases whose input has such a `null`, found by
//! walking each case's JSON along the IR ([`pointer_mode_limits`]). In
//! `generic` mode nothing is skipped.

use std::collections::BTreeSet;

use geirs_core::{Ir, Presence, TagStyle, TypeKind, TypeRef, VariantPayload};
use geirs_plugin::Naming;
use serde_json::Value;

use crate::GoNaming;

/// One case, as much of it as the generator needs.
#[derive(Debug, Clone, Copy)]
pub struct CaseRef<'a> {
    /// The IR `TypeId`.
    pub type_id: &'a str,
    pub name: &'a str,
    pub json: &'a Value,
}

/// `true` when decoding `json` as `ty` meets an explicit `null` in an
/// optional nullable field, which `nullable = "pointer"` cannot keep.
pub fn pointer_mode_limits(ir: &Ir, ty: &TypeRef, json: &Value) -> bool {
    match (ty, json) {
        (_, Value::Null) => false,
        (TypeRef::Nullable { inner }, v) => pointer_mode_limits(ir, inner, v),
        (TypeRef::Array { items }, Value::Array(a)) => {
            a.iter().any(|x| pointer_mode_limits(ir, items, x))
        }
        (TypeRef::Map { values }, Value::Object(o)) => {
            o.values().any(|x| pointer_mode_limits(ir, values, x))
        }
        (TypeRef::Named { id }, v) => named_limits(ir, id.as_str(), v),
        _ => false,
    }
}

fn named_limits(ir: &Ir, id: &str, json: &Value) -> bool {
    let Some(def) = ir.types.get(&geirs_core::TypeId::new(id)) else {
        return false;
    };
    match (&def.kind, json) {
        (TypeKind::Struct(s), Value::Object(o)) => {
            for f in &s.fields {
                match o.get(&f.wire_name) {
                    Some(Value::Null) if f.presence == Presence::Optional && f.nullable => {
                        return true;
                    }
                    Some(x) if pointer_mode_limits(ir, &f.ty, x) => return true,
                    _ => {}
                }
            }
            if let Some(a) = &s.additional {
                return o
                    .iter()
                    .filter(|(k, _)| !s.fields.iter().any(|f| &f.wire_name == *k))
                    .any(|(_, x)| pointer_mode_limits(ir, a, x));
            }
            false
        }
        (TypeKind::Alias(a), v) => pointer_mode_limits(ir, &a.target, v),
        (TypeKind::Tuple(t), Value::Array(a)) => t
            .items
            .iter()
            .zip(a)
            .any(|(item, x)| pointer_mode_limits(ir, &item.ty, x)),
        (TypeKind::UntaggedUnion(u), v) => {
            u.variants.iter().any(|x| pointer_mode_limits(ir, &x.ty, v))
        }
        (TypeKind::TaggedUnion(u), Value::Object(o)) => {
            let (tag_value, content): (Option<&str>, Option<&Value>) = match &u.style {
                TagStyle::Internal { tag } => (o.get(tag).and_then(Value::as_str), Some(json)),
                TagStyle::External if o.len() == 1 => {
                    let (k, v) = o
                        .iter()
                        .next()
                        .map_or((None, None), |(k, v)| (Some(k.as_str()), Some(v)));
                    (k, v)
                }
                TagStyle::External => (None, None),
                TagStyle::Adjacent { tag, content } => {
                    (o.get(tag).and_then(Value::as_str), o.get(content))
                }
            };
            let (Some(tag_value), Some(content)) = (tag_value, content) else {
                return false;
            };
            let Some(variant) = u.variants.iter().find(|v| v.tag_value == tag_value) else {
                return false;
            };
            match &variant.payload {
                VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                    named_limits(ir, id.as_str(), content)
                }
                VariantPayload::Value { ty } => pointer_mode_limits(ir, ty, content),
                VariantPayload::Unit => false,
            }
        }
        _ => false,
    }
}

const HEAD: &str = r#"
import (
	"encoding/json/jsontext"
	"encoding/json/v2"
	"os"
	"reflect"
	"strings"
	"testing"
)

type roundtripCase struct {
	Name    string          `json:"name"`
	JSON    jsontext.Value `json:"json"`
	Expect  string          `json:"expect"`
	Encoded jsontext.Value `json:"encoded"`
}

type typeCases struct {
	Type  string          `json:"type"`
	Cases []roundtripCase `json:"cases"`
}

func sameJSON(a, b []byte) (bool, error) {
	var x, y any
	if err := json.Unmarshal(a, &x); err != nil {
		return false, err
	}
	if err := json.Unmarshal(b, &y); err != nil {
		return false, err
	}
	return reflect.DeepEqual(x, y), nil
}

func runCase[T any](unknown func(T) bool) func(*testing.T, roundtripCase) {
	return func(t *testing.T, c roundtripCase) {
		var v T
		err := json.Unmarshal(c.JSON, &v)
		if c.Expect == "decode_error" {
			if err == nil {
				t.Fatalf("expected a decode error, decoded %+v", v)
			}
			return
		}
		if err != nil {
			t.Fatalf("decode failed: %v", err)
		}
		if c.Expect == "unknown_preserved" && (unknown == nil || !unknown(v)) {
			t.Fatalf("expected an unknown variant, got %+v", v)
		}
		out, err := json.Marshal(v)
		if err != nil {
			t.Fatalf("encode failed: %v", err)
		}
		want := []byte(c.JSON)
		if len(c.Encoded) > 0 {
			want = c.Encoded
		}
		ok, err := sameJSON(out, want)
		if err != nil {
			t.Fatalf("compare failed: %v", err)
		}
		if !ok {
			t.Fatalf("re-encoded as %s, expected %s", out, want)
		}
	}
}

func TestRoundTrip(t *testing.T) {
	data, err := os.ReadFile("roundtrip_cases.json")
	if err != nil {
		t.Fatal(err)
	}
	var all []typeCases
	if err := json.Unmarshal(data, &all); err != nil {
		t.Fatal(err)
	}
	ran, skipped := 0, 0
	for _, tc := range all {
		run, ok := dispatch[tc.Type]
		if !ok {
			t.Errorf("no model for the type %q", tc.Type)
			continue
		}
		for _, c := range tc.Cases {
			tc, c := tc, c
			id := tc.Type + "/" + c.Name
			t.Run(id, func(t *testing.T) {
				if pointerMode && pointerModeLimits[id] {
					skipped++
					t.Skip("nullable = pointer cannot tell null from absent")
				}
				ran++
				run(t, c)
			})
		}
	}
	if ran == 0 && len(all) > 0 {
		t.Fatal("no case ran")
	}
	t.Logf("%d cases ran, %d skipped", ran, skipped)
}

var _ = strings.HasPrefix
"#;

/// The text of `roundtrip_test.go` for the generated package `package`.
/// `cases` are the cases the runner will read (the generator needs them to
/// name the types and, in pointer mode, the skips).
pub fn harness(ir: &Ir, package: &str, generic: bool, cases: &[CaseRef]) -> String {
    let mut types = BTreeSet::new();
    let mut limited = BTreeSet::new();
    for c in cases {
        types.insert(c.type_id.to_owned());
        if !generic
            && pointer_mode_limits(
                ir,
                &TypeRef::Named {
                    id: geirs_core::TypeId::new(c.type_id),
                },
                c.json,
            )
        {
            limited.insert(format!("{}/{}", c.type_id, c.name));
        }
    }
    let mut dispatch = String::new();
    for id in &types {
        let Some(def) = ir.types.get(&geirs_core::TypeId::new(id.as_str())) else {
            continue;
        };
        let name = GoNaming.type_name(&def.name);
        let unknown = match &def.kind {
            TypeKind::Enum(e) if e.open => format!("func(v {name}) bool {{ return !v.IsKnown() }}"),
            TypeKind::TaggedUnion(u) if u.open => format!(
                "func(v {name}) bool {{ return strings.HasPrefix(reflect.TypeOf(v.Value).Name(), \"{name}Unknown\") }}"
            ),
            _ => "nil".to_owned(),
        };
        dispatch.push_str(&format!(
            "\t{}: runCase[{name}]({unknown}),\n",
            crate::naming::quote(id)
        ));
    }
    let mut limits = String::new();
    for l in &limited {
        limits.push_str(&format!("\t{}: true,\n", crate::naming::quote(l)));
    }
    format!(
        "// Round-trip runner (generated for tests).\n\npackage {package}\n{HEAD}\nconst pointerMode = {}\n\n// Cases that nullable = \"pointer\" cannot represent: an explicit null in an\n// optional nullable field comes back as an absent field.\nvar pointerModeLimits = map[string]bool{{\n{limits}}}\n\nvar dispatch = map[string]func(*testing.T, roundtripCase){{\n{dispatch}}}\n",
        !generic
    )
}
