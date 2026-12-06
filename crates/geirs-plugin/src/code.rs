//! [`Code`]: target-language code that knows which model types it names.

use std::fmt;

use geirs_core::TypeId;

/// A piece of [`Code`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    /// Code as written.
    Text(String),
    /// A reference to the declaration the model backend made for type `id`,
    /// spelled `name` where the models are in scope (`Pet`). A transport
    /// that lives in another module chooses the qualifier when it renders
    /// ([`Code::render`]).
    Model { id: TypeId, name: String },
    /// A type the generated code declares besides the models: a runtime
    /// type (Go's `Nullable`, `FileUpload`, `Date`) or a type the client
    /// declares (`<Method>Body`). Code outside the generated package
    /// qualifies it like a model ([`Code::render`] passes no `TypeId`).
    Generated(String),
    /// Alternatives of a union type, written `A | B`. Never nested and
    /// never single: build one with [`Code::union`].
    Union(Vec<Code>),
}

/// A sequence of [`Piece`]s: what [`crate::TypeExpr`] and [`crate::Snippet`]
/// carry instead of a bare string.
///
/// `Display` writes the code with every model name unqualified; callers
/// that only want text use it (`format!("{code}")`). A caller that
/// qualifies model names, or needs the members of a union, asks the code,
/// so nobody scans the text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Code(Vec<Piece>);

impl Code {
    pub fn new(text: impl Into<String>) -> Self {
        Self::from(text.into())
    }

    /// A reference to the model type `id`, spelled `name`.
    pub fn model(id: &TypeId, name: impl Into<String>) -> Self {
        Self(vec![Piece::Model {
            id: id.clone(),
            name: name.into(),
        }])
    }

    /// A reference to `name`, a type the generated code declares besides
    /// the models ([`Piece::Generated`]).
    pub fn generated(name: impl Into<String>) -> Self {
        Self(vec![Piece::Generated(name.into())])
    }

    /// `prefix` + `inner` + `suffix` (`Vec<` `T` `>`).
    pub fn wrap(prefix: &str, inner: &Self, suffix: &str) -> Self {
        let mut out = Self::new(prefix);
        out.push(inner);
        out.push_str(suffix);
        out
    }

    /// The concatenation of `parts`.
    pub fn concat<'a>(parts: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut out = Self::default();
        for p in parts {
            out.push(p);
        }
        out
    }

    /// A union of `members`: a member that is itself a union is flattened
    /// into it, and a single member is returned as it is.
    pub fn union(members: impl IntoIterator<Item = Self>) -> Self {
        let mut flat = Vec::new();
        for m in members {
            match m.0.as_slice() {
                [Piece::Union(inner)] => flat.extend(inner.iter().cloned()),
                _ => flat.push(m),
            }
        }
        match flat.len() {
            0 => Self::default(),
            1 => flat.remove(0),
            _ => Self(vec![Piece::Union(flat)]),
        }
    }

    pub fn push_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(Piece::Text(last)) = self.0.last_mut() {
            last.push_str(text);
        } else {
            self.0.push(Piece::Text(text.to_owned()));
        }
    }

    pub fn push(&mut self, other: &Self) {
        for piece in &other.0 {
            match piece {
                Piece::Text(t) => self.push_str(t),
                p => self.0.push(p.clone()),
            }
        }
    }

    fn text(&self) -> String {
        self.render(&|_, name| name.to_owned())
    }

    pub fn pieces(&self) -> &[Piece] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `true` when the code is a union at its top level.
    pub fn is_union(&self) -> bool {
        matches!(self.0.as_slice(), [Piece::Union(_)])
    }

    /// The alternatives of a top-level union, or the code itself.
    pub fn members(&self) -> Vec<Self> {
        match self.0.as_slice() {
            [] => Vec::new(),
            [Piece::Union(m)] => m.clone(),
            _ => vec![self.clone()],
        }
    }

    /// The model types the code names, in order of appearance (with
    /// repeats), and how each is spelled.
    pub fn models(&self) -> Vec<(&TypeId, &str)> {
        let mut out = Vec::new();
        self.collect_models(&mut out);
        out
    }

    fn collect_models<'a>(&'a self, out: &mut Vec<(&'a TypeId, &'a str)>) {
        for piece in &self.0 {
            match piece {
                Piece::Text(_) | Piece::Generated(_) => {}
                Piece::Model { id, name } => out.push((id, name)),
                Piece::Union(m) => m.iter().for_each(|c| c.collect_models(out)),
            }
        }
    }

    /// The code as text, writing each model reference as
    /// `qualify(Some(id), name)` and each [`Piece::Generated`] as
    /// `qualify(None, name)`.
    pub fn render(&self, qualify: &dyn Fn(Option<&TypeId>, &str) -> String) -> String {
        let mut out = String::new();
        self.render_into(&mut out, qualify);
        out
    }

    fn render_into(&self, out: &mut String, qualify: &dyn Fn(Option<&TypeId>, &str) -> String) {
        for piece in &self.0 {
            match piece {
                Piece::Text(t) => out.push_str(t),
                Piece::Model { id, name } => out.push_str(&qualify(Some(id), name)),
                Piece::Generated(name) => out.push_str(&qualify(None, name)),
                Piece::Union(members) => {
                    for (i, m) in members.iter().enumerate() {
                        if i > 0 {
                            out.push_str(" | ");
                        }
                        m.render_into(out, qualify);
                    }
                }
            }
        }
    }
}

impl From<String> for Code {
    fn from(text: String) -> Self {
        if text.is_empty() {
            Self::default()
        } else {
            Self(vec![Piece::Text(text)])
        }
    }
}

impl From<&str> for Code {
    fn from(text: &str) -> Self {
        Self::from(text.to_owned())
    }
}

/// A code equals a string when its text, with models unqualified, does.
impl PartialEq<str> for Code {
    fn eq(&self, other: &str) -> bool {
        self.text() == other
    }
}

impl PartialEq<&str> for Code {
    fn eq(&self, other: &&str) -> bool {
        self.text() == *other
    }
}

impl PartialEq<String> for Code {
    fn eq(&self, other: &String) -> bool {
        self.text() == *other
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render(&|_, name| name.to_owned()))
    }
}

impl serde::Serialize for Code {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pet() -> Code {
        Code::model(&TypeId("Pet".to_owned()), "Pet")
    }

    #[test]
    fn renders_with_a_qualifier() {
        let c = Code::wrap("Vec<", &pet(), ">");
        assert_eq!(c.to_string(), "Vec<Pet>");
        assert_eq!(
            c.render(&|_, n| format!("crate::models::{n}")),
            "Vec<crate::models::Pet>"
        );
        assert_eq!(c.models().len(), 1);
    }

    #[test]
    fn generated_names_render_without_an_id() {
        let c = Code::concat([&Code::generated("Nullable"), &Code::wrap("[", &pet(), "]")]);
        assert_eq!(c.to_string(), "Nullable[Pet]");
        let qualified = c.render(&|id, n| match id {
            Some(_) => format!("m.{n}"),
            None => format!("g.{n}"),
        });
        assert_eq!(qualified, "g.Nullable[m.Pet]");
        assert_eq!(c.models().len(), 1);
    }

    #[test]
    fn text_that_looks_like_a_model_stays_text() {
        let c = Code::new("Pet");
        assert_eq!(c.render(&|_, n| format!("m.{n}")), "Pet");
        assert!(c.models().is_empty());
    }

    #[test]
    fn unions_flatten_and_split() {
        let u = Code::union([pet(), Code::new("null")]);
        let v = Code::union([u.clone(), Code::new("undefined")]);
        assert_eq!(v.to_string(), "Pet | null | undefined");
        assert_eq!(v.members().len(), 3);
        assert_eq!(Code::union([pet()]), pet());
        assert_eq!(Code::new("A").members(), vec![Code::new("A")]);
        assert!(Code::default().members().is_empty());
        assert!(u.is_union());
    }
}
