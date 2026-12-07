# Contributing to geirs

Thanks for your interest in geirs! Bug reports, spec samples that break the
generator, documentation fixes and new plugins are all welcome. This guide
covers how to report a problem, set up a checkout and get a change merged.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Contents

- [Reporting a bug](#reporting-a-bug)
- [Asking for a feature](#asking-for-a-feature)
- [Setting up a checkout](#setting-up-a-checkout)
- [The definition of done](#the-definition-of-done)
- [Where things live](#where-things-live)
- [Common changes](#common-changes)
- [Rules of the codebase](#rules-of-the-codebase)
- [Commits and pull requests](#commits-and-pull-requests)
- [Releases](#releases)
- [AI-assisted contributions](#ai-assisted-contributions)
- [License](#license)

## Reporting a bug

Open an issue with the **Bug report** template. The most useful report has:

- the output of `geirs --version`;
- the `[[targets]]` entry from your `geirs.toml` (language, models,
  transport, options);
- the **smallest spec that reproduces the problem**. `geirs lint
  openapi.yaml -v` often points at the construct; cut the spec down to that
  schema or operation. Please remove anything private from a real spec
  first;
- what geirs did (the diagnostic, or an excerpt of the generated code and
  the compiler or linter error) and what you expected.

Do not report security problems in issues. Follow
[SECURITY.md](SECURITY.md) instead.

## Asking for a feature

Open an issue with the **Feature request** template before writing a large
change (a new language, model or transport backend, a new `geirs.toml`
key, a change to the IR, the intermediate representation that plugins
read), so that we can agree on the design first. Small fixes can go
straight to a pull request.

When geirs cannot generate part of an OpenAPI spec, it reports an error
instead of leaving that part out. If `geirs lint` rejects something your
spec needs, ask for it with the **OpenAPI support** template.

## Setting up a checkout

You need Rust only; the toolchain is pinned in
[`rust-toolchain.toml`](rust-toolchain.toml) and `rustup` installs it on the
first `cargo` command.

```bash
git clone https://github.com/geirs-dev/geirs
cd geirs
cargo build
cargo install cargo-insta        # snapshot review (`cargo insta …`)
cargo run -p geirs -- generate fixtures/specs/enums/openapi.yaml -l rust -o /tmp/x
```

Each language crate also compiles, lints and runs the code it generates.
Those checks take minutes, so they are **opt-in**: set
`GEIRS_TOOLCHAIN_TESTS_<LANG>=1` (`RUST`, `PYTHON`, `GO`, `SWIFT`,
`TYPESCRIPT`, `KOTLIN`, `JAVA`) for the languages you touch, or
`GEIRS_TOOLCHAIN_TESTS=1` for all of them:

```bash
GEIRS_TOOLCHAIN_TESTS_PYTHON=1 cargo test -p geirs-lang-python
```

An opted-in check **skips** when the language's toolchain is not
installed. With `GEIRS_REQUIRE_TOOLCHAINS=1` it fails instead. CI sets
that variable, which also opts every language in.

Install the tools for the languages you touch. CI uses these versions
([`.github/workflows/ci.yml`](.github/workflows/ci.yml)):

| Language | Tools |
|---|---|
| Rust | the pinned toolchain (with `clippy`) |
| Python | [`uv`](https://docs.astral.sh/uv/) (provides Python 3.11–3.13), `ruff`, `ty`, `mypy` |
| Go | Go 1.27 |
| TypeScript | Node.js 22 and npm |
| Swift | Swift 6.0 |
| Kotlin | JDK 21 and Gradle 8.14 |
| Java | JDK 21 and Maven |

## The definition of done

Every change must pass, from the repository root:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo insta test --workspace --check      # no pending snapshots
```

CI runs the same checks, plus one job per language with its toolchain
installed. To run just one language's tests, toolchain checks included:
`GEIRS_TOOLCHAIN_TESTS_<LANG>=1 cargo test -p geirs-lang-<lang>`.

Snapshots: a change to the IR or to generated code changes snapshot files.
Review them with `cargo insta test -p <crate> --review` and commit the
accepted `.snap` files, never `.snap.new` ones. A snapshot diff is part of
the review: it shows exactly what the change does to generated clients.

Generated docs: `docs/config.md` and `docs/support-matrix.md` are generated
from the code. After changing a config key, an option or a capability, run
`GEIRS_UPDATE_DOCS=1 cargo test -p geirs --test docs` and commit the result.

## Where things live

The pipeline is **loader** (`geirs-openapi`) → **normalizer**
(`geirs-normalize`) → **IR** (`geirs-core`) → **plugins** (`geirs-plugin`:
a language, a model backend and a transport backend per target) → files.
Plugins never see raw OpenAPI.

[`AGENTS.md`](AGENTS.md) has the crate map and the full command list, and
is the best starting point for humans too. Then, depending on the change:

- [`docs/ir.md`](docs/ir.md): the IR contract and the diagnostic codes;
- [`docs/writing-a-plugin.md`](docs/writing-a-plugin.md): the plugin
  traits, the codec contract and the tests a plugin needs;
- [`docs/conformance.md`](docs/conformance.md): the conformance scenario
  format and the `geirs-mock` server;
- [`adr/`](adr/README.md): architecture decision records (the
  reasons behind the design).

## Common changes

**A bug in generated code.** Reproduce it with a fixture: the smallest
spec under `fixtures/specs/<name>/openapi.yaml` (with a `geirs.toml` if
it needs options). Fix the template or the backend, and check the
snapshot diff of every language the fix touches.

**A new OpenAPI construct or normalizer rule.** Add a fixture under
`fixtures/specs/` and its IR snapshot
(`crates/geirs-normalize/tests/snapshots/`). If the fixture has
operations, add `conformance/scenarios/<fixture>.yaml` too.

**A new diagnostic code.** Add it to `geirs_core::diag::CODES`, to the
table in `docs/ir.md` §16, and add a fixture under
`fixtures/specs/errors/<case>/` that triggers it; the tests check all
three.

**A new language, model or transport backend.** Open a feature request
first. Then follow [`docs/writing-a-plugin.md`](docs/writing-a-plugin.md):
`crates/geirs-lang-rust` is the reference plugin, and §11 lists the
tests every plugin must have (output snapshots, compile and lint checks,
round-trip and conformance).

**Documentation.** User docs are [`README.md`](README.md), `docs/` and
the website under `site/` (`cd site && npm ci && npm run dev`). Keep
[`site/public/llms.txt`](site/public/llms.txt) and the Claude Code skill
in [`.claude/skills/geirs/`](.claude/skills/geirs/SKILL.md) in step with
the CLI and `docs/config.md`.

## Rules of the codebase

- `#![forbid(unsafe_code)]` everywhere. No `unwrap`/`expect` outside
  tests (clippy enforces it). `thiserror` in libraries, `anyhow` at the CLI
  edge.
- **Determinism**: generated output depends only on the spec and the
  config. Use `IndexMap`/`BTreeMap`, never iterate a `HashMap` into
  output, and write no timestamps or absolute paths.
- **No silent drops**: a construct a backend cannot generate is an error
  diagnostic ([diagnostics-errors-not-drops](adr/diagnostics-errors-not-drops.md)).
- **Clean output**: generated code passes the target language's strictest
  common linters with no warnings turned off. The one exception: code that
  uses an item the spec marks deprecated may allow that deprecation
  warning.
- **Contracts** (the IR, the plugin traits and `CodecContract`, the
  `geirs.toml` schema, the round-trip and conformance formats) change only
  with an agreed design; a change to the IR bumps `IR_VERSION` and updates
  every plugin in the same pull request.
- A release ([Releases](#releases)) publishes the runtime crates to
  crates.io, tags `vX.Y.Z` and creates the GitHub release with prebuilt
  binaries. `geirs-testkit` and `geirs-mock` stay `publish = false`. The
  site deploys to GitHub Pages from `main`.
- **Writing**: prose uses American spelling (serialize, behavior, color,
  canceled). This covers docs, ADRs, the site, code comments, the CLI's
  messages and the comments and docs of generated code. Names from code
  and libraries keep their own spelling (`Phase::Behaviour`,
  `behaviour.py`, Python's `CancelledError`, Java's `isCancelled()`).
  `geirs` is always in lowercase. Shell examples use ` ```bash ` fences.

## Commits and pull requests

- Branch from `main` and keep each pull request to one topic.
- Pull requests are squash-merged: the title becomes the commit subject and
  the changelog line, so write it for users. It follows
  [Conventional Commits](https://www.conventionalcommits.org/),
  `type(scope)!: subject`, and a check fails the pull request otherwise:
  - type: `feat` (new feature), `fix`, `perf` (these three reach the
    changelog), `docs`, `refactor`, `test`, `build`, `ci`, `chore`,
    `revert`;
  - scope, optional: `cli`, `config`, `openapi`, `ir`, `normalize`,
    `plugin`, `registry`, `testkit`, `mock`, a language (`rust`, `python`,
    `go`, `typescript`, `swift`, `kotlin`, `java`), `site`, `deps`,
    `release`;
  - subject: imperative, lowercase first letter, no final period, under
    72 characters. `feat(python): generate aiohttp clients`,
    `fix(go): quote reserved field names`.
- A change that breaks generated code, `geirs.toml` or the plugin contract
  takes a `!` (`feat(ir)!: add TagStyle::External`) and a line
  `BREAKING CHANGE: <what to do>` in the description. The changelog prints it
  under the entry.
- Do not edit `CHANGELOG.md`: it is generated at release time.
- Fill in the pull request template; link the issue it closes with
  `Closes #123` at the start of a line. The changelog links the issue.
- A maintainer reviews every pull request. Expect questions about the
  snapshot diff and the tests. If a change to generated code has no
  fixture that exercises it, the maintainer will ask you to add one.

## Releases

[release-plz](https://release-plz.dev) (`release-plz.toml`) keeps a release
pull request open on `main`. That pull request:

- bumps the version;
- adds the new `CHANGELOG.md` section, with the headings Breaking changes,
  Features, Bug fixes and Performance. Each pull request gets one line,
  grouped by scope, with its author, its link and the issues it closes.

Reword the section in that pull request if needed. Merging it:

- publishes every runtime crate to crates.io at the new version, through
  trusted publishing (each crate trusts `release-plz.yml` in this
  repository, so no token is stored);
- tags `vX.Y.Z` and creates the GitHub release as a draft, with the section
  as its body;
- runs `release.yml` (cargo-dist) on that tag, which attaches the binaries
  and the shell and PowerShell installers, then publishes the release.

A version with a pre-release part (`0.2.0-rc.1`) becomes a GitHub
pre-release. After changing `dist-workspace.toml`, run `dist generate` to
re-create `release.yml`.

## AI-assisted contributions

Much of geirs was built with coding agents, and AI-assisted contributions
are welcome. [`AGENTS.md`](AGENTS.md) is written for them. You are still
the author: read and understand every line you submit, run the
definition of done yourself, and say in the pull request what was
generated if it matters for the review. Do not put model names in commits
or code.

## License

geirs is licensed under either of [Apache-2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT), at your option. Unless you state otherwise, any
contribution you submit is dual licensed as above (section 5 of the Apache
license), with no additional terms or conditions.

Templates and runtime helpers end up in users' generated code, which carries
no license obligations (see [Generated code](README.md#generated-code)). By
contributing to them you agree to that exception too.
