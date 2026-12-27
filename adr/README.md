# Architecture decision records

These records explain choices that constrain future changes. The [IR contract](../docs/ir.md)
and [plugin guide](../docs/writing-a-plugin.md) specify the detailed behavior.
See the [authoring guide](AGENTS.md) when a decision changes.

A file's prefix names the part of geirs the decision constrains. Pipeline stages
come first, then the plugin layer, then single-language backends.

## Pipeline

- `loader` · [The loader preserves the input needed for diagnostics](loader-own-model-and-yaml.md)
- `loader` · [The loader bundles local references before normalization](loader-external-refs.md)
- `normalize` · [The normalizer chooses the wire representation of a union](normalize-union-classification.md)
- `normalize` · [An `allOf` merge keeps `required`, annotations and `false`](normalize-allof-merge.md)
- `normalize` · [Union membership can fix a model’s tag value](normalize-fixed-tag-fields.md)
- `normalize` · [An integer with `minimum: 0` is unsigned, unless the config turns that off](normalize-unsigned-from-minimum.md)
- `ir` · [Plugins consume a versioned intermediate representation](ir-versioned-intermediate-representation.md)
- `ir` · [Enums and tagged unions are closed by default](ir-closed-enums-and-unions.md)
- `ir` · [Streaming is part of the response type](ir-streaming-responses.md)
- `ir` · [A tuple is a fixed-length array type of its own](ir-tuples.md)
- `diagnostics` · [Report unsupported wire semantics during generation](diagnostics-errors-not-drops.md)
- `config` · [Each target owns an output directory](config-one-out-per-target.md)
- `config` · [Each extension owns its configuration namespace](config-extension-options.md)

## Plugins

- `plugin` · [Model and transport backends meet through a codec contract](plugin-language-model-transport.md)
- `plugin` · [Users can override versioned templates at generation time](plugin-minijinja-templates.md)
- `plugin` · [Generated packages carry their own runtime helpers](plugin-inlined-runtime.md)
- `plugin` · [Generated helpers live in a model runtime and a transport runtime file](plugin-transport-runtime-file.md)
- `plugin` · [Generated expressions retain model references until rendering](plugin-structured-type-expressions.md)
- `plugin` · [Share request planning where transports make the same choices](plugin-shared-request-plan.md)
- `plugin` · [The default package name is the spec title plus `client`](plugin-default-package-names.md)
- `plugin` · [Generated model imports stay stable as files split](plugin-models-split-per-unit.md)
- `plugin` · [Backends publish the names they declare](plugin-declared-names-as-data.md)
- `plugin` · [Fixtures pin untagged decoding with authored round-trip cases](plugin-authored-decode-cases.md)

## Language backends

- `go` · [Generated Go clients use a single JSON dialect](go-json-v2.md)
- `java` · [Java models carry generated Jackson tree codecs, not data-binding annotations](java-jackson-tree-codecs.md)
- `python` · [Python models without pydantic are dataclasses, not `TypedDict`s](python-dataclasses-not-typeddict.md)
- `python` · [Python fields keep a builtin's name unless the class body needs it](python-field-names.md)
- `python` · [Generated Python passes ty with its strict rules and `mypy --strict`](python-type-checkers.md)

## Former numbered files

Records used to carry a number. Older links, commits and issues use these names.

| Former file | Now |
|---|---|
| `0001-generator-in-rust.md` | retired, see [`AGENTS.md`](../AGENTS.md) |
| `0002-own-ir.md` | [ir-versioned-intermediate-representation](ir-versioned-intermediate-representation.md) |
| `0003-language-model-transport.md` | [plugin-language-model-transport](plugin-language-model-transport.md) |
| `0004-minijinja.md` | [plugin-minijinja-templates](plugin-minijinja-templates.md) |
| `0005-inlined-runtime.md` | [plugin-inlined-runtime](plugin-inlined-runtime.md) |
| `0006-open-enums-unions.md` | [ir-closed-enums-and-unions](ir-closed-enums-and-unions.md) |
| `0007-inferred-discriminators.md` | [normalize-union-classification](normalize-union-classification.md) |
| `0008-errors-not-drops.md` | [diagnostics-errors-not-drops](diagnostics-errors-not-drops.md) |
| `0009-loader-and-yaml.md` | [loader-own-model-and-yaml](loader-own-model-and-yaml.md) |
| `0010-python-dataclasses-not-typeddict.md` | [python-dataclasses-not-typeddict](python-dataclasses-not-typeddict.md) |
| `0011-java-jackson-tree-codecs.md` | [java-jackson-tree-codecs](java-jackson-tree-codecs.md) |
| `0012-shared-plugin-helpers.md` | folded into [plugin-shared-request-plan](plugin-shared-request-plan.md) |
| `0013-streaming-responses.md` | [ir-streaming-responses](ir-streaming-responses.md) |
| `0014-external-refs.md` | [loader-external-refs](loader-external-refs.md) |
| `0015-allof-polymorphism.md` | folded into [normalize-union-classification](normalize-union-classification.md) |
| `0016-tuples.md` | [ir-tuples](ir-tuples.md) |
| `0017-extension-options.md` | [config-extension-options](config-extension-options.md) |
| `0018-narrowing-keywords.md` | folded into [diagnostics-errors-not-drops](diagnostics-errors-not-drops.md) |
| `0019-fixed-tag-fields.md` | [normalize-fixed-tag-fields](normalize-fixed-tag-fields.md) |
| `0020-structured-type-expressions.md` | [plugin-structured-type-expressions](plugin-structured-type-expressions.md) |
| `0021-one-request-plan.md` | [plugin-shared-request-plan](plugin-shared-request-plan.md) |
| `0022-models-split-per-unit.md` | [plugin-models-split-per-unit](plugin-models-split-per-unit.md) |
| `0023-unsigned-integers-from-minimum.md` | [normalize-unsigned-from-minimum](normalize-unsigned-from-minimum.md) |
| `0024-response-header-facts.md` | retired, see the [IR contract](../docs/ir.md) |
| `0025-features-computed.md` | retired, see the [IR contract](../docs/ir.md) |
| `0026-ir-vocabulary.md` | retired, see the [IR contract](../docs/ir.md) |
| `0027-generated-header.md` | retired, see the [plugin guide](../docs/writing-a-plugin.md) |
| `0028-config-error-causes.md` | retired, see `geirs-config` |
| `0029-pairwise-option-sets.md` | retired, see the [plugin guide](../docs/writing-a-plugin.md) |
| `0030-one-check-session.md` | retired, see the [plugin guide](../docs/writing-a-plugin.md) |
| `0031-go-json-v2.md` | [go-json-v2](go-json-v2.md) |
| `0032-one-out-per-target.md` | [config-one-out-per-target](config-one-out-per-target.md) |
| `0033-python-type-checkers.md` | [python-type-checkers](python-type-checkers.md) |
| `0034-declared-names-as-data.md` | [plugin-declared-names-as-data](plugin-declared-names-as-data.md) |
