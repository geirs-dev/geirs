//! The JSON kinds a value of a type can have on the wire.
//!
//! An untagged union decodes by trying its variants, the best fit first
//! (`docs/ir.md` §7). Rust, TypeScript, Java and Python `dataclasses` first
//! check the kind of the value (object, string, …), so that they only try
//! the variants that can match. [`json_kinds`] answers that question once;
//! each backend spells the answer in its runtime's words. Go uses it to see
//! whether an override replaces a struct variant.
//! A type that `[targets.types]` replaces can have any kind.

use std::collections::HashMap;
use std::ops::{BitOr, BitOrAssign};

use geirs_core::{EnumRepr, Ir, Primitive, TagStyle, TypeId, TypeKind, TypeRef};

/// A set of JSON value kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct JsonKinds(u8);

impl JsonKinds {
    /// No kind.
    pub const NONE: Self = Self(0);
    /// `null`.
    pub const NULL: Self = Self(1);
    /// `true` or `false`.
    pub const BOOLEAN: Self = Self(1 << 1);
    /// A whole JSON number.
    pub const INTEGER: Self = Self(1 << 2);
    /// Any JSON number, whole or not. It includes [`Self::INTEGER`].
    pub const NUMBER: Self = Self(1 << 3);
    /// A JSON string.
    pub const STRING: Self = Self(1 << 4);
    /// A JSON array.
    pub const ARRAY: Self = Self(1 << 5);
    /// A JSON object.
    pub const OBJECT: Self = Self(1 << 6);
    /// Every kind: the value is not known in advance.
    pub const ANY: Self = Self((1 << 7) - 1);

    /// `true` when every kind in `other` is in `self`.
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// `true` when the set holds every kind.
    pub fn is_any(self) -> bool {
        self == Self::ANY
    }

    /// The kinds a backend spells, in a fixed order: none for "any", and no
    /// [`JsonKind::Integer`] when [`JsonKind::Number`], which covers it, is
    /// there.
    pub fn names(self) -> Vec<JsonKind> {
        if self.is_any() {
            return Vec::new();
        }
        [
            (Self::BOOLEAN, JsonKind::Boolean),
            (Self::INTEGER, JsonKind::Integer),
            (Self::NUMBER, JsonKind::Number),
            (Self::STRING, JsonKind::String),
            (Self::ARRAY, JsonKind::Array),
            (Self::OBJECT, JsonKind::Object),
            (Self::NULL, JsonKind::Null),
        ]
        .into_iter()
        .filter(|(k, name)| {
            self.contains(*k) && !(*name == JsonKind::Integer && self.contains(Self::NUMBER))
        })
        .map(|(_, name)| name)
        .collect()
    }
}

/// One JSON kind, as [`JsonKinds::names`] lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JsonKind {
    Boolean,
    /// A whole number.
    Integer,
    /// Any number, whole or not.
    Number,
    String,
    Array,
    Object,
    Null,
}

impl BitOr for JsonKinds {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for JsonKinds {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// The JSON kinds a value of `ty` can have.
///
/// - `binary` is how the backend writes [`Primitive::Binary`] inside JSON
///   (an array of numbers in Rust, a string elsewhere).
/// - `overridden` says whether a `[targets.types]` override replaces a
///   named or primitive type. An overridden type can be anything, so it is
///   [`JsonKinds::ANY`].
///
/// The normalizer rejects an untagged union that directly contains itself
/// (`E-UNION-CYCLE`). In an IR that has one, every type that reaches the
/// cycle is [`JsonKinds::ANY`]. Each type is visited once.
pub fn json_kinds(
    ir: &Ir,
    ty: &TypeRef,
    binary: JsonKinds,
    overridden: &dyn Fn(&TypeRef) -> bool,
) -> JsonKinds {
    let mut walk = Walk {
        ir,
        binary,
        overridden,
        visits: HashMap::new(),
        kinds: JsonKinds::NONE,
    };
    walk.ty(ty);
    walk.kinds
}

#[derive(Clone, Copy, PartialEq)]
enum Visit {
    Open,
    Done,
}

/// Adds the kinds of every type it reaches to one set. A `Done` type has
/// already added its kinds, so the walk can skip it.
struct Walk<'a> {
    ir: &'a Ir,
    binary: JsonKinds,
    overridden: &'a dyn Fn(&TypeRef) -> bool,
    visits: HashMap<&'a TypeId, Visit>,
    kinds: JsonKinds,
}

impl<'a> Walk<'a> {
    fn ty(&mut self, ty: &'a TypeRef) {
        let kinds = match ty {
            TypeRef::Primitive(_) | TypeRef::Named { .. } if (self.overridden)(ty) => {
                JsonKinds::ANY
            }
            TypeRef::Primitive(p) => match p {
                Primitive::String { .. } => JsonKinds::STRING,
                Primitive::Integer { .. } => JsonKinds::INTEGER,
                Primitive::Float { .. } => JsonKinds::NUMBER,
                Primitive::Bool => JsonKinds::BOOLEAN,
                Primitive::Binary => self.binary,
                Primitive::JsonValue => JsonKinds::ANY,
            },
            TypeRef::Array { .. } => JsonKinds::ARRAY,
            TypeRef::Map { .. } => JsonKinds::OBJECT,
            TypeRef::Nullable { inner } => {
                self.ty(inner);
                JsonKinds::NULL
            }
            TypeRef::Named { id } => match self.visits.get(id) {
                Some(Visit::Open) => JsonKinds::ANY,
                Some(Visit::Done) => JsonKinds::NONE,
                None => {
                    self.visits.insert(id, Visit::Open);
                    let kinds = self.named(id);
                    self.visits.insert(id, Visit::Done);
                    kinds
                }
            },
        };
        self.kinds |= kinds;
    }

    /// The kinds of `id` itself. The types it stands for add their own.
    fn named(&mut self, id: &TypeId) -> JsonKinds {
        let ir = self.ir;
        match ir.types.get(id).map(|d| &d.kind) {
            None => JsonKinds::ANY,
            Some(TypeKind::Struct(_)) => JsonKinds::OBJECT,
            Some(TypeKind::Enum(e)) => match e.repr {
                EnumRepr::String => JsonKinds::STRING,
                EnumRepr::Integer { .. } => JsonKinds::INTEGER,
            },
            Some(TypeKind::TaggedUnion(u)) => match u.style {
                TagStyle::External => JsonKinds::STRING | JsonKinds::OBJECT,
                _ => JsonKinds::OBJECT,
            },
            Some(TypeKind::UntaggedUnion(u)) => {
                for v in &u.variants {
                    self.ty(&v.ty);
                }
                JsonKinds::NONE
            }
            Some(TypeKind::Alias(a)) => {
                self.ty(&a.target);
                JsonKinds::NONE
            }
            Some(TypeKind::Tuple(_)) => JsonKinds::ARRAY,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// The IR of a spec whose component schemas are `schemas` (YAML).
    fn ir(schemas: &str) -> Ir {
        let spec = format!(
            "openapi: 3.1.0\ninfo: {{title: t, version: '1'}}\npaths: {{}}\ncomponents:\n  schemas:\n{schemas}"
        );
        let loaded = geirs_openapi::load_bytes(spec.as_bytes(), Some(geirs_openapi::Format::Yaml));
        let doc = loaded.document.expect("spec loads");
        let out = geirs_normalize::normalize(&doc, &Default::default());
        assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
        out.ir
    }

    fn kinds(ir: &Ir, id: &str) -> JsonKinds {
        json_kinds(ir, &TypeRef::named(id), JsonKinds::STRING, &|_| false)
    }

    #[test]
    fn untagged_unions_combine_their_variants() {
        let ir = ir(
            "    U:\n      oneOf:\n        - {type: boolean}\n        - {$ref: '#/components/schemas/A'}\n    A:\n      type: [array, 'null']\n      items: {type: string}\n",
        );
        assert_eq!(
            kinds(&ir, "U"),
            JsonKinds::BOOLEAN | JsonKinds::ARRAY | JsonKinds::NULL
        );
    }

    /// Unions `U0`, `U1`, …, where `Ui` holds an object and the unions
    /// `links[i]`. The links are added after normalization, which rejects
    /// the cycles they can form.
    fn linked(links: &[Vec<usize>]) -> Ir {
        let schemas: String = (0..links.len())
            .map(|i| format!("    U{i}:\n      anyOf: [{{type: string}}, {{type: object}}]\n"))
            .collect();
        let mut ir = ir(&schemas);
        for (i, targets) in links.iter().enumerate() {
            let def = ir.types.get_mut(&TypeId::new(format!("U{i}"))).unwrap();
            let TypeKind::UntaggedUnion(u) = &mut def.kind else {
                panic!("{:?}", def.kind)
            };
            let mut variant = u.variants[1].clone();
            u.variants.remove(0);
            for j in targets {
                variant.ty = TypeRef::named(format!("U{j}"));
                u.variants.push(variant.clone());
            }
        }
        ir
    }

    /// The kinds of `id`, and how many named and primitive references the
    /// walk looked at.
    fn counted(ir: &Ir, id: &str) -> (JsonKinds, usize) {
        let visits = Cell::new(0);
        let kinds = json_kinds(ir, &TypeRef::named(id), JsonKinds::STRING, &|_| {
            visits.set(visits.get() + 1);
            false
        });
        (kinds, visits.get())
    }

    #[test]
    fn a_union_that_contains_itself_is_any() {
        assert!(kinds(&linked(&[vec![0]]), "U0").is_any());
        let two = linked(&[vec![1], vec![0]]);
        assert!(kinds(&two, "U0").is_any());
        assert!(kinds(&two, "U1").is_any());
    }

    /// Every graph of three unions: a union is `ANY` exactly when it
    /// reaches a cycle, wherever the walk starts.
    #[test]
    fn only_a_union_that_reaches_a_cycle_is_any() {
        fn cycles(links: &[Vec<usize>], at: usize, path: &mut Vec<usize>) -> bool {
            if path.contains(&at) {
                return true;
            }
            path.push(at);
            let found = links[at].iter().any(|&next| cycles(links, next, path));
            path.pop();
            found
        }
        for edges in 0..1_u32 << 9 {
            let links: Vec<Vec<usize>> = (0..3)
                .map(|i| (0..3).filter(|j| edges >> (i * 3 + j) & 1 == 1).collect())
                .collect();
            let ir = linked(&links);
            for i in 0..3 {
                let any = cycles(&links, i, &mut Vec::new());
                assert_eq!(kinds(&ir, &format!("U{i}")).is_any(), any, "U{i} {links:?}");
            }
        }
    }

    #[test]
    fn shared_unions_are_visited_once() {
        let levels = 16;
        let mut schemas = String::new();
        for i in 0..levels {
            let next = i + 1;
            schemas.push_str(&format!(
                "    U{i}:\n      anyOf: [{{$ref: '#/components/schemas/V{i}'}}, {{$ref: '#/components/schemas/W{i}'}}]\n    V{i}:\n      anyOf: [{{$ref: '#/components/schemas/U{next}'}}, {{type: string}}]\n    W{i}:\n      anyOf: [{{$ref: '#/components/schemas/U{next}'}}, {{type: integer}}]\n"
            ));
        }
        schemas.push_str(&format!("    U{levels}: {{type: boolean}}\n"));
        let (kinds, visits) = counted(&ir(&schemas), "U0");
        assert_eq!(
            kinds,
            JsonKinds::STRING | JsonKinds::INTEGER | JsonKinds::BOOLEAN
        );
        // The starting reference, six per level, and the last alias target.
        assert_eq!(visits, 1 + 6 * levels + 1);
    }

    #[test]
    fn linked_unions_are_visited_once() {
        let n = 8;
        let links: Vec<Vec<usize>> = (0..n)
            .map(|i| (0..n).filter(|j| *j != i).collect())
            .collect();
        let (kinds, visits) = counted(&linked(&links), "U0");
        assert!(kinds.is_any());
        // At most the starting reference and every variant of every union.
        assert!(visits <= 1 + n * n, "{visits}");
    }

    #[test]
    fn a_type_used_twice_is_not_mistaken_for_recursion() {
        let ir = ir(
            "    U:\n      oneOf:\n        - {$ref: '#/components/schemas/A'}\n        - {type: array, items: {$ref: '#/components/schemas/A'}}\n        - {$ref: '#/components/schemas/B'}\n    A: {type: integer, format: int32}\n    B: {$ref: '#/components/schemas/A'}\n",
        );
        assert_eq!(kinds(&ir, "U"), JsonKinds::INTEGER | JsonKinds::ARRAY);
    }

    #[test]
    fn overrides_binary_and_json_values() {
        let ir = ir("    A: {type: integer}\n");
        assert!(
            json_kinds(
                &ir,
                &TypeRef::Primitive(Primitive::JsonValue),
                JsonKinds::STRING,
                &|_| false
            )
            .is_any()
        );
        let a = TypeRef::named("A");
        assert!(json_kinds(&ir, &a, JsonKinds::STRING, &|t| t == &a).is_any());
        let binary = TypeRef::Primitive(Primitive::Binary);
        assert_eq!(
            json_kinds(&ir, &binary, JsonKinds::ARRAY, &|_| false),
            JsonKinds::ARRAY
        );
    }
}
