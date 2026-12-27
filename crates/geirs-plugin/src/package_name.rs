//! The default name of a generated package: the spec title plus `client`
//! (ADR `plugin-default-package-names`). Each language applies its own case
//! and digit prefix to these words.

use geirs_core::Name;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// The title's words without a trailing `client`, or `api` when nothing is
/// left. For names that write the suffix apart (`petstore.client`).
///
/// Only ASCII letters and digits are kept: package registries accept nothing
/// else. Latin letters lose their accents first (`Café` → `cafe`).
pub fn api_name(title: &str) -> Name {
    // Before the split: a combining accent would count as a word separator.
    let unaccented: String = title.nfd().filter(|c| !is_combining_mark(*c)).collect();
    let mut words: Vec<String> = Name::new(unaccented)
        .words
        .iter()
        .map(|w| ascii_letters(w))
        .filter(|w: &String| !w.is_empty())
        .collect();
    if words.last().is_some_and(|w| w == "client") {
        words.pop();
    }
    if words.is_empty() {
        words.push("api".to_owned());
    }
    Name::from_words(title, words)
}

/// [`api_name`] plus the word `client`: `Pet Store` → `pet store client`.
pub fn client_name(title: &str) -> Name {
    api_name(title).with_suffix("client")
}

/// The ASCII letters and digits of a lowercase word. Spells out the Latin
/// letters that Unicode does not decompose into a base letter and an accent.
fn ascii_letters(word: &str) -> String {
    let mut out = String::new();
    for c in word.chars() {
        match c {
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'þ' => out.push_str("th"),
            'ø' => out.push('o'),
            'đ' | 'ð' => out.push('d'),
            'ł' => out.push('l'),
            'ħ' => out.push('h'),
            'ı' => out.push('i'),
            c if c.is_ascii_alphanumeric() => out.push(c),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_words_plus_client() {
        for (title, expected) in [
            ("Pet Store", "pet-store-client"),
            ("Pet Store Client", "pet-store-client"),
            ("PetStoreClient", "pet-store-client"),
            ("Client Portal", "client-portal-client"),
            ("2Checkout API", "2-checkout-api-client"),
            ("Café Menu", "cafe-menu-client"),
            ("Re\u{301}sume\u{301} API", "resume-api-client"),
            ("ÉCOLE Élèves", "ecole-eleves-client"),
            ("Ærø Straße", "aero-strasse-client"),
            ("ŒUVRE Łódź", "oeuvre-lodz-client"),
            ("日本 Pets", "pets-client"),
            ("", "api-client"),
            (" - ", "api-client"),
            ("日本", "api-client"),
            ("Client", "api-client"),
        ] {
            assert_eq!(client_name(title).kebab(), expected, "{title:?}");
        }
    }
}
