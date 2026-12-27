# AGENTS.md

Guide for agents and humans who work in this repository. There is no
`CLAUDE.md`; this file replaces it.

## What this is

`geirs` generates typed API clients (models and operations) from OpenAPI
3.0 and 3.1. It targets Rust, Python, Go, TypeScript, Swift, Kotlin and Java.
Each target uses a language plugin, a model backend and a transport backend.

Before you change an area, read the architecture decision records (ADRs) in
[`adr/`](adr/README.md) that cover it, then the code. Open work and contract
change requests are GitHub issues.

Pipeline:

1. **Loader** (`geirs-openapi`) reads the spec.
2. **Normalizer** (`geirs-normalize`, 8 passes) cleans it up.
3. **IR** (`geirs-core`), the intermediate representation, holds the result.
4. **Plugins** (`geirs-plugin`) turn the IR into files. Each target has a
   language, a model backend and a transport backend.

Plugins never see raw OpenAPI. The contracts live in
[`docs/ir.md`](docs/ir.md) (IR), [`docs/writing-a-plugin.md`](docs/writing-a-plugin.md)
(plugins) and [`docs/conformance.md`](docs/conformance.md) (conformance format).

## Crate map

| Crate | Role |
|---|---|
| `crates/geirs` | package and binary `geirs` (`cargo install --locked --path crates/geirs`): `init`, `generate`, `check`, `plugins [<lang>] [--json]`, `templates eject`, `ir dump`, `ir schema`, `lint`, `config schema` |
| `crates/geirs-config` | `geirs.toml` schema (serde + schemars), path resolution, `[names]` key parsing |
| `crates/geirs-openapi` | loader: JSON/YAML → typed model with JSON pointers; `$ref` parsing (`pointer.rs`) |
| `crates/geirs-core` | IR types, `IR_VERSION`, `Name` splitting, diagnostics + code registry, `FeatureSet`, traversal helpers |
| `crates/geirs-normalize` | passes: `resolve` (1), `nullable` (2), `allof` (3), `unions` (4), `hoist` (5), `filter` (6), `overrides` (7), `validate` (8); `lower`/`operations` drive 2–5 per schema; `retarget` applies a target's edits and restores the invariants |
| `crates/geirs-plugin` | plugin traits, `CodecContract`, `EmitCtx`, options merging/validation, templates (minijinja), capability check, `generate()` pipeline, `Output` + `write_output` (manifest, stale cleanup); shared helpers `docs`, `client`, `layout`, `with_emit_ctx` |
| `crates/geirs-lang-rust` | reference plugin: Rust language + `serde` model backend (templates in `templates/`) |
| `crates/geirs-lang-kotlin` | Kotlin language (Android and the JVM: a Gradle module) + `kotlinx-serialization` model backend + `okhttp` transport (`src/okhttp/`); the toolchain session (`tests/toolchain.rs`) needs a JDK and `gradle` |
| `crates/geirs-registry` | static registry: `languages()`, `extensions()`, `geirs plugins` report |
| `crates/geirs-testkit` | fixtures, IR snapshots, `generate` (output snapshots: `snapshot_fixtures`, codec tests: `with_codec`, scratch dirs), `toolchain` (skip/fail), `session` (one toolchain session per language), `matrix` (pairwise option sets), `mock` (geirs-mock child), `roundtrip` (case format + generator), `scenario` (conformance format) |
| `crates/geirs-mock` | binary `geirs-mock`: serves `conformance/scenarios`, reports mismatches |
| `conformance/scenarios/` | one scenario file per spec with operations (+ Acme) |
| `plugins/geirs/` | agent plugin for *users* of geirs: one skill (quickstart, pitfalls), with a manifest for Claude Code (`.claude-plugin/plugin.json`) and one for Codex (`plugin.json`). Its `README.md` is the listing text in Anthropic's plugin directory. The marketplaces that list it are `.claude-plugin/marketplace.json` and `.agents/plugins/marketplace.json`; `.claude/skills/geirs` is a symlink to the skill. The manifests set no `version`, so each commit is an update. Keep the skill in step with the CLI, `docs/config.md` and `site/public/llms.txt` |
| `context7.json` | what Context7 indexes: the user docs only. A new page for plugin authors in `docs/` goes in `excludeFiles` |
| `site/` | website (VitePress): landing page, user guide, and `docs/` served in place; built and deployed to GitHub Pages (geirshq.dev) by `.github/workflows/site.yml`. Not a contract |
| `fixtures/specs/` | one mini spec per feature (+ optional `geirs.toml`), `errors/<code>/` per error code, `acme/` (a synthetic acceptance spec covering every operation shape, not derived from a real API) |

## Commands

```bash
# Definition of done (all must pass)
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo insta test --workspace --check      # no pending snapshots

# Day to day
cargo run -p geirs -- generate -c geirs.toml          # write targets
cargo run -p geirs -- check -c geirs.toml             # exit 1 when committed output is stale
cargo run -p geirs -- plugins --json
cargo run -p geirs -- generate fixtures/specs/enums/openapi.yaml -l rust -o /tmp/x   # no config
GEIRS_UPDATE_DOCS=1 cargo test -p geirs --test docs  # regenerate docs/config.md, docs/support-matrix.md
GEIRS_UPDATE_PLAYGROUND=1 cargo test -p geirs --test playground  # regenerate site/playground/data (needs rustfmt, ruff, go)
dist plan                                           # release dry run (cargo-dist 0.34.0, dist-workspace.toml)
cargo test -p geirs-lang-rust --test compile             # clippy + round-trip on every fixture (~1 min)
cargo insta test -p geirs-lang-rust --review             # output snapshots
cargo run -p geirs -- lint fixtures/specs/acme/openapi.json -v
cargo run -p geirs -- ir dump fixtures/specs/enums/openapi.yaml --pretty
cargo test -p geirs-normalize --test acme          # Acme acceptance
cargo insta test -p geirs-normalize --review       # review snapshot changes
```

IR snapshots: `crates/geirs-normalize/tests/snapshots/<fixture>.snap`.
`fixtures.rs` discovers every `fixtures/specs/**/openapi*.{yaml,yml,json}`.
Output snapshots: `crates/geirs-lang-<x>/tests/snapshots/<fixture>.snap`.

Toolchain checks are opt-in. They are each language's compile, round-trip,
behavior and conformance tests.

- `GEIRS_TOOLCHAIN_TESTS_<LANG>=1` opts in one language. `<LANG>` is `RUST`,
  `PYTHON`, `GO`, `SWIFT`, `TYPESCRIPT`, `KOTLIN` or `JAVA`.
- `GEIRS_TOOLCHAIN_TESTS=1` opts in all languages.
- A language's own variable wins over `GEIRS_TOOLCHAIN_TESTS`. `=0` turns it off.
- Run the checks for the languages your change affects.
- An opted-in check skips when its toolchain is missing, unless
  `GEIRS_REQUIRE_TOOLCHAINS=1`. That variable also opts in every language.
  CI sets it.

```bash
GEIRS_TOOLCHAIN_TESTS_GO=1 cargo test -p geirs-lang-go   # one language
GEIRS_TOOLCHAIN_TESTS=1 cargo test --workspace           # every language (~15 min)
```

## Rules

- Rust 2024, toolchain pinned in `rust-toolchain.toml`; `#![forbid(unsafe_code)]` everywhere.
- `thiserror` in libraries; `anyhow` + the `Diagnostic` renderer at the CLI edge. No `unwrap`/`expect` outside tests (clippy enforces).
- Determinism: `IndexMap`/`BTreeMap`; never iterate a `HashMap` into output; no timestamps or absolute paths in output.
- Unsupported constructs are **error diagnostics**, never silent drops (ADR `diagnostics-errors-not-drops`). New diagnostic code → add it to `geirs_core::diag::CODES` (with its `layer`), regenerate the table in `docs/ir.md` §16 (`GEIRS_UPDATE_DOCS=1 cargo test -p geirs-core`), and add a fixture (tests check all three).
- Each `geirs-lang-*` crate has `conformance` and `roundtrip` modules (test
  runner generators). They sit behind the `test-support` feature, which a
  self dev-dependency enables for the crate's own tests. Keep them out of
  the production build, and gate helpers only they use.
- Every new IR construct or normalizer rule → a fixture under `fixtures/specs/` and a snapshot.
- Generated code passes the target's strictest common linters with no
  suppressions. The one exception is `#[allow(deprecated)]` (or the
  language's equivalent) on code that uses an item the spec marks
  deprecated (`docs/writing-a-plugin.md` §6.2).
- A fixture with operations needs a `conformance/scenarios/<fixture>.yaml`.
- A release publishes every runtime crate to crates.io at the workspace
  version, tags `vX.Y.Z`, and creates the GitHub release with cargo-dist
  binaries (`release-plz.toml`, `dist-workspace.toml`). `geirs-testkit`
  and `geirs-mock` stay `publish = false`; a new crate the CLI depends on
  must be publishable (`cargo publish --workspace --dry-run`), and its
  first version is published by hand, since crates.io trusted publishing
  only covers existing crates. The site deploys to GitHub Pages
  (geirshq.dev) from `main`. Do not add another publish or deploy target
  without the owner's go-ahead.
- Pull request titles follow Conventional Commits (`feat(python): …`; types
  and scopes are in `CONTRIBUTING.md`). They become the changelog. Never edit
  `CHANGELOG.md` by hand: release-plz writes it.
- Commits: small, imperative subjects (`ir: add TagStyle::External`); no model names in commits or code.

## Contracts

The contracts are:

- the IR (`geirs-core`)
- the plugin traits and `CodecContract` (`geirs-plugin`)
- the `geirs.toml` schema (`geirs-config`)
- the round-trip fixture and conformance scenario formats (`geirs-testkit`)

Rules:

- **Do not change a contract as a side effect.** If a contract blocks you,
  open a GitHub issue titled `Contract change: …` (the need, why, the
  smallest change). Work around it locally if you can, and say so in the
  pull request. A change the owner approves lands with an ADR.
- The IR is versioned (`IR_VERSION = 6`). Any change to its serialized shape bumps the version and
  updates every plugin in the same branch, with an ADR.

## Decisions and open work

- A change that sets or changes a design decision adds or edits its ADR in
  the same pull request. [`adr/AGENTS.md`](adr/AGENTS.md) says how to write
  and cite one.
- Work left open (a known gap, a follow-up) becomes a GitHub issue. Link it
  from the pull request.
- The pull request description says what shipped. Nothing in the repository
  records history.
