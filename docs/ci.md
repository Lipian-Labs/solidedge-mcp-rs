# How CI works

Four workflows in `.github/workflows/` check and merge changes. Read this before changing a workflow.

| Workflow | Starts on | What it does | Token is granted |
|---|---|---|---|
| `ci.yml` | pull request, push to `develop` or `main`, by hand | Fast checks on every pull request push; tests once `ci-approved` is on; posts the `ci` commit status | `contents: read`; `statuses: write` in the two jobs that post `ci` |
| `triage.yml` | pull request from one of this repository's branches, issue | Adds labels by changed paths (`scripts/triage-labels.sh`, from the default branch); keeps `needs-triage` on issues in step | `contents: read`, `pull-requests: write`; `issues: write` for issues |
| `merge-approved.yml` | a label on a pull request | Turns auto-merge (squash) on when `merge-approved` and `ci-approved` are both there, off otherwise | `contents: write`, `pull-requests: write` |
| `after-merge.yml` | `ci.yml` or `merge-approved.yml` finishing (`workflow_run`) | Starts `ci.yml` on `develop` when its tip has no run, since a merge by GitHub's bot starts no workflow; closes the issues that merged pull requests name, which that merge leaves open | `actions: write`, `contents: read`, `issues: write`, `pull-requests: read` |

## The jobs of `ci.yml`

```mermaid
flowchart LR
    subgraph always [Every push to a pull request]
        start[Mark ci pending]
        checks[Format and clippy<br/>Windows]
        licences[Licences, SPDX headers,<br/>Siemens-content guard]
    end
    subgraph approved [Only with ci-approved, or on develop and main]
        rust[Tests<br/>Windows]
    end
    start --> gate
    checks --> gate
    licences --> gate
    rust --> gate
    gate[CI gate] --> status([Posts the commit status ci:<br/>the one required check])
```

- **Fast checks** run on every pull request push: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` on Windows (the COM code is Windows-only), `scripts/check-spdx.sh`, `scripts/check-no-siemens.sh` and `cargo deny check` (these three compile no Rust and run on a Linux runner).
- **Heavy checks** run `cargo clippy` and `cargo test --workspace` on Windows. Solid Edge runs only on Windows, so nothing is compiled or tested on another platform. On a pull request they wait for the owner's `ci-approved` label; a push to `develop` or `main` and a run started by hand always run them.
- Without `ci-approved`, the gate posts `ci` as pending ("the heavy checks wait for the ci-approved label"), not failed. Removing the label reruns the fast checks and puts `ci` back to pending.
- Any other label starts a run whose jobs all skip, in a concurrency group of its own, so it neither cancels the real run nor posts a status.

All jobs run on GitHub's standard runners, have a `timeout-minutes`, and use no stored secret.

## Known gaps

- **A fork's pull request cannot turn `ci` green.** "Mark ci pending" and "CI gate" post a commit status, which a fork's read-only token cannot do; a maintainer has to push the contribution to a branch in this repository.
- **Clippy runs before `ci-approved`.** It compiles build scripts from the pull request; GitHub's approval of first-time contributors' runs covers it.
- **Actions are pinned to tags, not commit SHAs.**
