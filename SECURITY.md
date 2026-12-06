# Security policy

## Supported versions

geirs is pre-1.0. Only the latest release is supported. Fixes land on
`main` and ship in the next release. There are no backports.

## Reporting a vulnerability

**Do not open a public issue for a security problem.**

Report it privately through GitHub:
[**Report a vulnerability**](https://github.com/geirs-dev/geirs/security/advisories/new)
(the *Security* tab of the repository, then *Report a vulnerability*).

Include:

- what you found
- the steps, or a spec, that reproduce it
- the impact you expect

We acknowledge a report within a week. While we work on a fix, we keep you
informed. We agree on a disclosure date with you. We credit you in the
advisory unless you prefer otherwise.

## What is in scope

geirs reads specs and writes source code that other people compile and run.
Both sides are in scope.

- **The generator.** A spec or `geirs.toml` that makes `geirs` do any of
  these:
  - write outside its output directory
  - read files it should not
  - run a command
  - hang, or exhaust memory, on a small input
- **Generated code.** A client that, because of how geirs generates it, does
  any of these:
  - sends credentials to the wrong host or over a downgraded scheme
  - fails to escape a path, query or header value (injection)
  - deserializes a response in an unsafe way

  Strings from the spec (names, descriptions, defaults, patterns) must never
  break out of their comment or literal in generated code.

Out of scope:

- vulnerabilities in the dependencies a generated client uses (report those
  upstream)
- problems that need a malicious `geirs.toml` or custom templates that you
  wrote yourself
