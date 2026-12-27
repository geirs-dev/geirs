---
layout: landing
navbar: false
sidebar: false
aside: false
footer: false
title: geirs
titleTemplate: OpenAPI client generator
description: Generate typed models and API clients from an OpenAPI 3.0 or 3.1 spec, in Rust, Python, Go, TypeScript, Swift, Kotlin or Java. Plain source code, no runtime to install.
---

<div class="hero">

# OpenAPI to typed clients

geirs turns an OpenAPI 3.0 or 3.1 spec into typed models and API clients that read like hand-written code. You pick the model and HTTP libraries you already use. The output is plain source code, with no geirs runtime to install.

<div class="hero-actions">
<GInstall command="cargo install --locked geirs" />
<a class="btn" href="./guide/getting-started">Get started</a>
<a class="btn btn-ghost" href="./playground">Playground</a>
<a class="btn btn-ghost" href="https://github.com/geirs-dev/geirs" target="_blank" rel="noreferrer">GitHub<svg class="btn-ext" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path d="M5 11l6-6M6 5h5v5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" /></svg></a>
</div>

</div>

<GSection id="languages" wide>

<GFanOut />

<p class="langs-more">Pick a language to see its code in the <a href="./playground">playground</a>, or compare backends on the <a href="./docs/languages">Languages</a> page. Need another language or library? <a href="https://github.com/geirs-dev/geirs/issues" target="_blank" rel="noreferrer">Ask for it <span aria-hidden="true">↗</span></a></p>

</GSection>

<GSection title="Why geirs" id="why" wide>

Two popular tools each solve half the problem. [OpenAPI Generator](https://openapi-generator.tech) covers many languages, but its output, built from Java templates, rarely reads like the target language. [Hey API](https://heyapi.dev) generates clean TypeScript, but only TypeScript.

geirs aims for both. It writes code that reads naturally in every language and keeps every detail of your spec. When it can't keep a detail, it stops with an error.

<div class="features">
<GFeature title="Your libraries, your idioms">For each target, pick the model library and the HTTP library: pydantic or dataclasses, httpx2 or aiohttp, or models only. The code follows each language's conventions.</GFeature>
<GFeature title="Closed or open enums and unions">Enums and unions accept exactly what the API description lists. Mark one `x-geirs-open: true` and the client keeps an unknown value and sends it back unchanged, instead of failing.</GFeature>
<GFeature title="Absent is not null">Clients tell an absent field from a <code>null</code> one, in every language that can express the difference.</GFeature>
<GFeature title="Errors, not drops">If a target can't express part of your spec, geirs stops with an error instead of skipping it.</GFeature>
<GFeature title="Same input, same output">Every run writes the same bytes, with no timestamps. geirs deletes the files it no longer writes and keeps yours.</GFeature>
<GFeature title="No runtime dependency">The few helpers a client needs ship inside the generated package. You install no geirs library.</GFeature>
</div>

</GSection>

<GSection title="Get started" id="get-started">

Install the CLI, then give it your spec and a language. You don't need a configuration file.

<GStep n="01" title="Install">

geirs is one binary. Build it with Cargo, or install a prebuilt one.

<GLangTabs kind="install">
<template #cargo>

```bash
cargo install --locked geirs
```

Any platform, with Rust 1.97 or later.

</template>
<template #powershell>

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/geirs-dev/geirs/releases/latest/download/geirs-installer.ps1 | iex"
```

Windows, prebuilt binary.

</template>
<template #binary>

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/geirs-dev/geirs/releases/latest/download/geirs-installer.sh | sh
```

macOS and Linux.

</template>
</GLangTabs>

</GStep>

<GStep n="02" title="Generate">

Give `geirs generate` your spec, a language and an output directory. `geirs plugins` lists every language, backend and option.

```bash
geirs generate openapi.json -l rust -o clients/rust
```

</GStep>

<p class="langs-more">Need several clients, filters, renames or options? Write a <code>geirs.toml</code>, as <a href="./guide/configuration">Configuration</a> explains.</p>

</GSection>

<GSection title="Status">

geirs hasn't reached 1.0, and its design is public in the repository. When your spec uses something geirs doesn't support, geirs stops with an error. If you need it, [open an issue](https://github.com/geirs-dev/geirs/issues).

Coding agents such as Claude Code and Codex help write geirs. The maintainer owns the design and reviews every change. geirs itself uses no AI: the same spec always gives the same code. Compile, lint, round-trip and conformance tests check that code in every language. See [how geirs is built](https://github.com/geirs-dev/geirs#how-geirs-is-built).

</GSection>

<style>
.hero {
  max-width: 880px;
  padding-bottom: 56px;
}

.hero h1 {
  margin: 0 0 20px;
  font-family: var(--g-mono);
  font-size: clamp(30px, 4.6vw, 46px);
  font-weight: 500;
  line-height: 1.1;
  letter-spacing: -0.03em;
  color: var(--g-text);
}

.hero p {
  margin: 0 0 32px;
  font-size: 18px;
  line-height: 1.6;
  color: var(--g-text-2);
}

.hero-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: stretch;
  gap: 12px;
}

.btn {
  display: inline-flex;
  align-items: center;
  padding: 10px 16px;
  font-family: var(--g-mono);
  font-size: 13px;
  text-decoration: none;
  background: var(--g-text);
  color: var(--g-bg);
  border: 1px solid var(--g-text);
  border-radius: 2px;
}

.btn:hover {
  opacity: 0.85;
}

.btn-ext {
  display: inline-block;
  margin-left: 6px;
  vertical-align: -2px;
}

.btn-ghost {
  background: transparent;
  color: var(--g-text);
  border-color: var(--g-border);
}


.features {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 28px 32px;
  margin-top: 56px;
}

@media (max-width: 1100px) {
  .features {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

p.langs-more.langs-more.langs-more {
  margin: 32px 0 0;
  font-family: var(--g-mono);
  font-size: 12px;
  color: var(--g-muted);
}

#languages p.langs-more {
  max-width: 640px;
  margin-right: auto !important;
  margin-left: auto !important;
  text-align: center;
}

p.langs-more a {
  color: var(--g-text);
}

@media (max-width: 860px) {
  .features {
    grid-template-columns: 1fr;
  }
}
</style>
