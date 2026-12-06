//! The option matrix of a language's toolchain checks, as data.
//!
//! A language declares each target option it checks as an [`Axis`]: a
//! list of values, each a TOML fragment of `[targets.options]` (`""` is the
//! default). An option that exists only on a client (Java `async`) is a
//! client axis: a unit without a client takes its default. [`option_sets`]
//! turns the axes into a few option sets that hold every pair of values of
//! two axes at least once (a pairwise covering array). [`plan`] then gives
//! each fixture one set, and every set to Acme and the fixtures listed as
//! `everywhere`.
//!
//! A bug that needs one fixture and one option set together shows only if
//! [`plan`] draws that pair: list such fixtures in `everywhere`.

use std::collections::BTreeSet;

/// One target option and the values the checks build with.
#[derive(Debug, Clone, Copy)]
pub struct Axis {
    /// Shown in messages (`access`).
    pub name: &'static str,
    /// TOML fragments of `[targets.options]`; the first is the default and
    /// is usually `""`. Never empty.
    pub values: &'static [&'static str],
}

/// One combination of axis values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionSet {
    /// `0` for the set of every first value, then `1`, `2`, ….
    pub id: usize,
    /// The chosen value of each axis, in axis order, the client axes last.
    pub values: Vec<&'static str>,
    /// Index of the first client axis in `values`.
    pub client_from: usize,
}

impl OptionSet {
    /// The `[targets.options]` body: the non-empty values, one per line.
    pub fn options(&self) -> String {
        self.values
            .iter()
            .filter(|v| !v.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The set a unit without a client is built with: every client axis
    /// at its default.
    #[must_use]
    pub fn without_client(&self) -> OptionSet {
        let mut set = self.clone();
        for v in &mut set.values[self.client_from..] {
            *v = "";
        }
        set
    }

    /// `""` for set 0, else `{sep}o{id}`, for package and module names.
    pub fn suffix(&self, sep: &str) -> String {
        if self.id == 0 {
            String::new()
        } else {
            format!("{sep}o{}", self.id)
        }
    }
}

/// Option sets that hold every value of every axis, and every pair of
/// values of two different axes, at least once. Set 0 takes every axis's
/// first value. `client_axes` follow `axes` in each set's values.
/// Deterministic.
///
/// # Panics
///
/// When an axis has no value, or a client axis's first value is not `""`.
pub fn option_sets(axes: &[Axis], client_axes: &[Axis]) -> Vec<OptionSet> {
    for a in client_axes {
        assert_eq!(
            a.values.first(),
            Some(&""),
            "client axis `{}` must default to \"\"",
            a.name
        );
    }
    let all: Vec<&Axis> = axes.iter().chain(client_axes).collect();
    let sizes: Vec<usize> = all
        .iter()
        .map(|a| {
            assert!(!a.values.is_empty(), "axis `{}` has no value", a.name);
            a.values.len()
        })
        .collect();
    covering_rows(&sizes)
        .into_iter()
        .enumerate()
        .map(|(id, row)| OptionSet {
            id,
            values: row
                .iter()
                .zip(&all)
                .map(|(&v, axis)| axis.values[v])
                .collect(),
            client_from: axes.len(),
        })
        .collect()
}

/// Rows of value indices covering every value pair of two axes. Row 0 is
/// all zeros; each next row starts from the first uncovered pair and gives
/// every other axis the value that covers the most uncovered pairs (the
/// lowest index on a tie).
fn covering_rows(sizes: &[usize]) -> Vec<Vec<usize>> {
    let n = sizes.len();
    let mut uncovered = BTreeSet::new();
    for a in 0..n {
        for b in a + 1..n {
            for va in 0..sizes[a] {
                for vb in 0..sizes[b] {
                    uncovered.insert((a, va, b, vb));
                }
            }
        }
    }
    // One axis alone: every value still needs a row.
    let mut singles: BTreeSet<(usize, usize)> = (0..n)
        .flat_map(|a| (0..sizes[a]).map(move |v| (a, v)))
        .collect();
    let mut rows = Vec::new();
    let mut row = vec![0; n];
    loop {
        for a in 0..n {
            singles.remove(&(a, row[a]));
            for b in a + 1..n {
                uncovered.remove(&(a, row[a], b, row[b]));
            }
        }
        rows.push(row);
        let mut next: Vec<Option<usize>> = vec![None; n];
        if let Some(&(a, va, b, vb)) = uncovered.iter().next() {
            next[a] = Some(va);
            next[b] = Some(vb);
        } else if let Some(&(a, va)) = singles.iter().next() {
            next[a] = Some(va);
        } else {
            break;
        }
        for c in 0..n {
            if next[c].is_some() {
                continue;
            }
            let gain = |v: usize| {
                next.iter()
                    .enumerate()
                    .filter_map(|(d, x)| x.map(|x| (d, x)))
                    .filter(|&(d, x)| {
                        let key = if d < c { (d, x, c, v) } else { (c, v, d, x) };
                        uncovered.contains(&key)
                    })
                    .count()
            };
            next[c] = (0..sizes[c]).max_by(|&x, &y| gain(x).cmp(&gain(y)).then(y.cmp(&x)));
        }
        row = next.into_iter().map(|v| v.unwrap_or(0)).collect();
    }
    rows
}

/// The fixtures that most option values change, built on every option set
/// next to Acme: client shapes, enums, nullable forms and tuples.
pub const EVERYWHERE: &[&str] = &["client-shapes", "enums", "nullable-matrix", "tuples"];

/// The (item, option set) pairs to build. Acme and the items named in
/// `everywhere` get every set. Every other item gets one set, picked by a
/// stable hash of its name, so adding or removing a fixture never moves
/// another one. `name` gives an item's fixture name. Items keep their
/// order, and an everywhere item's sets follow in id order.
pub fn plan<'a, T>(
    items: &'a [T],
    name: impl Fn(&T) -> &str,
    sets: &'a [OptionSet],
    everywhere: &[&str],
) -> Vec<(&'a T, &'a OptionSet)> {
    let mut out = Vec::new();
    for item in items {
        let n = name(item);
        if n == "acme" || everywhere.contains(&n) {
            out.extend(sets.iter().map(|s| (item, s)));
        } else if let Some(set) = sets.get(stable_hash(n) % sets.len().max(1)) {
            out.push((item, set));
        }
    }
    out
}

/// FNV-1a: the same value on every platform and run.
fn stable_hash(s: &str) -> usize {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    usize::try_from(h % (1 << 31)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covers_every_pair(axes: &[Axis], sets: &[OptionSet]) {
        for (a, x) in axes.iter().enumerate() {
            for value in x.values {
                assert!(
                    sets.iter().any(|s| s.values[a] == *value),
                    "{}={value:?} never drawn",
                    x.name
                );
            }
            for (b, y) in axes.iter().enumerate().skip(a + 1) {
                for va in x.values {
                    for vb in y.values {
                        assert!(
                            sets.iter()
                                .any(|s| s.values[a] == *va && s.values[b] == *vb),
                            "{}={va:?} with {}={vb:?} never drawn",
                            x.name,
                            y.name
                        );
                    }
                }
            }
        }
    }

    const JAVA: &[Axis] = &[
        Axis {
            name: "scalars",
            values: &["", "datetime = \"string\"\nuuid = \"string\""],
        },
        Axis {
            name: "jackson",
            values: &["", "jackson = \"2\""],
        },
        Axis {
            name: "builders",
            values: &["", "builders = \"all\"", "builders = \"none\""],
        },
        Axis {
            name: "async",
            values: &["", "async = \"sync\""],
        },
    ];

    #[test]
    fn every_pair_is_drawn_with_few_sets() {
        let sets = option_sets(JAVA, &[]);
        covers_every_pair(JAVA, &sets);
        // The full product is 24; 3 × 2 is the floor for the two largest axes.
        assert!(sets.len() <= 8, "{} sets", sets.len());
        assert_eq!(sets[0].values, ["", "", "", ""]);
        assert_eq!(sets[0].options(), "");
    }

    #[test]
    fn one_axis_gets_every_value() {
        let axes = [Axis {
            name: "nullable",
            values: &["", "nullable = \"generic\""],
        }];
        let sets = option_sets(&axes, &[]);
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[1].options(), "nullable = \"generic\"");
        assert_eq!(sets[1].suffix("-"), "-o1");
        assert_eq!(sets[0].suffix("-"), "");
    }

    #[test]
    fn no_axis_is_one_default_set() {
        let sets = option_sets(&[], &[]);
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].options(), "");
    }

    #[test]
    fn is_deterministic() {
        assert_eq!(option_sets(JAVA, &[]), option_sets(JAVA, &[]));
    }

    #[test]
    fn client_axes_follow_and_drop_without_a_client() {
        let (models, client) = JAVA.split_at(3);
        let sets = option_sets(models, client);
        covers_every_pair(JAVA, &sets);
        let set = sets
            .iter()
            .find(|s| s.values[3] == "async = \"sync\"")
            .unwrap();
        assert_eq!(set.client_from, 3);
        let bare = set.without_client();
        assert_eq!(bare.values[..3], set.values[..3]);
        assert_eq!(bare.values[3], "");
        assert_eq!(bare.id, set.id);
    }

    #[test]
    #[should_panic(expected = "must default")]
    fn a_client_axis_defaults_to_nothing() {
        let axes = [Axis {
            name: "async",
            values: &["async = \"sync\"", ""],
        }];
        option_sets(&[], &axes);
    }

    #[test]
    fn plan_gives_one_stable_set_and_every_set_to_everywhere_fixtures() {
        let sets = option_sets(JAVA, &[]);
        let items = ["a", "acme", "b", "c", "heavy"];
        let pairs = plan(&items, |s| s, &sets, &["heavy"]);
        let of = |pairs: &[(&&str, &OptionSet)], n: &str| -> Vec<usize> {
            pairs
                .iter()
                .filter(|(i, _)| **i == n)
                .map(|(_, s)| s.id)
                .collect()
        };
        let all: Vec<usize> = (0..sets.len()).collect();
        assert_eq!(of(&pairs, "acme"), all);
        assert_eq!(of(&pairs, "heavy"), all);
        for n in ["a", "b", "c"] {
            assert_eq!(of(&pairs, n).len(), 1, "{n}");
        }
        let fewer = ["acme", "c"];
        let again = plan(&fewer, |s| s, &sets, &["heavy"]);
        assert_eq!(
            of(&again, "c"),
            of(&pairs, "c"),
            "removing a fixture moves no other"
        );
    }
}
