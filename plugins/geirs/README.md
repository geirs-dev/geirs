# geirs plugin

This plugin teaches your coding agent to use [geirs](https://geirshq.dev). geirs
reads an OpenAPI 3.0 or 3.1 spec and generates a typed API client in Rust,
Python, Go, TypeScript, Swift, Kotlin or Java. The client is plain source code
that you commit to your project.

The plugin holds one skill. The agent loads it when you ask for an API client or
typed models, or when it works on a `geirs.toml` file. With the skill, the agent
can:

- set up `geirs.toml` for your spec and languages
- generate the client, and generate it again when the spec changes
- find what a spec uses that geirs does not support
- add a check to your CI that fails when the client is out of date

## Install

In Claude Code:

```text
/plugin install geirs --marketplace geirs-dev/geirs
```

For Codex and other agents, see the
[guide for coding agents](https://geirshq.dev/guide/agents).

## Example prompts

- Generate a typed Python client from `openapi.yaml` with geirs.
- Add a TypeScript client with zod models to our `geirs.toml`.
- `openapi.yaml` changed. Regenerate the clients and fix the code that uses them.

## What it runs

The plugin contains instructions only. It has no hooks, no MCP server and no
scripts, and it needs no account.

- **The `geirs` command.** The agent runs it in your project. It reads your spec
  and writes the client to the folder you choose. geirs deletes only files that it
  generated earlier. It also runs your language's formatter, such as `rustfmt`
  or `ruff`, on the generated code.
- **Installing geirs.** If `geirs` is missing, the skill gives the agent the
  install commands: the installer from the project's GitHub releases, or
  `cargo install`. You can also
  [install it yourself](https://geirshq.dev/guide/getting-started) first.
- **Network.** geirs downloads a spec only when you pass it a URL. It sends no
  usage data.

## Troubleshooting

- **`geirs` is not found after the install.** Open a new terminal, so that your
  `PATH` includes the install folder.
- **`geirs generate` stops with an error.** The spec uses something that geirs
  does not support, and geirs wrote no files. Run `geirs lint openapi.yaml -v` to
  see where.
- **Your edits to the client are gone.** geirs replaces generated files. Change
  the output with [`geirs.toml`](https://geirshq.dev/guide/configuration)
  instead.

## Help

For questions and bugs,
[open an issue](https://github.com/geirs-dev/geirs/issues). To report a security
problem, follow the
[security policy](https://github.com/geirs-dev/geirs/blob/main/SECURITY.md).

## License

MIT or Apache-2.0, at your choice.
