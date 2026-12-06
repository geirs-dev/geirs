//! Conformance helpers the session and the runners share.
//!
//! A runner prints `<label>: N passed, M failed` as its last line (`total`
//! for Kotlin, `<mode> <spec>` for Python); [`Summary::parse`] reads it.

use serde_json::Value;

use crate::scenario::ScenarioFile;

/// `file` as JSON without the scenarios whose `<spec>/<name>` is in
/// `skips`, and the ids dropped.
///
/// # Panics
///
/// When `file` does not serialize to the scenario-file shape.
pub fn without_skipped(file: &ScenarioFile, skips: &[&str]) -> (Value, Vec<String>) {
    let mut json = serde_json::to_value(file).unwrap_or_else(|e| panic!("{e}"));
    let all = json["scenarios"].as_array().cloned().unwrap_or_default();
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    for s in all {
        let id = format!("{}/{}", file.spec, s["name"].as_str().unwrap_or_default());
        if skips.contains(&id.as_str()) {
            skipped.push(id);
        } else {
            kept.push(s);
        }
    }
    json["scenarios"] = Value::Array(kept);
    (json, skipped)
}

/// A runner's `N passed, M failed` summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub passed: usize,
    pub failed: usize,
}

impl Summary {
    /// Reads `<anything>: N passed, M failed`.
    pub fn parse(line: &str) -> Option<Self> {
        let (_, rest) = line.split_once(": ")?;
        let (passed, rest) = rest.split_once(" passed, ")?;
        let failed = rest.strip_suffix(" failed")?;
        Some(Self {
            passed: passed.parse().ok()?,
            failed: failed.parse().ok()?,
        })
    }

    /// The summary on the last line of `stdout`.
    pub fn last_of(stdout: &str) -> Option<Self> {
        stdout.lines().last().and_then(Self::parse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_runner_summary_forms() {
        let want = Some(Summary {
            passed: 12,
            failed: 0,
        });
        assert_eq!(Summary::parse("petstore: 12 passed, 0 failed"), want);
        assert_eq!(Summary::parse("total: 12 passed, 0 failed"), want);
        assert_eq!(Summary::parse("async acme: 12 passed, 0 failed"), want);
        assert_eq!(
            Summary::parse("x: 3 passed, 2 failed"),
            Some(Summary {
                passed: 3,
                failed: 2
            })
        );
    }

    #[test]
    fn rejects_other_lines() {
        assert_eq!(Summary::parse(""), None);
        assert_eq!(Summary::parse("FAIL a/b: nope"), None);
        assert_eq!(Summary::parse("x: many passed, 0 failed"), None);
    }

    #[test]
    fn reads_the_last_line_only() {
        assert_eq!(Summary::last_of("a: 1 passed, 0 failed\nnoise"), None);
        assert_eq!(
            Summary::last_of("noise\na: 1 passed, 0 failed\n"),
            Some(Summary {
                passed: 1,
                failed: 0
            })
        );
    }
}
