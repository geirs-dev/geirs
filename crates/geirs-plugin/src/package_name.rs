//! The default name of a generated package: the spec title plus `client`
//! (ADR `plugin-default-package-names`). Each language applies its own case
//! and digit prefix to these words.

use geirs_core::Name;

/// The title's words without a trailing `client`, or `api` when nothing is
/// left. For names that write the suffix apart (`petstore.client`).
///
/// Only ASCII letters and digits are kept: package registries accept nothing
/// else.
pub fn api_name(title: &str) -> Name {
    let mut words: Vec<String> = Name::new(title)
        .words
        .iter()
        .map(|w| w.chars().filter(char::is_ascii_alphanumeric).collect())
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
            ("Café Menu", "caf-menu-client"),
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
