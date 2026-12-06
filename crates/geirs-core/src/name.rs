//! [`Name`]: identifiers as word lists.
//!
//! The IR never stores a cased identifier. Every name is a list of lowercase
//! words plus the string it came from; each plugin applies its own case,
//! reserved-word escaping and digit-prefix handling.
//!
//! # Splitting rules
//!
//! [`split_words`] applies these rules, in order:
//!
//! 1. Every character that is not alphanumeric (`_ - . space / : @ …`) is a
//!    separator and is dropped.
//! 2. Inside an alphanumeric run, a new word starts at:
//!    - a lowercase letter or digit followed by an uppercase letter
//!      (`fooBar` → `foo bar`, `utf16Offset` → `utf16 offset`);
//!    - the last uppercase letter of an uppercase run that is followed by a
//!      lowercase letter (`HTTPServer` → `http server`).
//! 3. Digits stay attached to the letters before them (`int64`, `v2beta`,
//!    `1st` are single words). A word may therefore start with a digit;
//!    plugins must prefix such identifiers when their language requires it.
//! 4. Words are lowercased (Unicode-aware).
//!
//! Names that split into no words at all (`""`, `"-"`) get fallback words
//! from [`Name::for_value`]; this is how awkward enum values stay nameable.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// An identifier as a list of lowercase words, plus the original string.
///
/// `words` is never empty for names produced by the normalizer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Name {
    /// The string the words were derived from (spec name, wire name, enum
    /// value, rename from config, or a generated PascalCase name for hoisted
    /// types).
    pub original: String,
    /// Lowercase words, in order. Plugins join and case them.
    pub words: Vec<String>,
}

impl Name {
    /// Splits `original` with [`split_words`].
    pub fn new(original: impl Into<String>) -> Self {
        let original = original.into();
        let words = split_words(&original);
        Self { original, words }
    }

    /// Builds a name from words that are already split. Words are lowercased.
    pub fn from_words(original: impl Into<String>, words: Vec<String>) -> Self {
        Self {
            original: original.into(),
            words: words.into_iter().map(|w| w.to_lowercase()).collect(),
        }
    }

    /// Like [`Name::new`], but never returns an empty word list: values that
    /// contain no alphanumeric character are named after their symbols
    /// (`"-"` → `minus`, `"+"` → `plus`, `""` → `empty`), and anything else
    /// falls back to `value`.
    pub fn for_value(original: impl Into<String>) -> Self {
        let original = original.into();
        let mut words = split_words(&original);
        if words.is_empty() {
            words = symbol_words(&original);
        }
        Self { original, words }
    }

    /// Canonical key used for collision checks: the words joined **without**
    /// a separator (`a 1 b` → `a1b`).
    ///
    /// Two names with equal keys collide; two names whose keys differ are
    /// different in every casing this type offers (`pascal`, `camel`,
    /// `snake`, `screaming_snake`, `kebab`) and also when compared
    /// case-insensitively. Joining with a separator would not be enough:
    /// `a 1 b` and `a1 b` are both `A1B` in PascalCase. The price is that
    /// names differing only in where a word starts (`foo bar` and `foobar`)
    /// collide too.
    pub fn key(&self) -> String {
        self.words.concat()
    }

    /// `PascalCase`.
    pub fn pascal(&self) -> String {
        self.words.iter().map(|w| capitalize(w)).collect()
    }

    /// `camelCase`.
    pub fn camel(&self) -> String {
        let mut out = String::new();
        for (i, w) in self.words.iter().enumerate() {
            if i == 0 {
                out.push_str(w);
            } else {
                out.push_str(&capitalize(w));
            }
        }
        out
    }

    /// `snake_case`.
    pub fn snake(&self) -> String {
        self.words.join("_")
    }

    /// `SCREAMING_SNAKE_CASE`.
    pub fn screaming_snake(&self) -> String {
        self.words.join("_").to_uppercase()
    }

    /// `kebab-case`.
    pub fn kebab(&self) -> String {
        self.words.join("-")
    }

    /// Appends a word (used to make a name unique: `foo` → `foo 2`).
    pub fn with_suffix(&self, suffix: &str) -> Self {
        let mut words = self.words.clone();
        words.push(suffix.to_lowercase());
        Self {
            original: self.original.clone(),
            words,
        }
    }
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Splits an identifier into lowercase words. See the module docs for the rules.
pub fn split_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    for run in input.split(|c: char| !c.is_alphanumeric()) {
        if run.is_empty() {
            continue;
        }
        let chars: Vec<char> = run.chars().collect();
        let mut current = String::new();
        for (i, &c) in chars.iter().enumerate() {
            if i > 0 && c.is_uppercase() {
                let prev = chars[i - 1];
                let next_is_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
                let boundary = prev.is_lowercase()
                    || prev.is_numeric()
                    || (prev.is_uppercase() && next_is_lower);
                if boundary && !current.is_empty() {
                    words.push(std::mem::take(&mut current).to_lowercase());
                }
            }
            current.push(c);
        }
        if !current.is_empty() {
            words.push(current.to_lowercase());
        }
    }
    words
}

fn symbol_words(input: &str) -> Vec<String> {
    if input.is_empty() {
        return vec!["empty".to_owned()];
    }
    let mut words = Vec::new();
    for c in input.chars() {
        let word = match c {
            '-' => "minus",
            '+' => "plus",
            '*' => "star",
            '/' => "slash",
            '\\' => "backslash",
            '.' => "dot",
            ',' => "comma",
            ':' => "colon",
            ';' => "semicolon",
            '<' => "lt",
            '>' => "gt",
            '=' => "eq",
            '!' => "bang",
            '?' => "question",
            '@' => "at",
            '#' => "hash",
            '$' => "dollar",
            '%' => "percent",
            '&' => "and",
            '|' => "pipe",
            '~' => "tilde",
            '^' => "caret",
            '_' => "underscore",
            ' ' => "space",
            '(' | ')' => "paren",
            '[' | ']' => "bracket",
            '{' | '}' => "brace",
            _ => continue,
        };
        words.push(word.to_owned());
    }
    if words.is_empty() {
        words.push("value".to_owned());
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The naming table documented in `docs/ir.md`. Keep both in sync.
    #[test]
    fn split_table() {
        let table: &[(&str, &[&str])] = &[
            ("foo", &["foo"]),
            ("fooBar", &["foo", "bar"]),
            ("FooBar", &["foo", "bar"]),
            ("foo_bar", &["foo", "bar"]),
            ("foo-bar", &["foo", "bar"]),
            ("foo.bar", &["foo", "bar"]),
            ("foo bar", &["foo", "bar"]),
            ("foo/bar", &["foo", "bar"]),
            ("update:route", &["update", "route"]),
            ("snake_and-kebab", &["snake", "and", "kebab"]),
            ("HTTPServer", &["http", "server"]),
            ("getHTTPResponse", &["get", "http", "response"]),
            ("utf16Offset", &["utf16", "offset"]),
            ("int64", &["int64"]),
            ("Int64Value", &["int64", "value"]),
            ("v2beta", &["v2beta"]),
            ("1st", &["1st"]),
            ("OAuth2Token", &["o", "auth2", "token"]),
            ("o_auth", &["o", "auth"]),
            ("TableRow", &["table", "row"]),
            ("list_documents_handler", &["list", "documents", "handler"]),
            ("ABC", &["abc"]),
            ("__x__", &["x"]),
            ("Écoute", &["écoute"]),
            ("", &[]),
            ("-", &[]),
        ];
        for (input, expected) in table {
            assert_eq!(&split_words(input), expected, "input: {input:?}");
        }
    }

    #[test]
    fn value_fallbacks() {
        assert_eq!(Name::for_value("-").words, ["minus"]);
        assert_eq!(Name::for_value("").words, ["empty"]);
        assert_eq!(Name::for_value("+-").words, ["plus", "minus"]);
        assert_eq!(Name::for_value("€").words, ["value"]);
        assert_eq!(Name::for_value("1st").words, ["1st"]);
    }

    #[test]
    fn casing() {
        let n = Name::new("utf16Offset");
        assert_eq!(n.pascal(), "Utf16Offset");
        assert_eq!(n.camel(), "utf16Offset");
        assert_eq!(n.snake(), "utf16_offset");
        assert_eq!(n.screaming_snake(), "UTF16_OFFSET");
        assert_eq!(n.kebab(), "utf16-offset");
        assert_eq!(n.with_suffix("2").pascal(), "Utf16Offset2");
    }

    /// Equal keys ⇔ the names may collide once cased; different keys ⇒
    /// different identifiers in every casing.
    #[test]
    fn key_covers_every_casing() {
        let same: &[(&str, &str)] = &[
            ("a_1_b", "A1B"),
            ("a_1_b", "a1B"),
            ("foo_bar", "fooBar"),
            ("foo_bar", "foobar"),
            ("x_1st", "x1st"),
        ];
        for (a, b) in same {
            assert_eq!(Name::new(*a).key(), Name::new(*b).key(), "{a} / {b}");
        }
        assert_eq!(Name::new("a_1_b").pascal(), Name::new("A1B").pascal());
        assert_eq!(Name::new("a_1_b").camel(), Name::new("A1B").camel());
        let different: &[(&str, &str)] = &[
            ("foo_bar", "foo_baz"),
            ("ab", "a_c"),
            ("a1b", "a12b"),
            ("ab", "ba"),
        ];
        for (a, b) in different {
            let (a, b) = (Name::new(*a), Name::new(*b));
            assert_ne!(a.key(), b.key());
            for (x, y) in [
                (a.pascal(), b.pascal()),
                (a.camel(), b.camel()),
                (a.snake(), b.snake()),
                (a.screaming_snake(), b.screaming_snake()),
                (a.kebab(), b.kebab()),
            ] {
                assert_ne!(x.to_lowercase(), y.to_lowercase());
            }
        }
        assert_eq!(Name::new("a_1_b").with_suffix("2").key(), "a1b2");
    }
}
