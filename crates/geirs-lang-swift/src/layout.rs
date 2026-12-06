//! The model files of a Swift target: one `Sources/<Module>/Models/<stem>.swift`
//! per unit of the shared split plan ([`geirs_plugin::layout::partition`]).

use std::collections::BTreeSet;

/// Other files of `Sources/<Module>/`: SwiftPM rejects two files with one
/// basename in a module, whatever their directory.
const RESERVED: &[&str] = &["Client", "ModelRuntime", "TransportRuntime"];

/// File stems for unit root type names, in order. A stem is the name; one
/// that equals (ignoring case, for case-insensitive file systems) a reserved
/// file or an earlier stem gets the first free number from 2 appended.
pub fn stems(names: &[String]) -> Vec<String> {
    let mut taken: BTreeSet<String> = RESERVED.iter().map(|r| r.to_lowercase()).collect();
    names
        .iter()
        .map(|name| {
            let stem = std::iter::once(name.clone())
                .chain((2..).map(|i| format!("{name}{i}")))
                .find(|c| !taken.contains(&c.to_lowercase()))
                .unwrap_or_else(|| name.clone());
            taken.insert(stem.to_lowercase());
            stem
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn plain_names_are_kept() {
        assert_eq!(stems(&s(&["Pet", "Owner"])), s(&["Pet", "Owner"]));
    }

    #[test]
    fn reserved_files_are_avoided() {
        assert_eq!(
            stems(&s(&["Client", "ModelRuntime", "TransportRuntime"])),
            s(&["Client2", "ModelRuntime2", "TransportRuntime2"])
        );
    }

    #[test]
    fn case_insensitive_duplicates_are_numbered() {
        assert_eq!(
            stems(&s(&["Pet", "PET", "pet", "Pet2"])),
            s(&["Pet", "PET2", "pet3", "Pet22"])
        );
    }

    #[test]
    fn numbered_stem_does_not_steal_a_later_name() {
        assert_eq!(
            stems(&s(&["Client", "Client2"])),
            s(&["Client2", "Client22"])
        );
    }
}
