#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Fails when the repository tracks anything that is, or could be, Siemens-owned Solid Edge
# material: the SDK folder, a built index, IDL, type libraries, compiled help, interop assemblies
# or databases (CONTRIBUTING.md, "Siemens content"). The repository is public and must never
# carry them.
#
# The one exception is crates/*/tests/fixtures/: hand-written synthetic fixtures that mimic the
# shape of the real files. Every text file there must contain the marker SYNTHETIC FIXTURE. A
# binary file there is refused: generate it at test time from a synthetic text fixture instead,
# so a reviewer can read everything that is committed.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

marker='SYNTHETIC FIXTURE'
bad=0
report() {
  echo "$1: $2"
  bad=1
}

while IFS= read -r -d '' path; do
  lower="$(printf '%s' "$path" | tr '[:upper:]' '[:lower:]')"
  case "$lower" in
    sdk | sdk/* | data | data/*)
      report "$path" "the SDK and the built index stay out of the repository"
      continue
      ;;
  esac
  case "$lower" in
    crates/*/tests/fixtures/*)
      if [ ! -f "$path" ]; then
        # Staged but missing from the work tree: nothing to read, so refuse it.
        report "$path" "fixture not readable in the work tree"
      elif ! grep -Iq . "$path"; then
        report "$path" "binary or empty fixture; generate it at test time from a synthetic text fixture"
      elif ! grep -Fq "$marker" "$path"; then
        report "$path" "fixture without the '$marker' marker"
      fi
      continue
      ;;
  esac
  name="${lower##*/}"
  case "$name" in
    *.idl | *.tlb | *.olb | *.chm | *.chw | *.hhc | *.hhk | interop.*.dll | *.db)
      report "$path" "file type that may carry Siemens-owned material"
      ;;
  esac
done < <(git ls-files -z)

if [ "$bad" -ne 0 ]; then
  echo "Remove these files from the index (git rm --cached) and read CONTRIBUTING.md, \"Siemens content\"."
  exit 1
fi
echo "no Siemens-owned material is tracked"
