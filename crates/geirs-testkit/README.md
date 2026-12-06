# geirs-testkit

Test helpers shared by the [geirs](https://github.com/geirs-dev/geirs)
workspace. It is not published. The published crates use it only as a
dev-dependency.

| Module | What |
|---|---|
| (root) | fixture discovery and the IR snapshot format |
| `conformance` | driver steps shared by every language: fixture lookup, scenario file, runner summary, tally |
| `generate` | normalize a fixture, generate a target, output (tree) snapshots |
| `mock` | run `geirs-mock` as a child process |
| `toolchain` | opt a language's toolchain checks in (`GEIRS_TOOLCHAIN_TESTS[_<LANG>]`); detect a toolchain, skip or fail per `GEIRS_REQUIRE_TOOLCHAINS`; run check commands |
| `roundtrip` | the language-neutral round-trip case format and its generator |
| `scenario` | the conformance scenario format (`conformance/scenarios/*.yaml`) |
| `views` | the view-schema check: a template and its view agree on top-level keys, then the template renders |

**Fixtures** live in `fixtures/specs/<name>/openapi*.{yaml,yml,json}`. Each
directory holds one feature. It can hold an optional `geirs.toml` whose
`[filter]` and `[names]` apply to every spec in it. Error fixtures live under
`fixtures/specs/errors/<name>/`.

**IR snapshots** (`ir_snapshot`) are pretty JSON of the form
`{"diagnostics": [...], "ir": {...}}`. The intermediate representation (IR)
in `ir` is `null` when there are errors. Review changes with
`cargo insta test -p <crate> --review`.

The compile, round-trip, behavior and conformance tests run only when you
opt in:

- Set `GEIRS_TOOLCHAIN_TESTS_<LANG>=1` for one language. A language's own
  variable wins over the general one.
- Set `GEIRS_TOOLCHAIN_TESTS=1` for all languages.
- Set `GEIRS_REQUIRE_TOOLCHAINS=1` (CI does) to opt every language in. A
  missing compiler then fails the tests instead of skipping them.
