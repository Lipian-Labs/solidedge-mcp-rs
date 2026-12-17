#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Print the labels a pull request should carry, one per line, from the changed file paths read on
# stdin. .github/workflows/triage.yml adds them one by one, so labels already on the pull request
# (the owner's, CodeRabbit's) are never replaced. Add a module:* rule when a new crate appears.
set -euo pipefail

declare -A labels=()
while IFS= read -r f; do
  case "$f" in
    crates/se-index/*) labels[module:index]=1 ;;
    crates/se-com/*) labels[module:com]=1 ;;
    # The installer packages the server binary.
    crates/solidedge-mcp/* | installer/*) labels[module:server]=1 ;;
    addin/*) labels[module:addin]=1 ;;
  esac
  # One case per label so overlapping paths (a .md under .github/) get every label they match.
  case "$f" in
    docs/* | *.md) labels[documentation]=1 ;;
  esac
  case "$f" in
    LICENSE-* | NOTICE | deny.toml | scripts/check-spdx.sh | scripts/check-no-siemens.sh) labels[licence]=1 ;;
  esac
  case "$f" in
    # The installer and the tool manifest that pins WiX are build and release tooling too.
    .github/* | .coderabbit.yaml | .coderabbit/* | installer/* | .config/*) labels[area:ci]=1 ;;
  esac
done

for label in "${!labels[@]}"; do
  printf '%s\n' "$label"
done | sort
