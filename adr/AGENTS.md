# Writing and citing an architecture decision record

An architecture decision record (ADR) explains one choice that constrains future
changes: what geirs does, why, and which alternatives it turned down. The contract
or guide it links to owns the details. Git keeps earlier versions.

## When to write one

Write or edit a record when reversing a choice would require coordinated changes
across plugins, break a consumer contract, or change which inputs or platforms
geirs supports. A change to a contract (the IR, the plugin traits,
`CodecContract`, the `geirs.toml` schema, the round-trip and conformance formats)
always edits or adds one. A change that follows an existing record needs none.

- **New decision:** add `adr/<prefix>-<slug>.md` and a line to the index in
  [`README.md`](README.md), in the section its prefix belongs to.
- **Changed decision:** edit the record in the same pull request as the code.
  Keep the file name, even when the title changes.
- **Retired decision:** delete the file, remove its index line, and update every
  citation (see below) to the record or contract that now owns the rule.

## File name

`<prefix>-<slug>.md`, lower case, words joined by `-`, with no number.

- **Prefix:** the part of geirs the decision constrains.
  - A single language backend uses the language: `go`, `java`, `kotlin`,
    `python`, `rust`, `swift`, `typescript`.
  - Anything else uses its pipeline stage or layer: `loader`, `normalize`, `ir`,
    `diagnostics`, `config`, `plugin` (rules every plugin follows), `cli`.
- **Slug:** two to five words that name the subject, not the verdict:
  `union-classification`, not `unions-are-tagged`. The title carries the verdict.
- A file name is permanent once merged, because code and docs cite it.

## Shape

```markdown
# <The decision, as one sentence>

- **Status:** Accepted.

One or two short paragraphs: what forced the choice, what geirs does, and the
cost it accepts.
[<Owning contract or guide>](../docs/<file>.md#<anchor>)

## Rejected

- **<Alternative, named by what it does>.** Why it fails, in one or two sentences.
```

- **Status** is `Proposed` while the pull request is open, then `Accepted`.
- **Rejected** lists the alternatives a contributor would plausibly propose again.
  Each one says why it fails. This section is what stops a choice from being
  argued again, so keep it even when the body is short.
- Leave out field lists, commands, test matrices and per-backend instructions.
  Link to the document that owns them.

## Wording

Records follow ISO 24495-1 plain language: the reader finds what they need,
understands it the first time, and can act on it.

- **The title is the decision**, not its topic: "Enums and tagged unions are
  closed by default", not "Enums".
- **Present tense, active voice, the design as it is.** History belongs in git.
- **One idea per sentence**, at most about 25 words. Split a sentence that needs
  a semicolon or a third comma.
- **Each record stands alone.** Define each term and abbreviation at first use.
- **Name what the reader sees:** crates, types, functions, diagnostic codes and
  `geirs.toml` keys, in backticks.
- **Facts only:** no hedging ("might", "should probably"), no praise ("powerful",
  "simply"), no model names.

## Citing a record

Cite a record by its file name without `.md`. Do not cite it by title, which can
change.

- **Between records:** `[normalize-union-classification](normalize-union-classification.md)`.
- **From other Markdown** (docs, READMEs, `AGENTS.md`):
  `[diagnostics-errors-not-drops](../adr/diagnostics-errors-not-drops.md)`, with
  the path relative to the citing file. Pages built into the site link to
  `https://github.com/geirs-dev/geirs/blob/main/adr/<name>.md`.
- **From code comments and templates:** ``ADR `diagnostics-errors-not-drops` ``,
  with no path. Cite one only where the code follows a rule that a reader could
  otherwise "fix".
- **Before renaming or retiring a record**, find its citations with
  `git grep -n '<name>'` and update each one.
