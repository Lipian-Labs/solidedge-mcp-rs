# Contributing to solidedge-mcp-rs

solidedge-mcp-rs is an open-source MCP server for Siemens Solid Edge. Decisions live in [`docs/plan.md`](docs/plan.md); work is tracked in issues, one milestone per phase.

## Siemens content

The repository is public and must never contain Siemens-owned material. Never commit, paste or attach anything from the Solid Edge SDK or a Solid Edge installation: IDL files, type libraries (`.tlb`, `.olb`), help pages or compiled help (`.chm`), sample code, interop assemblies (`Interop.*.dll`), a built API index or database, or long verbatim API descriptions. The SDK stays on your machine at `sdk/` (ignored by git) or wherever `--sdk` / `SE_MCP_SDK` points; the index it builds stays in `%LOCALAPPDATA%\solidedge-mcp-rs\` or wherever `SE_MCP_INDEX` points.

Test fixtures go in `crates/<crate>/tests/fixtures/`, are written by hand to mimic only the shape of the real files, and contain the text `SYNTHETIC FIXTURE`. A test that needs the real SDK is `#[ignore]` and reads it from your machine. CI fails on any tracked file under `sdk/` or `data/`, on the file types above outside the fixtures folder, and on a fixture without the marker (`scripts/check-no-siemens.sh`). When unsure whether something counts, leave it out and ask in the issue.

## Licence headers (required on every source file)

Everything is dual-licensed `MIT OR Apache-2.0`. CI fails a source or config file without an SPDX header in its first three lines (`scripts/check-spdx.sh`).

- First line `// SPDX-License-Identifier: MIT OR Apache-2.0` for Rust and C#; `#` for TOML, YAML, shell, Python and PowerShell. A shell script's header goes on the line after `#!`. WiX sources (`.wxs`) carry it as an XML comment, `<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->`, on the line after the XML declaration.
- Code from other projects only under a licence compatible with `MIT OR Apache-2.0`, with its copyright line kept. Never code with no licence or a proprietary one.

## Dependencies

`cargo deny check` (`deny.toml`) allows only permissive licences (MIT, Apache-2.0, BSD, ISC, Zlib and similar, plus MPL-2.0); no GPL-family licence. Say in the pull request which dependency you add and why.

## Before a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
bash scripts/check-spdx.sh
bash scripts/check-no-siemens.sh
```

Non-test code never panics: `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!`, `unreachable!`, indexing and unchecked arithmetic are denied workspace-wide (`Cargo.toml`). Nothing prints to stdout, which carries the MCP protocol. `unsafe` is forbidden in `se-index` and `solidedge-mcp`; in `se-com` a COM module opts in with `#[allow(unsafe_code)]` and every unsafe block has a `// SAFETY:` comment.

## Branches

`develop` is the trunk: branch off it and open every pull request against it. `main` holds releases only; it moves when a release merges `develop` into it, and nothing else is pushed or merged into `main` directly.

## Writing Markdown

Write each paragraph and each list item on one line, and let the editor or GitHub wrap it. Don't break lines inside a sentence. Line breaks stay where a format needs them: code blocks, tables, front matter, licence texts and commit messages.

## Labels

- **Kind:** `bug`, `enhancement`, `documentation`, `licence`.
- **Area:** `module:index` (`se-index`), `module:com` (`se-com`), `module:server` (`solidedge-mcp`), `module:addin` (the C# add-in), and `area:ci` for workflows, CI and repository settings (not `ci`, so it can't be mistaken for `ci-approved`).
- **Priority:** `priority:high`, `priority:normal`, `priority:low`.
- **Status:** `needs-triage`, `ci-approved`, `merge-approved`.

Bots add some of them:
- On a pull request, the Triage labels workflow adds area and kind labels by the files changed (`scripts/triage-labels.sh`). It only adds labels and never replaces the set.
- CodeRabbit adds `bug`, `enhancement` and `licence` from its review (`.coderabbit.yaml`).
- Every new issue gets `needs-triage`. It comes off when the owner sets a milestone or a `priority:*` label.

Priority, `ci-approved` and `merge-approved` are only ever set by the owner. A label you remove by hand comes back on the next push that changes matching files; to keep it off for good, change the rule in `scripts/triage-labels.sh`.

## Pull requests

One issue per pull request, with `Closes #N`. Fill in the template's checklist. Contributors keep their copyright and license their work under `MIT OR Apache-2.0`; no CLA is needed.

## Approving CI and merging

Every pull request gets the fast checks at once; the heavy ones wait until the owner approves, so CodeRabbit reviews first and runner minutes go only to changes the owner has looked at. Branch protection requires one check, `ci`: a commit status the "CI gate" job posts once it has gathered every job. [`docs/ci.md`](docs/ci.md) has the details.

```mermaid
flowchart TD
    open["Pull request ready for review, or pushed"] --> fast["Fast checks: format, clippy on Windows, licences, SPDX headers, Siemens-content guard"]
    open --> review["CodeRabbit reviews"]
    fast --> gate{"ci-approved label?"}
    gate -- "no" --> wait["ci: pending, waiting for ci-approved"]
    wait -. "owner adds ci-approved" .-> heavy
    gate -- "yes" --> heavy["Heavy checks: tests on Windows"]
    heavy --> ci["ci: green when every job passed"]
    review --> threads["Threads fixed or answered, then resolved"]
    ci --> merge{"merge-approved label?"}
    threads --> merge
    merge -- "yes" --> done["GitHub squash-merges and deletes the branch"]
```

1. Open the pull request. The fast checks run (format and clippy on Windows, licences and SPDX headers, the Siemens-content guard) and CodeRabbit reviews it. `ci` stays pending (yellow) with "the heavy checks wait for the ci-approved label" even when the fast checks pass. That is waiting, not failing: the run is green, so no failure email goes out.
2. Once the review is in and handled, the owner adds the `ci-approved` label. The heavy checks run (tests on Windows) and `ci` turns green when every job passed. Every later push runs them all again while the label stays. Removing the label reruns the fast checks and puts `ci` back to pending.
3. The owner adds the `merge-approved` label. GitHub squash-merges the pull request on its own as soon as `ci` is green and every review thread is resolved, then deletes the branch. Removing the label before then cancels the merge.

Any other label starts a run that does no work and posts nothing, so `ci` keeps the real run's status; it never cancels the real run.

## Contributors

- **The repository owner** maintains the project: decides what is built, reviews every change and merges it.
- **Claude**, Anthropic's AI model working through Claude Code, writes and reviews code, tests and documentation under the owner's direction. Some commits carry the trailer `Co-Authored-By: Claude <noreply@anthropic.com>`.
- Everyone whose pull request is merged; see the [contributors page](https://github.com/Lipian-Labs/solidedge-mcp-rs/graphs/contributors).
