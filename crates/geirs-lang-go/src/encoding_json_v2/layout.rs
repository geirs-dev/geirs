//! The model files of a Go target: one `models_<stem>.go` per unit of the
//! shared split plan ([`geirs_plugin::layout::partition`]), named after the
//! unit's root type. Go cannot nest a package's files, so they all sit at
//! the package root.

use std::collections::BTreeSet;

use geirs_core::{Name, TypeId};
use geirs_plugin::EmitCtx;
use geirs_plugin::layout::partition;

/// Every model file name starts with this.
pub const FILE_PREFIX: &str = "models_";

/// `$GOOS` values `go build` reads from a file name (`go/build`'s `knownOS`).
const KNOWN_OS: &[&str] = &[
    "aix",
    "android",
    "darwin",
    "dragonfly",
    "freebsd",
    "hurd",
    "illumos",
    "ios",
    "js",
    "linux",
    "nacl",
    "netbsd",
    "openbsd",
    "plan9",
    "solaris",
    "wasip1",
    "windows",
    "zos",
];

/// `$GOARCH` values `go build` reads from a file name (`knownArch`).
const KNOWN_ARCH: &[&str] = &[
    "386",
    "amd64",
    "amd64p32",
    "arm",
    "armbe",
    "arm64",
    "arm64be",
    "loong64",
    "mips",
    "mipsle",
    "mips64",
    "mips64le",
    "mips64p32",
    "mips64p32le",
    "ppc",
    "ppc64",
    "ppc64le",
    "riscv",
    "riscv64",
    "s390",
    "s390x",
    "sparc",
    "sparc64",
    "wasm",
];

/// `(file stem, type ids)` per unit, in order; the file is
/// `models_<stem>.go`.
pub fn layout(cx: &EmitCtx) -> Vec<(String, Vec<TypeId>)> {
    let ids: Vec<TypeId> = cx
        .ir
        .types
        .keys()
        .filter(|id| cx.type_override(id).is_none())
        .cloned()
        .collect();
    let mut taken = BTreeSet::new();
    partition(cx.ir, &ids)
        .into_iter()
        .map(|unit| {
            let name = cx
                .ir
                .types
                .get(&unit.root)
                .map_or_else(|| Name::new(unit.root.as_str()), |d| d.name.clone());
            (unique_stem(&mut taken, &name.snake()), unit.types)
        })
        .collect()
}

/// `true` when `go build` would not compile `models_<stem>.go` everywhere:
/// a test file (`_test`) or one limited by a trailing `_<GOOS>`, `_<GOARCH>`
/// or `_<GOOS>_<GOARCH>` element.
fn is_hazard(stem: &str) -> bool {
    let last = stem.rsplit('_').next().unwrap_or(stem);
    last == "test" || KNOWN_OS.contains(&last) || KNOWN_ARCH.contains(&last)
}

/// A stem no earlier unit took (compared case-insensitively, for case-folding
/// file systems), safe as a file name: `base`, else `base_2`, `base_3`...;
/// a hazardous one gets `_type` appended.
fn unique_stem(taken: &mut BTreeSet<String>, base: &str) -> String {
    let base = if base.is_empty() { "model" } else { base };
    let mut n = 1usize;
    loop {
        let mut stem = if n == 1 {
            base.to_owned()
        } else {
            format!("{base}_{n}")
        };
        if is_hazard(&stem) {
            stem.push_str("_type");
        }
        if taken.insert(stem.to_lowercase()) {
            return stem;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_constraint_and_test_names_are_guarded() {
        let mut taken = BTreeSet::new();
        for (base, want) in [
            ("api_linux", "api_linux_type"),
            ("foo_test", "foo_test_type"),
            ("windows", "windows_type"),
            ("x_arm64", "x_arm64_type"),
            ("linux_amd64", "linux_amd64_type"),
            ("order", "order"),
            ("linux_order", "linux_order"),
            ("", "model"),
        ] {
            assert_eq!(unique_stem(&mut taken, base), want, "{base}");
        }
    }

    #[test]
    fn stems_are_unique_ignoring_case() {
        let mut taken = BTreeSet::new();
        assert_eq!(unique_stem(&mut taken, "page"), "page");
        assert_eq!(unique_stem(&mut taken, "Page"), "Page_2");
        assert_eq!(unique_stem(&mut taken, "page"), "page_3");
        assert_eq!(unique_stem(&mut taken, "api_linux"), "api_linux_type");
        assert_eq!(
            unique_stem(&mut taken, "API_linux_type"),
            "API_linux_type_2"
        );
    }
}
