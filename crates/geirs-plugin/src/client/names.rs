//! Names: unique numbering, the client's fixed type names, and the method
//! names of a client (one per request content, and their stream
//! alternatives).

use std::collections::{BTreeMap, BTreeSet};

use geirs_core::{BodyContent, BodyKind, Name, Operation};

use super::stream::stream_method_name;
use crate::{EmitCtx, Naming};

/// A name not in `taken` (then recorded): `base`, else `base` + a number
/// from 2 ([`Dedupe::Number`]).
pub fn unique_number(taken: &mut BTreeSet<String>, base: &str) -> String {
    Dedupe::Number.claim(taken, base)
}

/// The fixed names a client declares (`Client`, `ApiError`, ...) and what
/// they are called after numbering them against the names the models
/// declare.
#[derive(Debug, Clone, Default)]
pub struct FixedNames {
    /// The keys of the fixed-name list and their actual names.
    pub names: BTreeMap<&'static str, String>,
    /// The fixed names that took a number: `(name, actual)`, reported as
    /// `I-NAME-COLLISION`.
    pub collisions: Vec<(&'static str, String)>,
}

impl FixedNames {
    /// Numbers each of `fixed` against `taken` (the names the models and the
    /// runtime already declare; every claimed name is recorded in it).
    pub fn claim(taken: &mut BTreeSet<String>, fixed: &[&'static str]) -> Self {
        let mut out = Self::default();
        for name in fixed {
            let actual = unique_number(taken, name);
            if actual != *name {
                out.collisions.push((*name, actual.clone()));
            }
            out.names.insert(*name, actual);
        }
        out
    }
}

/// The type names a client numbers its own against: the language's
/// `shadowing` types, then the names the models declare (`claim_model`
/// records one, and any name derived from it), then the `fixed` names.
pub fn claim_type_names(
    cx: &EmitCtx,
    shadowing: &[&str],
    fixed: &[&'static str],
    claim_model: impl Fn(String, &mut BTreeSet<String>),
) -> (BTreeSet<String>, FixedNames) {
    let naming = cx.naming();
    let mut types: BTreeSet<String> = shadowing.iter().map(|s| (*s).to_owned()).collect();
    for (id, def) in &cx.ir.types {
        if cx.type_override(id).is_some() {
            continue;
        }
        claim_model(naming.type_name(&def.name), &mut types);
    }
    let names = FixedNames::claim(&mut types, fixed);
    (types, names)
}

/// Words naming a request content, for the name of the method that sends
/// it (`multipart`, `form`, `octet stream` for `application/octet-stream`;
/// `x-` and `vnd.` prefixes are dropped).
pub fn content_words(c: &BodyContent) -> Vec<String> {
    match &c.kind {
        BodyKind::Multipart { .. } => vec!["multipart".to_owned()],
        BodyKind::FormUrlEncoded { .. } => vec!["form".to_owned()],
        _ => {
            let media = c.content_type.split(';').next().unwrap_or("").trim();
            let sub = media.rsplit('/').next().unwrap_or("");
            let sub = sub.trim_start_matches("x-").trim_start_matches("vnd.");
            sub.split(|ch: char| !ch.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_ascii_lowercase)
                .collect()
        }
    }
}

/// `name` with `words` appended.
pub fn with_words(name: &Name, words: &[String]) -> Name {
    words.iter().fold(name.clone(), |n, w| n.with_suffix(w))
}

/// The request contents of `op`, one generated method each, in order
/// (`[None]` for an operation without a body).
pub fn request_contents(op: &Operation) -> Vec<Option<&BodyContent>> {
    match &op.body {
        Some(b) if !b.contents.is_empty() => b.contents.iter().map(Some).collect(),
        _ => vec![None],
    }
}

/// The uncased method names of `op`, one per request content: the first
/// content keeps the operation's name, the others get the words of their
/// media type ([`content_words`]), or a number when those are empty or
/// already taken (`login`, `login json`, `login json 3`).
pub fn method_words(op: &Operation) -> Vec<(Option<&BodyContent>, Name)> {
    let mut suffixes: BTreeSet<Vec<String>> = BTreeSet::new();
    request_contents(op)
        .into_iter()
        .enumerate()
        .map(|(i, content)| {
            if i == 0 {
                return (content, op.name.clone());
            }
            let mut words = content.map(content_words).unwrap_or_default();
            if words.is_empty() || suffixes.contains(&words) {
                words.push((i + 1).to_string());
            }
            suffixes.insert(words.clone());
            (content, with_words(&op.name, &words))
        })
        .collect()
}

/// How a name already taken is made unique: the one rule for method,
/// field, variant and type names in every language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dedupe {
    /// `name2`, `name3`, ...
    Number,
    /// `name_`, `name__`, ... (snake-case languages).
    Underscore,
}

impl Dedupe {
    /// The `n`th candidate for `base`: `base` itself for 0.
    fn candidate(self, base: &str, n: usize) -> String {
        match (self, n) {
            (_, 0) => base.to_owned(),
            (Self::Number, n) => format!("{base}{}", n + 1),
            (Self::Underscore, n) => format!("{base}{}", "_".repeat(n)),
        }
    }

    /// The first candidate for `base` that `is_taken` rejects: `base`, else
    /// `base` made unique. Records nothing; for a caller whose taken names
    /// need a look before they compare (an escape, a case fold).
    pub fn first_free(self, base: &str, is_taken: impl Fn(&str) -> bool) -> String {
        (0..)
            .map(|n| self.candidate(base, n))
            .find(|c| !is_taken(c))
            .unwrap_or_else(|| base.to_owned())
    }

    /// [`Self::first_free`] against `taken`, and recorded in it.
    pub fn claim(self, taken: &mut BTreeSet<String>, base: &str) -> String {
        let name = self.first_free(base, |c| taken.contains(c));
        taken.insert(name.clone());
        name
    }
}

/// One method of an operation, named by [`MethodNames::claim_op`].
#[derive(Debug, Clone)]
pub struct NamedMethod<'a> {
    /// The cased, unique name.
    pub name: String,
    /// The uncased name it was made from (its stream alternative is named
    /// from it).
    pub words: Name,
    /// The body content the method sends (`None`: no body).
    pub content: Option<&'a BodyContent>,
}

/// The method names of a client. Every claimed name is recorded in the
/// borrowed set, which starts with the names the client reserves.
#[derive(Debug)]
pub struct MethodNames<'u> {
    used: &'u mut BTreeSet<String>,
    dedupe: Dedupe,
}

impl<'u> MethodNames<'u> {
    pub fn new(used: &'u mut BTreeSet<String>, dedupe: Dedupe) -> Self {
        Self { used, dedupe }
    }

    /// `name`, made unique.
    pub fn claim(&mut self, name: &str) -> String {
        self.claim_as(name, name)
    }

    /// `name` when `key` (the name without its keyword escape) is free,
    /// else `key` made unique: a numbered name needs no escape.
    pub fn claim_as(&mut self, name: &str, key: &str) -> String {
        if self.used.insert(key.to_owned()) {
            return name.to_owned();
        }
        self.dedupe.claim(self.used, key)
    }

    /// The methods of `op`, one per request content ([`method_words`]),
    /// claimed in order.
    pub fn claim_op<'a>(&mut self, naming: &dyn Naming, op: &'a Operation) -> Vec<NamedMethod<'a>> {
        method_words(op)
            .into_iter()
            .map(|(content, words)| NamedMethod {
                name: self.claim(&naming.operation_name(&words)),
                words,
                content,
            })
            .collect()
    }

    /// The stream alternative of the method named from `words`
    /// (`<words> stream`). Claim these after every primary method, so a
    /// real operation `chat_stream` keeps its name.
    pub fn claim_stream(&mut self, naming: &dyn Naming, words: &Name) -> String {
        self.claim(&naming.operation_name(&stream_method_name(words)))
    }
}

/// `true` when the operation's body may be left out.
pub fn body_is_optional(op: &Operation) -> bool {
    op.body.as_ref().is_some_and(|b| !b.presence.is_required())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_names() {
        let mut taken: BTreeSet<String> = ["A".to_owned()].into();
        assert_eq!(unique_number(&mut taken, "A"), "A2");
        assert_eq!(unique_number(&mut taken, "A"), "A3");
        assert_eq!(unique_number(&mut taken, "B"), "B");
        assert_eq!(Dedupe::Underscore.claim(&mut taken, "B"), "B_");
        assert_eq!(Dedupe::Underscore.claim(&mut taken, "B"), "B__");
        assert_eq!(
            Dedupe::Number.first_free("b", |c| c == "b" || c == "b2"),
            "b3"
        );
        assert_eq!(Dedupe::Underscore.first_free("c", |_| false), "c");
    }

    #[test]
    fn taken_method_names_take_a_number_or_underscores() {
        let mut used: BTreeSet<String> = ["new".to_owned()].into();
        let mut n = MethodNames::new(&mut used, Dedupe::Number);
        assert_eq!(n.claim("get"), "get");
        assert_eq!(n.claim("get"), "get2");
        assert_eq!(n.claim_as("`new`", "new"), "new2");
        assert_eq!(n.claim_as("`when`", "when"), "`when`");

        let mut used: BTreeSet<String> = ["new".to_owned()].into();
        let mut u = MethodNames::new(&mut used, Dedupe::Underscore);
        assert_eq!(u.claim("new"), "new_");
        assert_eq!(u.claim("new"), "new__");
    }

    #[test]
    fn one_method_per_request_content() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/specs/multipart/openapi.yaml");
        let (out, diags) = geirs_normalize::normalize_path(&path, &Default::default());
        assert!(!diags.has_errors(), "{diags:?}");
        let ir = out.expect("ir").ir;
        let login = ir
            .operations
            .iter()
            .find(|o| o.id == "login")
            .expect("login");
        let words: Vec<String> = method_words(login).iter().map(|(_, n)| n.snake()).collect();
        assert_eq!(words, ["login", "login_json"]);
    }

    #[test]
    fn fixed_names_take_numbers() {
        let mut taken: BTreeSet<String> = ["Client".to_owned()].into();
        let f = FixedNames::claim(&mut taken, &["Client", "Other"]);
        assert_eq!(f.names["Client"], "Client2");
        assert_eq!(f.names["Other"], "Other");
        assert_eq!(f.collisions, vec![("Client", "Client2".to_owned())]);
    }

    #[test]
    fn content_words_from_media_types() {
        let c = |t: &str| BodyContent {
            content_type: t.to_owned(),
            kind: BodyKind::Binary,
            examples: Vec::new(),
        };
        assert_eq!(
            content_words(&c("application/octet-stream")),
            ["octet", "stream"]
        );
        assert_eq!(
            content_words(&c("application/vnd.api+json; v=1")),
            ["api", "json"]
        );
        assert_eq!(content_words(&c("text/x-Plain")), ["plain"]);
    }
}
