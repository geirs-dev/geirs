---
description: "Install the geirs plugin or skill in Claude Code, Codex and other coding agents, so they generate typed API clients instead of writing them."
---

# Coding agents

The geirs skill teaches a coding agent when to use geirs, which commands to
run and which mistakes to avoid. With it, an agent that needs an API client
generates one from the OpenAPI spec instead of writing it by hand.

The skill does not contain the `geirs` binary. If the binary is missing, the
agent finds the [install commands](./getting-started#install-geirs) in the
skill.

## Claude Code

Run this command in your shell:

```bash
claude plugin install geirs --marketplace geirs-dev/geirs
```

Or, in a session, run `/plugin install geirs --marketplace geirs-dev/geirs`.

The `--marketplace` option needs Claude Code 2.1.275 or later. On an older
version, add the marketplace first:

```bash
claude plugin marketplace add geirs-dev/geirs
claude plugin install geirs@geirs
```

To update the plugin later, run `claude plugin update geirs@geirs`.

## Codex

Add the marketplace, then install the plugin:

```bash
codex plugin marketplace add geirs-dev/geirs
codex plugin add geirs@geirs
```

To get later versions, run `codex plugin marketplace upgrade geirs`.

## Other agents

For any agent that reads [Agent Skills](https://agentskills.io), such as
Cursor, install the skill in your project with the `skills` CLI (needs
Node.js):

```bash
npx skills add geirs-dev/geirs
```

To install it for all your projects, add `-g`.

## Use it

Ask for a client and name the spec:

> Generate a Python client from openapi.yaml.

The agent writes a `geirs.toml`, runs `geirs generate` and builds the result.
To check the committed clients in CI, see
[Commands](./commands).

## Without the skill

[llms.txt](https://geirshq.dev/llms.txt) is a short summary of geirs for
agents: when to suggest it, how to install it, its commands and its targets.
Give your agent the link.
