## Summary

<!-- What does this change, and why? To close an issue, start a line with
     "Closes #123": the changelog links it.
     The title is the changelog line: `type(scope): subject` (see CONTRIBUTING.md). -->

## Changes

<!-- List the main changes by area (loader, normalizer, IR, a plugin, CLI, docs). -->

-

## Impact on generated code

<!-- Name the languages and backends whose output changes. Point reviewers at
     the snapshot diffs that matter. Write "None" if the output is unchanged. -->

## Checklist

- [ ] `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` pass
- [ ] `cargo test --workspace` passes, with the toolchains of the languages I touched installed
- [ ] I reviewed snapshots with `cargo insta` and committed no `.snap.new` files
- [ ] A new construct, rule or diagnostic has a fixture under `fixtures/specs/` (and a conformance scenario if it has operations)
- [ ] A config, option or capability change has run `GEIRS_UPDATE_DOCS=1 cargo test -p geirs --test docs`
- [ ] The title is `type(scope): subject` and reads well as a changelog line. A breaking change has `!` and a `BREAKING CHANGE:` line below
- [ ] I updated the docs that the change affects (`docs/`, `site/`, `site/public/llms.txt`, `.claude/skills/geirs/`)
- [ ] The change leaves the contracts alone (IR, plugin traits, `geirs.toml` schema, test formats), or an issue agreed it
